// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Reports: selected findings and review threads of a project, for the
//! evaluation technical report.
//!
//! `/p/{project}/report` shows the selection (findings, open or all
//! threads; verdict; component; individual threads). The same selection is
//! rendered as a print-ready page (`format=html`), downloaded as a PDF
//! typeset in process with Typst (`format=pdf`, ADR-0012) or as Markdown
//! (`format=md`).
//!
//! # Invariants
//!
//! * A report states the tool version and build commit, the source link,
//!   who generated it and when, and the full commit id of every quoted
//!   line range. It cites no cross-references, and says so.
//! * Code is quoted verbatim from the commit the thread was written on;
//!   whether the lines are unchanged in the latest version is checked
//!   against the repository, not guessed.
//! * User text is escaped for the output format (HTML or Markdown), or
//!   passed to Typst as data, never as markup (PDF), so a comment cannot
//!   inject markup into the report.
//! * A report is never made from an empty manual choice: the form says
//!   so instead of producing an empty document.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use lutshark_auth::{Permission, Principal};
use lutshark_git::Version;
use lutshark_model::{CommitId, RepoPath};
use lutshark_store::review::{Comment, ComponentRef, Finding, Thread, Verdict};

use super::browse::not_found;
use super::comments::{datetime, list_url, text_lines, who};
use super::findings::{form_fields, verdict_class};
use super::{chrome, page_denied, url_encode};
use crate::catalog::ProjectInfo;
use crate::html::{Nav, escape, page};
use crate::{AppState, access};

/// Which threads a report contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Findings,
    Open,
    All,
}

impl Scope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Findings => "findings",
            Self::Open => "open",
            Self::All => "all",
        }
    }
}

/// The selection of a report, from the query string.
#[derive(Debug, Clone)]
struct Selection {
    scope: Scope,
    verdict: Option<Verdict>,
    component: Option<String>,
    /// Explicitly chosen threads (`sel=1` and `t=<id>` fields); `None`
    /// means every thread that matches the filters.
    threads: Option<BTreeSet<i64>>,
    /// Include edit and deletion history of comments.
    history: bool,
    format: String,
}

impl Selection {
    fn parse(query: &str) -> Self {
        let fields = form_fields(query);
        let get = |k: &str| {
            fields
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
                .unwrap_or_default()
        };
        let scope = match get("scope") {
            "open" => Scope::Open,
            "all" => Scope::All,
            _ => Scope::Findings,
        };
        // "Apply filters" starts a new choice: the ticked items were listed
        // under the previous filters.
        let threads = (get("sel") == "1" && get("apply") != "1").then(|| {
            fields
                .iter()
                .filter(|(k, _)| k == "t")
                .filter_map(|(_, v)| v.parse().ok())
                .collect()
        });
        Self {
            scope,
            verdict: Verdict::parse(get("verdict")),
            component: Some(get("component"))
                .filter(|c| !c.is_empty())
                .map(str::to_owned),
            threads,
            history: get("history") == "1",
            format: get("format").to_owned(),
        }
    }

    /// Whether `t` matches the filters (not the explicit choice).
    fn matches(&self, t: &Thread) -> bool {
        let finding = t.finding();
        let in_scope = match self.scope {
            Scope::Findings => finding.is_some(),
            Scope::Open => t.resolution().is_none(),
            Scope::All => true,
        };
        in_scope
            && self
                .verdict
                .is_none_or(|v| finding.as_ref().and_then(|f| f.verdict) == Some(v))
            && self.component.as_deref().is_none_or(|c| {
                finding
                    .as_ref()
                    .is_some_and(|f| f.components.iter().any(|r| r.id == c))
            })
    }

    fn chosen(&self, t: &Thread) -> bool {
        self.matches(t) && self.threads.as_ref().is_none_or(|s| s.contains(&t.id.0))
    }

    /// Human-readable description of the filters.
    fn describe(&self) -> String {
        let mut parts = vec![match self.scope {
            Scope::Findings => "findings".to_owned(),
            Scope::Open => "open threads".to_owned(),
            Scope::All => "all threads".to_owned(),
        }];
        if let Some(v) = self.verdict {
            parts.push(format!("verdict {}", v.as_str()));
        }
        if let Some(c) = &self.component {
            parts.push(format!("component {c}"));
        }
        if let Some(s) = &self.threads {
            parts.push(format!("{} chosen thread(s)", s.len()));
        }
        parts.join("; ")
    }

    /// Query string of this selection with another format.
    fn query(&self, format: &str, chosen: &[&Thread]) -> String {
        let mut q = format!("scope={}", self.scope.as_str());
        if let Some(v) = self.verdict {
            let _ = write!(q, "&verdict={}", url_encode(v.as_str()));
        }
        if let Some(c) = &self.component {
            let _ = write!(q, "&component={}", url_encode(c));
        }
        if self.history {
            q.push_str("&history=1");
        }
        if self.threads.is_some() {
            q.push_str("&sel=1");
            for t in chosen {
                let _ = write!(q, "&t={}", t.id);
            }
        }
        if !format.is_empty() {
            let _ = write!(q, "&format={format}");
        }
        q
    }
}

/// Whether the quoted lines are still there in the latest version.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Now {
    /// Same text at the same lines.
    Unchanged(CommitId),
    /// Different, gone, or the file does not exist.
    Changed(CommitId),
    /// The thread was written on the latest commit itself.
    Latest,
    /// No latest version to compare with.
    Unknown,
}

struct Item<'a> {
    thread: &'a Thread,
    finding: Option<Finding>,
    now: Now,
}

struct Report<'a> {
    project: &'a str,
    generated_at: i64,
    generated_by: Option<&'a str>,
    about: &'a crate::About,
    latest: Option<&'a Version>,
    selection: &'a Selection,
    items: Vec<Item<'a>>,
}

/// Compares the excerpt of every thread with the latest version.
fn compare_with_latest(
    info: &ProjectInfo,
    latest: Option<&Version>,
    threads: &[&Thread],
) -> BTreeMap<i64, Now> {
    let Some(latest) = latest else {
        return threads.iter().map(|t| (t.id.0, Now::Unknown)).collect();
    };
    let mut files: BTreeMap<&RepoPath, Option<String>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for t in threads {
        let a = &t.anchor;
        if a.commit == latest.commit {
            out.insert(t.id.0, Now::Latest);
            continue;
        }
        let text = files.entry(&a.path).or_insert_with(|| {
            info.repo
                .read_file(&latest.commit, &a.path)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        });
        let same = text.as_deref().is_some_and(|text| {
            let lines = text_lines(text);
            usize::try_from(a.start)
                .ok()
                .and_then(|s| s.checked_sub(1))
                .zip(usize::try_from(a.end).ok())
                .and_then(|(s, e)| lines.get(s..e))
                .is_some_and(|l| l.join("\n") == a.excerpt)
        });
        let c = latest.commit.clone();
        out.insert(
            t.id.0,
            if same {
                Now::Unchanged(c)
            } else {
                Now::Changed(c)
            },
        );
    }
    out
}

fn lines_label(t: &Thread) -> String {
    let a = &t.anchor;
    if a.start == a.end {
        format!("line {}", a.start)
    } else {
        format!("lines {}\u{2013}{}", a.start, a.end)
    }
}

fn now_text(now: &Now) -> String {
    match now {
        Now::Unchanged(c) => format!("unchanged at the same lines in {c}"),
        Now::Changed(c) => format!("changed or gone in {c}"),
        Now::Latest => "written on the latest commit".to_owned(),
        Now::Unknown => "not compared (no latest version)".to_owned(),
    }
}

fn component_label(c: &ComponentRef) -> String {
    format!("{} {} ({}, {})", c.id, c.title, c.catalogue, c.version)
}

/// Components used by the items, with the items that cite each.
fn by_component<'a>(
    items: &'a [Item<'a>],
) -> BTreeMap<(&'a str, &'a str), (&'a ComponentRef, Vec<&'a Item<'a>>)> {
    let mut m: BTreeMap<(&str, &str), (&ComponentRef, Vec<&Item<'_>>)> = BTreeMap::new();
    for it in items {
        if let Some(f) = &it.finding {
            for c in &f.components {
                m.entry((c.id.as_str(), c.catalogue.as_str()))
                    .or_insert((c, Vec::new()))
                    .1
                    .push(it);
            }
        }
    }
    m
}

fn verdict_counts(items: &[Item<'_>]) -> Vec<(&'static str, usize)> {
    let mut v: Vec<(&'static str, usize)> = Verdict::ALL
        .iter()
        .map(|v| {
            (
                v.as_str(),
                items
                    .iter()
                    .filter(|i| i.finding.as_ref().and_then(|f| f.verdict) == Some(*v))
                    .count(),
            )
        })
        .collect();
    v.push((
        "no verdict",
        items
            .iter()
            .filter(|i| i.finding.as_ref().is_some_and(|f| f.verdict.is_none()))
            .count(),
    ));
    v.push((
        "not a finding",
        items.iter().filter(|i| i.finding.is_none()).count(),
    ));
    v
}

fn item_verdict(it: &Item<'_>) -> &'static str {
    match &it.finding {
        Some(f) => f.verdict.map_or("no verdict", Verdict::as_str),
        None => "comment",
    }
}

// ----- Markdown --------------------------------------------------------------

/// Escapes text for Markdown: no markup, no HTML.
fn md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '~' | '!' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// A fenced code block that the content cannot close.
fn md_code(lines: &str, first: u32) -> String {
    let longest = lines.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let mut s = format!("{fence}text\n");
    for (n, l) in (first..).zip(lines.split('\n')) {
        let _ = writeln!(s, "{n:>5} | {l}");
    }
    let _ = writeln!(s, "{fence}");
    s
}

fn md_quote(text: &str) -> String {
    text.split('\n')
        .map(|l| format!("> {}", md(l)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn markdown(r: &Report<'_>) -> String {
    let mut s = format!("# Evaluation report: {}\n\n", md(r.project));
    let _ = writeln!(s, "| | |\n|---|---|");
    let _ = writeln!(s, "| Project | {} |", md(r.project));
    let _ = writeln!(
        s,
        "| Generated | {} by {} |",
        datetime(r.generated_at),
        md(&who(r.generated_by))
    );
    let _ = writeln!(
        s,
        "| Tool | lutshark-index {}, build commit {} |",
        md(&r.about.version),
        md(&r.about.commit)
    );
    let _ = writeln!(s, "| Source of the tool | {} |", md(&r.about.source_link));
    if let Some(v) = r.latest {
        let _ = writeln!(
            s,
            "| Latest version | {} ({}) |",
            md(&super::browse::version_label(v)),
            v.commit
        );
    }
    if r.generated_by.is_none() {
        let _ = writeln!(s, "| Attribution | {} |", md(super::comments::NO_LOGIN));
    }
    let _ = writeln!(s, "| Selection | {} |", md(&r.selection.describe()));
    let _ = writeln!(s, "| Items | {} |\n", r.items.len());
    s.push_str(
        "Code is quoted verbatim from the commit named with each item. \
         This report cites no cross-references.\n\n## Summary\n\n| Verdict | Items |\n|---|---|\n",
    );
    for (v, n) in verdict_counts(&r.items) {
        let _ = writeln!(s, "| {v} | {n} |");
    }
    let comps = by_component(&r.items);
    if !comps.is_empty() {
        s.push_str(
            "\n### By component\n\n| Component | Title | Catalogue | Items |\n|---|---|---|---|\n",
        );
        for (c, its) in comps.values() {
            let list: Vec<String> = its
                .iter()
                .map(|i| format!("T{} ({})", i.thread.id, item_verdict(i)))
                .collect();
            let _ = writeln!(
                s,
                "| {} | {} | {} {} | {} |",
                md(&c.id),
                md(&c.title),
                md(&c.catalogue),
                md(&c.version),
                list.join(", ")
            );
        }
    }
    for it in &r.items {
        s.push_str(&markdown_item(it, r.selection.history));
    }
    s
}

fn markdown_item(it: &Item<'_>, history: bool) -> String {
    let t = it.thread;
    let a = &t.anchor;
    let mut s = format!(
        "\n## T{}: {} {} ({})\n\n",
        t.id,
        md(a.path.as_str()),
        lines_label(t),
        item_verdict(it)
    );
    if let Some(f) = &it.finding {
        let _ = writeln!(
            s,
            "- **Verdict:** {} (classified by {}, {})",
            f.verdict.map_or("no verdict", Verdict::as_str),
            md(&who(f.classified.actor.as_deref())),
            datetime(f.classified.at)
        );
        if !f.components.is_empty() {
            let list: Vec<String> = f
                .components
                .iter()
                .map(|c| md(&component_label(c)))
                .collect();
            let _ = writeln!(s, "- **Components:** {}", list.join("; "));
        }
        if !f.rationale.is_empty() {
            let _ = writeln!(s, "- **Rationale:**\n\n{}\n", md_quote(&f.rationale));
        }
    }
    let _ = writeln!(
        s,
        "- **Location:** {} {} at commit {}",
        md(a.path.as_str()),
        lines_label(t),
        a.commit
    );
    let _ = writeln!(
        s,
        "- **Status:** {}",
        t.resolution().map_or_else(
            || "open".to_owned(),
            |r| format!(
                "resolved by {}, {}",
                md(&who(r.actor.as_deref())),
                datetime(r.at)
            )
        )
    );
    let _ = writeln!(
        s,
        "- **In the latest version:** {}\n",
        md(&now_text(&it.now))
    );
    s.push_str(&md_code(&a.excerpt, a.start));
    s.push_str("\n**Discussion**\n");
    for c in t.comments() {
        let _ = write!(
            s,
            "\n> **{}**, {}{}\n>\n",
            md(&who(c.author.as_deref())),
            datetime(c.posted_at),
            if c.edited() { " (edited)" } else { "" }
        );
        match &c.deleted {
            Some(d) => {
                let _ = writeln!(
                    s,
                    "> *Deleted by {}, {}.*",
                    md(&who(d.actor.as_deref())),
                    datetime(d.at)
                );
            }
            None => {
                let _ = writeln!(s, "{}", md_quote(c.body()));
            }
        }
        if history && (c.edited() || c.deleted.is_some()) {
            for r in &c.revisions {
                let _ = write!(
                    s,
                    ">\n> *Version of {}, {}:*\n>\n{}\n",
                    md(&who(r.actor.as_deref())),
                    datetime(r.at),
                    md_quote(&r.body)
                        .replace("\n> ", "\n>> ")
                        .replacen("> ", ">> ", 1)
                );
            }
        }
    }
    s
}

// ----- PDF ---------------------------------------------------------------------

/// The Typst template of the PDF report; it reads [`pdf_data`].
const PDF_TEMPLATE: &str = include_str!("report.typ");

/// The facts of one item, as label and text.
fn item_facts(it: &Item<'_>) -> Vec<(&'static str, String)> {
    let t = it.thread;
    let a = &t.anchor;
    let mut rows = Vec::new();
    if let Some(f) = &it.finding {
        rows.push((
            "Verdict",
            format!(
                "{} (classified by {}, {})",
                f.verdict.map_or("no verdict", Verdict::as_str),
                who(f.classified.actor.as_deref()),
                datetime(f.classified.at)
            ),
        ));
        if !f.components.is_empty() {
            let list: Vec<String> = f.components.iter().map(component_label).collect();
            rows.push(("Components", list.join("\n")));
        }
        if !f.rationale.is_empty() {
            rows.push(("Rationale", f.rationale.clone()));
        }
    }
    rows.push((
        "Location",
        format!("{} {} at commit {}", a.path, lines_label(t), a.commit),
    ));
    rows.push((
        "Status",
        t.resolution().map_or_else(
            || "open".to_owned(),
            |r| {
                format!(
                    "resolved by {}, {}",
                    who(r.actor.as_deref()),
                    datetime(r.at)
                )
            },
        ),
    ));
    rows.push(("In the latest version", now_text(&it.now)));
    rows
}

/// The report as data for [`PDF_TEMPLATE`]: every string final, nothing
/// for the template to interpret.
fn pdf_data(r: &Report<'_>) -> serde_json::Value {
    use serde_json::json;
    let row = |label: &str, value: String| json!([label, value]);
    let mut meta = vec![
        row("Project", r.project.to_owned()),
        row(
            "Generated",
            format!("{} by {}", datetime(r.generated_at), who(r.generated_by)),
        ),
        row(
            "Tool",
            format!(
                "lutshark-index {}, build commit {}",
                r.about.version, r.about.commit
            ),
        ),
        row("Source of the tool", r.about.source_link.clone()),
    ];
    if let Some(v) = r.latest {
        meta.push(row(
            "Latest version",
            format!("{} ({})", super::browse::version_label(v), v.commit),
        ));
    }
    if r.generated_by.is_none() {
        meta.push(row("Attribution", super::comments::NO_LOGIN.to_owned()));
    }
    meta.push(row("Selection", r.selection.describe()));
    meta.push(row("Items", r.items.len().to_string()));
    let verdicts: Vec<_> = verdict_counts(&r.items)
        .into_iter()
        .map(|(v, n)| json!([v, n.to_string()]))
        .collect();
    let components: Vec<_> = by_component(&r.items)
        .values()
        .map(|(c, its)| {
            let list: Vec<String> = its
                .iter()
                .map(|i| format!("T{} ({})", i.thread.id, item_verdict(i)))
                .collect();
            json!([
                c.id,
                c.title,
                format!("{} {}", c.catalogue, c.version),
                list.join(", ")
            ])
        })
        .collect();
    let items: Vec<_> = r
        .items
        .iter()
        .map(|it| pdf_item(it, r.selection.history))
        .collect();
    json!({
        "title": format!("Evaluation report: {}", r.project),
        "meta": meta,
        "note": "Code is quoted verbatim from the commit named with each item. \
                 This report cites no cross-references.",
        "verdicts": verdicts,
        "components": components,
        "items": items,
        "footer": format!(
            "{} \u{b7} lutshark-index {} (build {}) \u{b7} {}",
            r.project,
            r.about.version,
            r.about.commit.chars().take(12).collect::<String>(),
            datetime(r.generated_at)
        ),
    })
}

/// One item of [`pdf_data`].
fn pdf_item(it: &Item<'_>, history: bool) -> serde_json::Value {
    let t = it.thread;
    let comments: Vec<_> = t
        .comments()
        .iter()
        .map(|c| pdf_comment(c, history))
        .collect();
    serde_json::json!({
        "heading": format!("T{}: {} {} ({})", t.id, t.anchor.path, lines_label(t), item_verdict(it)),
        "facts": item_facts(it)
            .into_iter()
            .map(|(l, v)| serde_json::json!([l, v]))
            .collect::<Vec<_>>(),
        "first": t.anchor.start,
        "code": t.anchor.excerpt.split('\n').collect::<Vec<_>>(),
        "comments": comments,
    })
}

/// One comment of [`pdf_item`], with its earlier versions if `history`.
fn pdf_comment(c: &Comment, history: bool) -> serde_json::Value {
    use serde_json::json;
    let revisions: Vec<_> = if history && (c.edited() || c.deleted.is_some()) {
        c.revisions
            .iter()
            .map(|v| {
                json!({
                    "head": format!("Version of {}, {}:", who(v.actor.as_deref()), datetime(v.at)),
                    "body": v.body,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    json!({
        "head": format!(
            "{}, {}{}",
            who(c.author.as_deref()),
            datetime(c.posted_at),
            if c.edited() { " (edited)" } else { "" }
        ),
        "body": c.body(),
        "deleted": c.deleted.as_ref().map(|d| format!(
            "Deleted by {}, {}.",
            who(d.actor.as_deref()),
            datetime(d.at)
        )),
        "revisions": revisions,
    })
}

/// `lutshark-report-<project>-<date>.<ext>`, with only safe characters.
fn report_file_name(project: &str, date: &str, ext: &str) -> String {
    let file: String = project
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("lutshark-report-{file}-{date}.{ext}")
}

/// A download response with an attachment file name.
fn download(body: Vec<u8>, content_type: &'static str, file: &str) -> Response {
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{file}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

// ----- HTML --------------------------------------------------------------------

fn html_code(lines: &str, first: u32) -> String {
    let mut s = String::from("<table class=\"rcode\"><tbody>");
    for (n, l) in (first..).zip(lines.split('\n')) {
        let _ = write!(
            s,
            "<tr><td class=\"ln\">{n}</td><td>{}</td></tr>",
            escape(l)
        );
    }
    s.push_str("</tbody></table>");
    s
}

fn html_header(r: &Report<'_>) -> String {
    let latest = r.latest.map_or_else(String::new, |v| {
        format!(
            "<tr><th>Latest version</th><td>{} <code>{}</code></td></tr>",
            escape(&super::browse::version_label(v)),
            v.commit
        )
    });
    let mut s = format!(
        "<h1>Evaluation report: {project}</h1>\
         <table class=\"rmeta\"><tbody>\
         <tr><th>Project</th><td>{project}</td></tr>\
         <tr><th>Generated</th><td>{at} by {by}</td></tr>\
         <tr><th>Tool</th><td>lutshark-index {ver}, build commit <code>{commit}</code></td></tr>\
         <tr><th>Source of the tool</th><td>{link}</td></tr>{latest}{attribution}\
         <tr><th>Selection</th><td>{sel}</td></tr>\
         <tr><th>Items</th><td>{n}</td></tr></tbody></table>\
         <p class=\"rnote\">Code is quoted verbatim from the commit named with each item. \
         This report cites no cross-references.</p><h2>Summary</h2><p class=\"rsum\">",
        attribution = if r.generated_by.is_none() {
            format!(
                "<tr><th>Attribution</th><td>{}</td></tr>",
                escape(super::comments::NO_LOGIN)
            )
        } else {
            String::new()
        },
        project = escape(r.project),
        at = datetime(r.generated_at),
        by = escape(&who(r.generated_by)),
        ver = escape(&r.about.version),
        commit = escape(&r.about.commit),
        link = escape(&r.about.source_link),
        sel = escape(&r.selection.describe()),
        n = r.items.len(),
    );
    for (v, n) in verdict_counts(&r.items) {
        let class = Verdict::parse(v).map_or("", verdict_class);
        let _ = write!(
            s,
            "<span class=\"badge verdict v-{class}\">{v}</span> <b>{n}</b> "
        );
    }
    s.push_str("</p>");
    let comps = by_component(&r.items);
    if !comps.is_empty() {
        s.push_str(
            "<h3>By component</h3><table class=\"grid\"><thead><tr><th>Component</th><th>Title</th>\
             <th>Catalogue</th><th>Items</th></tr></thead><tbody>",
        );
        for (c, its) in comps.values() {
            let list: Vec<String> = its
                .iter()
                .map(|i| {
                    format!(
                        "<a href=\"#R{id}\">T{id}</a> ({})",
                        item_verdict(i),
                        id = i.thread.id
                    )
                })
                .collect();
            let _ = write!(
                s,
                "<tr><td><b>{}</b></td><td>{}</td><td>{} ({})</td><td>{}</td></tr>",
                escape(&c.id),
                escape(&c.title),
                escape(&c.catalogue),
                escape(&c.version),
                list.join(", ")
            );
        }
        s.push_str("</tbody></table>");
    }
    s
}

fn html_item(it: &Item<'_>, history: bool) -> String {
    let t = it.thread;
    let a = &t.anchor;
    let verdict = match &it.finding {
        Some(f) => match f.verdict {
            Some(v) => format!(
                "<span class=\"badge verdict v-{}\">{}</span>",
                verdict_class(v),
                v.as_str()
            ),
            None => "<span class=\"badge verdict\">no verdict</span>".to_owned(),
        },
        None => "<span class=\"badge\">comment</span>".to_owned(),
    };
    let mut s = format!(
        "<section class=\"ritem\" id=\"R{id}\"><h2>T{id}: <code>{path}</code> {lines} {verdict}</h2><dl>",
        id = t.id,
        path = escape(a.path.as_str()),
        lines = escape(&lines_label(t)),
    );
    if let Some(f) = &it.finding {
        let _ = write!(
            s,
            "<dt>Classified</dt><dd>by {} \u{b7} {}</dd>",
            escape(&who(f.classified.actor.as_deref())),
            datetime(f.classified.at)
        );
        if !f.components.is_empty() {
            let list: Vec<String> = f
                .components
                .iter()
                .map(|c| {
                    format!(
                        "<b>{}</b> {} <span class=\"muted\">({}, {})</span>",
                        escape(&c.id),
                        escape(&c.title),
                        escape(&c.catalogue),
                        escape(&c.version)
                    )
                })
                .collect();
            let _ = write!(s, "<dt>Components</dt><dd>{}</dd>", list.join("<br>"));
        }
        if !f.rationale.is_empty() {
            let _ = write!(
                s,
                "<dt>Rationale</dt><dd class=\"cbody\">{}</dd>",
                escape(&f.rationale)
            );
        }
    }
    let _ = write!(
        s,
        "<dt>Location</dt><dd><code>{}</code> {} at commit <code>{}</code></dd><dt>Status</dt><dd>{}</dd>\
         <dt>In the latest version</dt><dd>{}</dd></dl>{}<h3>Discussion</h3>",
        escape(a.path.as_str()),
        escape(&lines_label(t)),
        a.commit,
        t.resolution().map_or_else(
            || "open".to_owned(),
            |r| format!(
                "resolved by {} \u{b7} {}",
                escape(&who(r.actor.as_deref())),
                datetime(r.at)
            )
        ),
        escape(&now_text(&it.now)),
        html_code(&a.excerpt, a.start)
    );
    s.push_str(&html_comments(t, history));
    s.push_str("</section>");
    s
}

fn html_comments(t: &Thread, history: bool) -> String {
    let mut s = String::new();
    for c in t.comments() {
        let _ = write!(
            s,
            "<div class=\"rcomment\"><div class=\"cmeta\"><b>{}</b><span>{}</span>{}</div>",
            escape(&who(c.author.as_deref())),
            datetime(c.posted_at),
            if c.edited() {
                "<span class=\"badge\">edited</span>"
            } else {
                ""
            }
        );
        match &c.deleted {
            Some(d) => {
                let _ = write!(
                    s,
                    "<p class=\"gone\">Deleted by {} \u{b7} {}.</p>",
                    escape(&who(d.actor.as_deref())),
                    datetime(d.at)
                );
            }
            None => {
                let _ = write!(s, "<div class=\"cbody\">{}</div>", escape(c.body()));
            }
        }
        if history && (c.edited() || c.deleted.is_some()) {
            s.push_str("<ol class=\"rhist\">");
            for r in &c.revisions {
                let _ = write!(
                    s,
                    "<li><span class=\"muted\">{} \u{b7} {}</span><div class=\"cbody\">{}</div></li>",
                    escape(&who(r.actor.as_deref())),
                    datetime(r.at),
                    escape(&r.body)
                );
            }
            s.push_str("</ol>");
        }
        s.push_str("</div>");
    }
    s
}

// ----- the page ----------------------------------------------------------------

/// What an empty item list says: no findings yet is not the same as a
/// filter that matches nothing.
fn empty_list_text(sel: &Selection, threads: &[Thread]) -> String {
    if sel.scope != Scope::Findings || threads.iter().any(|t| t.finding().is_some()) {
        return "Nothing matches these filters.".to_owned();
    }
    match threads.iter().filter(|t| t.resolution().is_none()).count() {
        0 => "No Common Criteria findings in this project yet.".to_owned(),
        1 => "No Common Criteria findings in this project yet. 1 open comment thread exists: \
              choose \u{201c}open threads\u{201d} to report it."
            .to_owned(),
        open => format!(
            "No Common Criteria findings in this project yet. {open} open comment threads \
             exist: choose \u{201c}open threads\u{201d} to report them."
        ),
    }
}

fn selection_form(
    project: &str,
    sel: &Selection,
    threads: &[Thread],
    matching: &[&Thread],
    notice: Option<&str>,
) -> String {
    let used: BTreeSet<String> = threads
        .iter()
        .filter_map(Thread::finding)
        .flat_map(|f| f.components.into_iter().map(|c| c.id))
        .collect();
    let radio = |v: Scope, label: &str| {
        format!(
            "<label><input type=\"radio\" name=\"scope\" value=\"{}\"{}> {label}</label>",
            v.as_str(),
            if sel.scope == v { " checked" } else { "" }
        )
    };
    let mut verdicts = String::from("<option value=\"\">any verdict</option>");
    for v in Verdict::ALL {
        let _ = write!(
            verdicts,
            "<option value=\"{0}\"{1}>{0}</option>",
            v.as_str(),
            if sel.verdict == Some(v) {
                " selected"
            } else {
                ""
            }
        );
    }
    let mut comps = String::from("<option value=\"\">any component</option>");
    for c in &used {
        let _ = write!(
            comps,
            "<option value=\"{0}\"{1}>{0}</option>",
            escape(c),
            if sel.component.as_deref() == Some(c.as_str()) {
                " selected"
            } else {
                ""
            }
        );
    }
    let mut list = String::new();
    for t in matching {
        let chosen = sel.threads.as_ref().is_none_or(|s| s.contains(&t.id.0));
        let f = t.finding();
        let first = t
            .comments()
            .first()
            .map(|c| {
                c.body()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(90)
                    .collect::<String>()
            })
            .unwrap_or_default();
        let _ = write!(
            list,
            "<label class=\"rpick\"><input type=\"checkbox\" name=\"t\" value=\"{id}\"{chk}> <b>T{id}</b> <code>{path}</code> {lines} \
             <span class=\"badge\">{verdict}</span> <span class=\"muted\">{first}</span></label>",
            id = t.id,
            chk = if chosen { " checked" } else { "" },
            path = escape(t.anchor.path.as_str()),
            lines = escape(&lines_label(t)),
            verdict = f.as_ref().map_or("comment", |f| f
                .verdict
                .map_or("no verdict", Verdict::as_str)),
            first = escape(&first),
        );
    }
    if list.is_empty() {
        let _ = write!(
            list,
            "<p class=\"muted\">{}</p>",
            escape(&empty_list_text(sel, threads))
        );
    }
    let notice = notice.map_or_else(String::new, |n| {
        format!("<div class=\"alert\" role=\"alert\">{}</div>", escape(n))
    });
    format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\"><a href=\"{comments}\">{p}</a> / report</h1></div>\
         <form class=\"card pad findingform\" method=\"get\" action=\"\">\
         <fieldset class=\"verdicts\"><legend>Contents</legend>{r1}{r2}{r3}</fieldset>\
         <fieldset class=\"verdicts\"><legend>Filters</legend><select name=\"verdict\">{verdicts}</select> \
         <select name=\"component\">{comps}</select> \
         <label><input type=\"checkbox\" name=\"history\" value=\"1\"{hist}> include edit history</label> \
         <button class=\"btn small ghost\" type=\"submit\" name=\"apply\" value=\"1\">Apply filters</button></fieldset>\
         <fieldset><legend>Items ({n})</legend><input type=\"hidden\" name=\"sel\" value=\"1\">{list}</fieldset>\
         {notice}<div class=\"actions\"><button class=\"btn\" type=\"submit\" name=\"format\" value=\"pdf\">Download PDF</button>\
         <button class=\"btn ghost\" type=\"submit\" name=\"format\" value=\"html\">Printable report</button>\
         <button class=\"btn ghost\" type=\"submit\" name=\"format\" value=\"md\">Download Markdown</button>\
         <span class=\"muted\">Only ticked items go into the report.</span></div></form>",
        comments = escape(&list_url(project)),
        p = escape(project),
        r1 = radio(Scope::Findings, "findings"),
        r2 = radio(Scope::Open, "open threads"),
        r3 = radio(Scope::All, "all threads"),
        hist = if sel.history { " checked" } else { "" },
        n = matching.len(),
    )
}

/// `GET /p/{project}/report`: the selection form, the printable report
/// (`format=html`) or the Markdown download (`format=md`).
pub(super) async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(project): Path<String>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::ViewComments)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let Some(info) = state.catalog.project(&project) else {
        return not_found(
            &state,
            &headers,
            &principal,
            &format!("No project \"{project}\"."),
        );
    };
    let sel = Selection::parse(uri.query().unwrap_or_default());
    let (store, name) = (state.review.clone(), info.name.clone());
    let threads = match tokio::task::spawn_blocking(move || store.threads(&name, None)).await {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            tracing::error!(error = %e, "review threads not readable");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
        Err(_) => return page_denied(&state, &headers, &crate::Denied::Internal),
    };
    let mut matching: Vec<&Thread> = threads.iter().filter(|t| sel.matches(t)).collect();
    matching.sort_by(|a, b| {
        (a.anchor.path.as_str(), a.anchor.start, a.id).cmp(&(
            b.anchor.path.as_str(),
            b.anchor.start,
            b.id,
        ))
    });
    let chosen: Vec<&Thread> = matching.iter().copied().filter(|t| sel.chosen(t)).collect();
    let download = matches!(sel.format.as_str(), "html" | "md" | "pdf");
    if !download || chosen.is_empty() {
        let notice = (download && chosen.is_empty()).then_some(if matching.is_empty() {
            "Nothing to report: no item matches these filters."
        } else {
            "No item is ticked. Tick at least one item, or Apply filters to start over with all of them."
        });
        let mut c = chrome(&state, &headers, Nav::Projects, "/projects");
        c.principal = Some(&principal);
        return Html(page(
            &format!("Report \u{b7} {project}"),
            &c,
            &format!(
                "{}{}",
                super::comments::no_login_notice(principal.user.as_deref()),
                selection_form(&info.name, &sel, &threads, &matching, notice)
            ),
        ))
        .into_response();
    }
    render(&state, &headers, &principal, &info, &sel, &chosen).await
}

async fn render(
    state: &AppState,
    headers: &HeaderMap,
    principal: &Principal,
    info: &Arc<ProjectInfo>,
    sel: &Selection,
    chosen: &[&Thread],
) -> Response {
    let latest = info.version(lutshark_git::LATEST);
    let owned: Vec<Thread> = chosen.iter().map(|t| (*t).clone()).collect();
    let (inf, lat) = (Arc::clone(info), latest.clone());
    let now = tokio::task::spawn_blocking(move || {
        let refs: Vec<&Thread> = owned.iter().collect();
        compare_with_latest(&inf, lat.as_ref(), &refs)
    })
    .await
    .unwrap_or_default();
    let report = Report {
        project: &info.name,
        generated_at: super::comments::now(),
        generated_by: principal.user.as_deref(),
        about: &state.about,
        latest: latest.as_ref(),
        selection: sel,
        items: chosen
            .iter()
            .map(|t| Item {
                thread: t,
                finding: t.finding(),
                now: now.get(&t.id.0).cloned().unwrap_or(Now::Unknown),
            })
            .collect(),
    };
    tracing::info!(project = %info.name, items = report.items.len(), format = %sel.format, "report generated");
    let date = super::browse::date(report.generated_at);
    if sel.format == "md" {
        return download(
            markdown(&report).into_bytes(),
            "text/markdown; charset=utf-8",
            &report_file_name(&info.name, &date, "md"),
        );
    }
    if sel.format == "pdf" {
        let input = pdf_data(&report).to_string();
        let made =
            tokio::task::spawn_blocking(move || lutshark_pdf::render(PDF_TEMPLATE, &input)).await;
        return match made {
            Ok(Ok(pdf)) => download(
                pdf,
                "application/pdf",
                &report_file_name(&info.name, &date, "pdf"),
            ),
            Ok(Err(e)) => {
                tracing::error!(error = %e, "PDF report failed");
                page_denied(state, headers, &crate::Denied::Internal)
            }
            Err(_) => page_denied(state, headers, &crate::Denied::Internal),
        };
    }
    let mut body = format!(
        "<div class=\"noprint rbar\"><a class=\"btn small ghost\" href=\"?{}\">Change selection</a>\
         <a class=\"btn small ghost\" href=\"?{}\">Download PDF</a>\
         <a class=\"btn small ghost\" href=\"?{}\">Download Markdown</a>\
         <span class=\"muted\">This page can also be printed with the browser's Print command.</span></div>\
         <article class=\"report\">{}",
        escape(&sel.query("", chosen)),
        escape(&sel.query("pdf", chosen)),
        escape(&sel.query("md", chosen)),
        html_header(&report)
    );
    for it in &report.items {
        body.push_str(&html_item(it, sel.history));
    }
    body.push_str("</article>");
    let mut c = chrome(state, headers, Nav::Projects, "/projects");
    c.principal = Some(principal);
    Html(page(&format!("Report \u{b7} {}", info.name), &c, &body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_text_cannot_inject_markup() {
        assert_eq!(
            md("<script>*x*</script> [a](b) | #"),
            "&lt;script&gt;\\*x\\*&lt;/script&gt; \\[a\\](b) \\| \\#"
        );
        let code = md_code("a ``` b\n````", 7);
        assert!(code.starts_with("`````text\n"), "{code}");
        assert!(code.contains("    7 | a ``` b"));
        assert!(code.trim_end().ends_with("`````"));
    }

    #[test]
    fn selections_are_parsed_from_the_query() {
        let s = Selection::parse(
            "scope=all&verdict=fail&component=ADV_ARC.1&sel=1&t=3&t=5&history=1&format=md",
        );
        assert_eq!(s.scope, Scope::All);
        assert_eq!(s.verdict, Some(Verdict::Fail));
        assert_eq!(s.component.as_deref(), Some("ADV_ARC.1"));
        assert_eq!(s.threads, Some(BTreeSet::from([3, 5])));
        assert!(s.history);
        let d = Selection::parse("");
        assert_eq!(d.scope, Scope::Findings);
        assert_eq!(d.threads, None);
        assert_eq!(d.describe(), "findings");
    }
}
