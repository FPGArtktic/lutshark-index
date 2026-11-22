// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Comparing two versions of a project: changed files and a graphical,
//! syntax-coloured per-file diff (side by side or unified).
//!
//! URLs: `/p/{project}/compare?from=&to=` and
//! `/p/{project}/compare/file?from=&to=&path=&layout=split|unified&context=3|all`.
//! `from` and `to` are any version name (latest, branch, tag, full commit
//! id). Everything is read from git objects; no external `git diff` runs.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Response};
use lutshark_auth::Permission;
use lutshark_git::{ChangeKind, CommitInfo, CommitRange, GitError, Version};
use lutshark_model::{Language, RepoPath};
use serde::Deserialize;
use similar::{DiffTag, TextDiff};

use super::browse::{
    code_lines, human_size, ident_url, not_found, path_url, version_label, version_panel_titled,
};
use super::{chrome, empty_state, page_denied, url_encode};
use crate::catalog::ProjectInfo;
use crate::html::{Nav, escape, icon, page};
use crate::{AppState, access};

/// Lines of unchanged context around each change.
const CONTEXT: usize = 3;
/// Files larger than this are compared by content id only.
const MAX_DIFF_BYTES: usize = 2 << 20;
/// Line statistics are computed for at most this many files.
const MAX_STAT_FILES: usize = 300;
/// Commits listed between two versions.
const MAX_RANGE: usize = 200;

/// Date and time (UTC) of a Unix timestamp.
fn datetime(secs: i64) -> String {
    let day = super::browse::date(secs);
    let rem = secs.rem_euclid(86_400);
    format!("{day} {:02}:{:02} UTC", rem / 3600, (rem % 3600) / 60)
}

/// The commit card (one commit) or the commit list (several) of a range.
#[allow(clippy::too_many_lines)] // two closely related layouts in one place
fn commits_html(info: &ProjectInfo, range: &CommitRange, only: Option<&[Version]>) -> String {
    let wanted = |c: &CommitInfo| only.is_none_or(|h| h.iter().any(|v| v.commit == c.id));
    let list: Vec<&CommitInfo> = range.commits.iter().filter(|c| wanted(c)).collect();
    let mut s = String::new();
    if list.is_empty() {
        return s;
    }
    let one_commit = range.reached && range.commits.len() == 1 && only.is_none();
    if one_commit {
        let c = list[0];
        let parents: Vec<String> = c
            .parents
            .iter()
            .map(|p| {
                format!(
                    "<a href=\"{}\"><code>{}</code></a>",
                    escape(&super::browse::version_url(&info.name, p.as_str())),
                    p.short()
                )
            })
            .collect();
        let _ = write!(
            s,
            "<div class=\"card commit-card\"><div class=\"commit-head\"><span class=\"avatar\">{initial}</span>\
             <div><div class=\"commit-author\" title=\"{email}\">{author}</div>\
             <div class=\"commit-meta\">{when}{committer} &middot; commit <code>{id}</code>{parents}</div></div></div>\
             <pre class=\"commit-msg\">{msg}</pre></div>",
            initial = escape(
                &c.author
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string()
            ),
            email = escape(&c.email),
            author = escape(&c.author),
            when = datetime(c.time),
            committer = c.committer.as_ref().map_or(String::new(), |n| format!(
                " &middot; committed by {}",
                escape(n)
            )),
            id = escape(c.id.as_str()),
            parents = if parents.is_empty() {
                String::new()
            } else {
                format!(" &middot; parent {}", parents.join(" "))
            },
            msg = escape(&c.message),
        );
        return s;
    }
    let title = if only.is_some() {
        "Commits that changed this file"
    } else {
        "Commits"
    };
    let _ = write!(
        s,
        "<h2 class=\"section\">{title} <span class=\"count-badge\">{}</span></h2>",
        list.len()
    );
    if !range.reached {
        s.push_str(
            "<p class=\"subtitle\">The base version is not an ancestor of the compared version; \
             commits are listed from the compared version backwards.</p>",
        );
    }
    s.push_str("<ul class=\"card list commits\">");
    for c in &list {
        let parent = c
            .parents
            .first()
            .map_or_else(|| c.id.as_str().to_owned(), |p| p.as_str().to_owned());
        let _ = write!(
            s,
            "<li><span class=\"avatar small\" title=\"{email}\">{initial}</span>\
             <span><a class=\"name\" href=\"{href}\" title=\"{full}\">{summary}</a><br>\
             <span class=\"loc\">{author} &middot; {when}</span></span>\
             <span class=\"meta\"><code class=\"hash-pill\">{short}</code></span></li>",
            email = escape(&c.email),
            initial = escape(
                &c.author
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string()
            ),
            href = escape(&compare_url(&info.name, &parent, c.id.as_str(), None)),
            full = escape(&c.message),
            summary = escape(if c.summary.is_empty() {
                "(no message)"
            } else {
                &c.summary
            }),
            author = escape(&c.author),
            when = datetime(c.time),
            short = c.id.short(),
        );
    }
    s.push_str("</ul>");
    if range.truncated {
        let _ = write!(
            s,
            "<p class=\"subtitle\">Only the newest {MAX_RANGE} commits are listed.</p>"
        );
    }
    s
}

/// URL of the comparison page (or of one file's diff when `path` is given).
#[must_use]
pub(super) fn compare_url(project: &str, from: &str, to: &str, path: Option<&str>) -> String {
    let base = format!(
        "/p/{}/compare{}?from={}&to={}",
        url_encode(project),
        if path.is_some() { "/file" } else { "" },
        url_encode(from),
        url_encode(to)
    );
    match path {
        Some(p) => format!("{base}&path={}", url_encode(p)),
        None => base,
    }
}

#[derive(Deserialize, Default)]
pub(super) struct CompareParams {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    layout: String,
    #[serde(default)]
    context: String,
}

struct Pair {
    info: Arc<ProjectInfo>,
    from: Version,
    to: Version,
}

/// Resolves project and both versions; defaults: `to` = latest, `from` =
/// its parent in the recent history.
fn resolve(state: &AppState, project: &str, q: &CompareParams) -> Result<Pair, String> {
    let info = state
        .catalog
        .project(project)
        .ok_or_else(|| format!("No project \"{project}\"."))?;
    let to_name = if q.to.is_empty() {
        lutshark_git::LATEST
    } else {
        q.to.as_str()
    };
    let to = info
        .version(to_name)
        .ok_or_else(|| format!("Unknown version \"{to_name}\"."))?;
    let from = if q.from.is_empty() {
        info.history
            .iter()
            .skip_while(|h| h.commit != to.commit)
            .nth(1)
            .cloned()
            .unwrap_or_else(|| to.clone())
    } else {
        info.version(&q.from)
            .ok_or_else(|| format!("Unknown version \"{}\".", q.from))?
    };
    Ok(Pair { info, from, to })
}

fn is_text(bytes: &[u8]) -> bool {
    !bytes.iter().take(8000).any(|b| *b == 0)
}

/// Lines added and removed, if both sides are small text files.
fn stat(old: &[u8], new: &[u8]) -> Option<(usize, usize)> {
    if old.len() + new.len() > MAX_DIFF_BYTES || !is_text(old) || !is_text(new) {
        return None;
    }
    let (a, b) = (String::from_utf8_lossy(old), String::from_utf8_lossy(new));
    let diff = TextDiff::configure()
        .timeout(Duration::from_secs(1))
        .diff_lines(a.as_ref(), b.as_ref());
    let (mut add, mut del) = (0, 0);
    for op in diff.ops() {
        let (tag, o, n) = op.as_tag_tuple();
        match tag {
            DiffTag::Insert => add += n.len(),
            DiffTag::Delete => del += o.len(),
            DiffTag::Replace => {
                add += n.len();
                del += o.len();
            }
            DiffTag::Equal => {}
        }
    }
    Some((add, del))
}

fn header(
    info: &ProjectInfo,
    pair: &Pair,
    path: Option<&str>,
    extra: &str,
    file_history: Option<&[Version]>,
) -> String {
    let (title_from, title_to) = ("Base version", "Compared version");
    let hint = if file_history.is_some() {
        "commits that changed this file"
    } else {
        "any version"
    };
    let from_panel = version_panel_titled(
        info,
        &pair.from,
        &|v| compare_url(&info.name, v, &pair.to.name, path),
        title_from,
        hint,
        file_history,
    );
    let to_panel = version_panel_titled(
        info,
        &pair.to,
        &|v| compare_url(&info.name, &pair.from.name, v, path),
        title_to,
        hint,
        file_history,
    );
    let swap = compare_url(&info.name, &pair.to.name, &pair.from.name, path);
    let mut crumbs = format!(
        "<a href=\"{}\">{}</a> <span class=\"sep\">/</span> <a href=\"{}\">compare</a>",
        escape(&super::browse::version_url(&info.name, &pair.to.name)),
        escape(&info.name),
        escape(&compare_url(
            &info.name,
            &pair.from.name,
            &pair.to.name,
            None
        )),
    );
    if let Some(p) = path {
        let _ = write!(
            crumbs,
            " <span class=\"sep\">/</span> <span>{}</span>",
            escape(p)
        );
    }
    format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\">{crumbs}</h1></div>\
         <div class=\"compare-bar\">{from_panel}<a class=\"icon-btn swap\" href=\"{swap}\" title=\"Swap\">\
         <span aria-hidden=\"true\">&#8644;</span></a>{to_panel}{extra}</div>",
        swap = escape(&swap),
    )
}

/// A changed file, its added/removed line counts and, for a Quartus Tcl
/// file, its constraint changes, if computed.
type ChangeStat = (
    lutshark_git::Change,
    Option<(usize, usize)>,
    Option<super::cdiff::Changes>,
);

#[allow(clippy::too_many_lines)] // load, then render the change list in one place
pub(super) async fn compare_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project): Path<String>,
    Query(q): Query<CompareParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let pair = match resolve(&state, &project, &q) {
        Ok(p) => p,
        Err(msg) => return not_found(&state, &headers, &principal, &msg),
    };
    let (info, from, to) = (
        Arc::clone(&pair.info),
        pair.from.commit.clone(),
        pair.to.commit.clone(),
    );
    let loaded = tokio::task::spawn_blocking(
        move || -> Result<(Vec<ChangeStat>, CommitRange), GitError> {
            let range = info.repo.commits_between(&from, &to, MAX_RANGE)?;
            let changes = info.repo.diff(&from, &to)?;
            let with_stats = changes.len() <= MAX_STAT_FILES;
            Ok((
                changes
                    .into_iter()
                    .map(|c| {
                        if !with_stats {
                            return (c, None, None);
                        }
                        let repo_path = RepoPath::new(c.path.clone()).ok();
                        let read = |commit| {
                            repo_path
                                .as_ref()
                                .and_then(|p| info.repo.read_file(commit, p).ok())
                                .unwrap_or_default()
                        };
                        let (old, new) = match c.kind {
                            ChangeKind::Added => (None, Some(read(&to))),
                            ChangeKind::Deleted => (Some(read(&from)), None),
                            ChangeKind::Modified => (Some(read(&from)), Some(read(&to))),
                        };
                        let line_stats = stat(
                            old.as_deref().unwrap_or_default(),
                            new.as_deref().unwrap_or_default(),
                        );
                        let constraints = repo_path
                            .as_ref()
                            .and_then(|p| constraint_sides(p, old.as_deref(), new.as_deref()))
                            .map(|(_, o, n)| super::cdiff::compare(&o, &n));
                        (c, line_stats, constraints)
                    })
                    .collect::<Vec<_>>(),
                range,
            ))
        },
    )
    .await;
    let (changes, range) = match loaded {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return not_found(&state, &headers, &principal, &e.to_string()),
        Err(e) => {
            tracing::error!(error = %e, "compare task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };

    let here = compare_url(&pair.info.name, &pair.from.name, &pair.to.name, None);
    let mut c = chrome(&state, &headers, Nav::Projects, &here);
    c.principal = Some(&principal);
    let (adds, dels): (usize, usize) = changes
        .iter()
        .filter_map(|(_, s, _)| *s)
        .fold((0, 0), |(a, d), (x, y)| (a + x, d + y));
    let mut body = header(&pair.info, &pair, None, "", None);
    let _ = write!(
        body,
        "<p class=\"subtitle\"><code>{}</code> &rarr; <code>{}</code> &middot; {} file{} changed &middot; \
         <span class=\"plus\">+{adds}</span> <span class=\"minus\">&minus;{dels}</span>{}</p>",
        escape(&version_label(&pair.from)),
        escape(&version_label(&pair.to)),
        changes.len(),
        if changes.len() == 1 { "" } else { "s" },
        constraint_summary(&changes),
    );
    body.push_str(&commits_html(&pair.info, &range, None));
    if !changes.is_empty() {
        let _ = write!(
            body,
            "<h2 class=\"section\">Changed files <span class=\"count-badge\">{}</span></h2>",
            changes.len()
        );
    }
    if changes.is_empty() {
        body.push_str(&empty_state(
            icon::COMMIT,
            "No differences between these versions.",
        ));
    } else {
        body.push_str("<ul class=\"card list changes\">");
        for (ch, stats, constraints) in &changes {
            let (cls, sign) = match ch.kind {
                ChangeKind::Added => ("added", "+"),
                ChangeKind::Deleted => ("deleted", "&minus;"),
                ChangeKind::Modified => ("modified", "~"),
            };
            let stat_html = stats.map_or_else(
                || "<span class=\"badge\">binary or large</span>".to_owned(),
                |(a, d)| {
                    format!(
                        "<span class=\"plus\">+{a}</span> <span class=\"minus\">&minus;{d}</span>{}",
                        bar(a, d)
                    )
                },
            );
            let _ = write!(
                body,
                "<li><span class=\"tile change {cls}\">{sign}</span>\
                 <a class=\"name\" href=\"{href}\">{path}</a><span class=\"meta stat\">{cons}{stat_html}</span></li>",
                cons = constraints
                    .as_ref()
                    .map_or_else(String::new, constraint_badge),
                href = escape(&compare_url(
                    &pair.info.name,
                    &pair.from.name,
                    &pair.to.name,
                    Some(&ch.path)
                )),
                path = escape(&ch.path),
            );
        }
        body.push_str("</ul>");
    }
    Html(page("Compare", &c, &body)).into_response()
}

/// Constraint commands added and removed over all changed Quartus Tcl
/// files, for the subtitle; empty if none was compared.
fn constraint_summary(changes: &[ChangeStat]) -> String {
    let compared: Vec<&super::cdiff::Changes> =
        changes.iter().filter_map(|(_, _, c)| c.as_ref()).collect();
    if compared.is_empty() {
        return String::new();
    }
    let (add, del) = compared
        .iter()
        .map(|c| c.counts())
        .fold((0, 0), |(a, d), (x, y)| (a + x, d + y));
    let files = compared.iter().filter(|c| c.counts() != (0, 0)).count();
    format!(
        " &middot; constraint commands <span class=\"plus\">+{add}</span> \
         <span class=\"minus\">&minus;{del}</span> in {files} of {} constraint file{}{}",
        compared.len(),
        if compared.len() == 1 { "" } else { "s" },
        if compared.iter().all(|c| c.complete()) {
            ""
        } else {
            " (some only partially evaluated)"
        }
    )
}

/// Badge next to a changed Quartus Tcl file: its constraint changes.
fn constraint_badge(c: &super::cdiff::Changes) -> String {
    let (add, del) = c.counts();
    let (class, title) = if c.complete() {
        ("badge cons", "Commands after evaluation in the Tcl sandbox")
    } else {
        (
            "badge cons partial",
            "Commands after evaluation in the Tcl sandbox; some calls were not executed or failed",
        )
    };
    let text = if add + del == 0 {
        "constraints unchanged".to_owned()
    } else {
        format!("constraints +{add} &minus;{del}")
    };
    format!(
        "<span class=\"{class}\" title=\"{title}\">{text}{}</span>",
        if c.complete() { "" } else { " ?" }
    )
}

/// A five-block bar like GitHub's diffstat.
fn bar(add: usize, del: usize) -> String {
    let total = add + del;
    if total == 0 {
        return String::new();
    }
    let green = ((add * 5) + total / 2) / total;
    let mut s = String::from("<span class=\"diffbar\">");
    for i in 0..5 {
        s.push_str(if i < green {
            "<i class=\"g\"></i>"
        } else {
            "<i class=\"r\"></i>"
        });
    }
    s.push_str("</span>");
    s
}

#[allow(clippy::too_many_lines)] // load, then render both layouts in one place
pub(super) async fn file_diff_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project): Path<String>,
    Query(q): Query<CompareParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let mut pair = match resolve(&state, &project, &q) {
        Ok(p) => p,
        Err(msg) => return not_found(&state, &headers, &principal, &msg),
    };
    let Ok(path) = RepoPath::new(q.path.trim_matches('/')) else {
        return not_found(&state, &headers, &principal, "Invalid path.");
    };
    // Only the commits that changed this file are offered; the default base
    // is the change before the one in effect at `to`.
    let (hist_info, hist_path) = (Arc::clone(&pair.info), path.clone());
    let history = tokio::task::spawn_blocking(move || {
        hist_info
            .repo
            .file_history(
                &hist_path,
                super::browse::FILE_HISTORY,
                super::browse::FILE_HISTORY_SCAN,
            )
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    if q.from.is_empty()
        && let Some(prev) = super::browse::previous_change(&history, &pair.to)
    {
        pair.from = prev.clone();
    }
    let (info, from, to, p) = (
        Arc::clone(&pair.info),
        pair.from.commit.clone(),
        pair.to.commit.clone(),
        path.clone(),
    );
    let catalog = Arc::clone(&state.catalog);
    let loaded = tokio::task::spawn_blocking(move || {
        let read = |c| match crate::submodules::read_file(&catalog, &info, c, &p) {
            Ok(b) => Ok(Some(b)),
            Err(GitError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        };
        let range = info.repo.commits_between(&from, &to, MAX_RANGE)?;
        let (old, new) = (read(&from)?, read(&to)?);
        let sides = constraint_sides(&p, old.as_deref(), new.as_deref());
        Ok::<_, GitError>((old, new, range, sides))
    })
    .await;
    let (old, new, range, sides) = match loaded {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return not_found(&state, &headers, &principal, &e.to_string()),
        Err(e) => {
            tracing::error!(error = %e, "diff task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };
    let split = q.layout != "unified";
    let all = q.context == "all";
    let here = compare_url(
        &pair.info.name,
        &pair.from.name,
        &pair.to.name,
        Some(path.as_str()),
    );
    let mut ctx = chrome(&state, &headers, Nav::Projects, &here);
    ctx.principal = Some(&principal);

    let toggles = format!(
        "<div class=\"tabs diff-tabs\"><a{} href=\"{base}&amp;layout=split{ctx}\">Side by side</a>\
         <a{} href=\"{base}&amp;layout=unified{ctx}\">Unified</a><span class=\"spacer\"></span>\
         <a{} href=\"{base}{lay}\">Changes only</a><a{} href=\"{base}{lay}&amp;context=all\">Whole file</a></div>",
        if split { " class=\"active\"" } else { "" },
        if split { "" } else { " class=\"active\"" },
        if all { "" } else { " class=\"active\"" },
        if all { " class=\"active\"" } else { "" },
        base = escape(&here),
        ctx = if all { "&amp;context=all" } else { "" },
        lay = if split { "" } else { "&amp;layout=unified" },
    );
    let mut body = header(&pair.info, &pair, Some(path.as_str()), "", Some(&history));
    body.push_str(&commits_html(&pair.info, &range, Some(&history)));
    if let Some((lang, o, n)) = &sides {
        let versions = super::cdiff::Versions {
            project: &pair.info.name,
            from: &pair.from.name,
            to: &pair.to.name,
            path: path.as_str(),
        };
        body.push_str(&super::cdiff::section(&versions, *lang, o, n));
        body.push_str("<h2 class=\"section\">Text changes</h2>");
    }
    body.push_str(&toggles);

    let old_b = old.unwrap_or_default();
    let new_b = new.unwrap_or_default();
    if !is_text(&old_b) || !is_text(&new_b) {
        let _ = write!(
            body,
            "{}",
            empty_state(
                icon::FILE,
                &format!(
                    "Binary file: {} \u{2192} {}.",
                    human_size(old_b.len() as u64),
                    human_size(new_b.len() as u64)
                )
            )
        );
        return Html(page(path.as_str(), &ctx, &body)).into_response();
    }
    if old_b.len() + new_b.len() > MAX_DIFF_BYTES {
        body.push_str(&empty_state(icon::FILE, "File too large to compare."));
        return Html(page(path.as_str(), &ctx, &body)).into_response();
    }
    let (a, b) = (
        String::from_utf8_lossy(&old_b),
        String::from_utf8_lossy(&new_b),
    );
    let lang = Language::from_path(&path);
    let name = &pair.info.name;
    let old_lines = code_lines(lang, &a, &|n| ident_url(name, &pair.from.name, n));
    let new_lines = code_lines(lang, &b, &|n| ident_url(name, &pair.to.name, n));
    let diff = TextDiff::configure()
        .timeout(Duration::from_secs(2))
        .diff_lines(a.as_ref(), b.as_ref());
    let groups = if all {
        vec![diff.ops().to_vec()]
    } else {
        diff.grouped_ops(CONTEXT)
    };
    let src_old = |l: usize| format!("{}#L{l}", path_url(name, &pair.from.name, path.as_str()));
    let src_new = |l: usize| format!("{}#L{l}", path_url(name, &pair.to.name, path.as_str()));
    // The `+` of the file view on the compared side: a comment is anchored
    // to that version's line, like one written in the file itself.
    let can_comment = principal.can(Permission::Comment);
    let file_new = path_url(name, &pair.to.name, path.as_str());
    let add = |j: usize| {
        if can_comment {
            let line_no = j + 1;
            format!(
                "<a class=\"addc\" href=\"{}\" title=\"Comment on line {line_no} in {}\">+</a>",
                escape(&format!("{file_new}?comment={line_no}#new")),
                escape(&pair.to.name),
            )
        } else {
            String::new()
        }
    };
    let num_new = |j: usize| num(&src_new, j, &add(j));
    let line = |v: &[String], i: usize| v.get(i).map_or("", String::as_str).to_owned();

    let mut rows = String::new();
    if groups.iter().all(Vec::is_empty) {
        body.push_str(&empty_state(icon::FILE, "No differences in this file."));
        return Html(page(path.as_str(), &ctx, &body)).into_response();
    }
    for (gi, group) in groups.iter().enumerate() {
        if gi > 0 || group.first().is_some_and(|op| op.old_range().start > 0) {
            let _ = write!(
                rows,
                "<tr class=\"gap\"><td colspan=\"{}\">&#8943; unchanged lines hidden &middot; \
                 <a href=\"{}&amp;context=all{}\">show whole file</a></td></tr>",
                if split { 4 } else { 3 },
                escape(&here),
                if split { "" } else { "&amp;layout=unified" }
            );
        }
        for op in group {
            let (tag, olds, news) = op.as_tag_tuple();
            match (tag, split) {
                (DiffTag::Equal, true) => {
                    for (i, j) in olds.clone().zip(news.clone()) {
                        let _ = write!(
                            rows,
                            "<tr class=\"eq\">{}{}{}{}</tr>",
                            num(&src_old, i, ""),
                            cell(&line(&old_lines, i), ""),
                            num_new(j),
                            cell(&line(&new_lines, j), "")
                        );
                    }
                }
                (_, true) => {
                    let len = olds.len().max(news.len());
                    for k in 0..len {
                        let left = olds.clone().nth(k);
                        let right = news.clone().nth(k);
                        let _ = write!(
                            rows,
                            "<tr>{}{}{}{}</tr>",
                            left.map_or_else(
                                || "<td class=\"ln none\"></td>".to_owned(),
                                |i| num(&src_old, i, "")
                            ),
                            left.map_or_else(
                                || "<td class=\"src none\"></td>".to_owned(),
                                |i| cell(&line(&old_lines, i), "del")
                            ),
                            right.map_or_else(|| "<td class=\"ln none\"></td>".to_owned(), num_new),
                            right.map_or_else(
                                || "<td class=\"src none\"></td>".to_owned(),
                                |j| cell(&line(&new_lines, j), "ins")
                            ),
                        );
                    }
                }
                (DiffTag::Equal, false) => {
                    for (i, j) in olds.clone().zip(news.clone()) {
                        let _ = write!(
                            rows,
                            "<tr class=\"eq\">{}{}{}</tr>",
                            num(&src_old, i, ""),
                            num_new(j),
                            cell(&line(&new_lines, j), "")
                        );
                    }
                }
                (_, false) => {
                    for i in olds.clone() {
                        let _ = write!(
                            rows,
                            "<tr>{}<td class=\"ln none\"></td>{}</tr>",
                            num(&src_old, i, ""),
                            cell(&line(&old_lines, i), "del")
                        );
                    }
                    for j in news.clone() {
                        let _ = write!(
                            rows,
                            "<tr><td class=\"ln none\"></td>{}{}</tr>",
                            num_new(j),
                            cell(&line(&new_lines, j), "ins")
                        );
                    }
                }
            }
        }
    }
    let _ = write!(
        body,
        "<div class=\"card code diff {}\"><table>{}<tbody>{rows}</tbody></table></div>",
        if split { "split" } else { "unified" },
        if split {
            "<colgroup><col class=\"lncol\"><col><col class=\"lncol\"><col></colgroup>"
        } else {
            "<colgroup><col class=\"lncol\"><col class=\"lncol\"><col></colgroup>"
        }
    );
    Html(page(path.as_str(), &ctx, &body)).into_response()
}

/// Both versions of a Quartus Tcl file evaluated in the sandbox, if the
/// file is one, changed, and both sides are small text (an absent side
/// issues no commands).
fn constraint_sides(
    path: &RepoPath,
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> Option<(Language, super::cdiff::Side, super::cdiff::Side)> {
    let lang = Language::from_path(path).filter(|l| lutshark_tcl::dialect(*l).is_some())?;
    let (a, b) = (old.unwrap_or_default(), new.unwrap_or_default());
    if old == new || a.len() + b.len() > MAX_DIFF_BYTES || !is_text(a) || !is_text(b) {
        return None;
    }
    let side = |bytes: Option<&[u8]>| {
        let text = bytes.map(String::from_utf8_lossy);
        super::cdiff::Side::evaluate(path, lang, text.as_deref())
    };
    Some((lang, side(old), side(new)))
}

/// Line-number cell of 0-based line `i`; `add` goes before the number.
fn num(src: &dyn Fn(usize) -> String, i: usize, add: &str) -> String {
    format!(
        "<td class=\"ln\">{add}<a href=\"{}\">{}</a></td>",
        escape(&src(i + 1)),
        i + 1
    )
}

fn cell(html: &str, class: &str) -> String {
    if class.is_empty() {
        format!("<td class=\"src\">{html}</td>")
    } else {
        format!("<td class=\"src {class}\">{html}</td>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraint_changes_are_counted_for_tcl_files_only() {
        let sdc = RepoPath::new("t.sdc").unwrap();
        let v = RepoPath::new("t.v").unwrap();
        let (base, next): (&[u8], &[u8]) = (
            b"set p 10\ncreate_clock -period $p [get_ports clk]\n",
            b"set p 8\ncreate_clock -period $p [get_ports clk]\n",
        );
        assert!(constraint_sides(&v, Some(base), Some(next)).is_none());
        assert!(constraint_sides(&sdc, Some(base), Some(base)).is_none());
        let (_, old, new) = constraint_sides(&sdc, Some(base), Some(next)).unwrap();
        let ch = super::super::cdiff::compare(&old, &new);
        assert_eq!(ch.counts(), (1, 1));
        assert_eq!(
            constraint_badge(&ch),
            "<span class=\"badge cons\" title=\"Commands after evaluation in the Tcl sandbox\">\
             constraints +1 &minus;1</span>"
        );
        let (_, old, new) = constraint_sides(&sdc, None, Some(b"mystery x\n")).unwrap();
        let partial = super::super::cdiff::compare(&old, &new);
        assert!(constraint_badge(&partial).contains("constraints unchanged ?"));
        let change = |c| {
            (
                lutshark_git::Change {
                    path: "t.sdc".to_owned(),
                    kind: ChangeKind::Modified,
                },
                None,
                Some(c),
            )
        };
        let summary = constraint_summary(&[change(ch), change(partial)]);
        assert!(summary.contains("+1</span>"), "{summary}");
        assert!(summary.contains("in 1 of 2 constraint files"), "{summary}");
        assert!(
            summary.contains("some only partially evaluated"),
            "{summary}"
        );
    }

    #[test]
    fn stat_counts_lines() {
        assert_eq!(stat(b"a\nb\nc\n", b"a\nB\nc\nd\n"), Some((2, 1)));
        assert_eq!(stat(b"", b"x\n"), Some((1, 0)));
        assert_eq!(stat(b"\0bin", b"x"), None);
    }

    #[test]
    fn diffbar_has_five_blocks() {
        assert_eq!(bar(1, 1).matches("<i ").count(), 5);
        assert_eq!(bar(10, 0).matches("class=\"g\"").count(), 5);
        assert_eq!(bar(0, 0), "");
    }

    #[test]
    fn compare_urls_encode_versions() {
        assert_eq!(
            compare_url("p", "release/1.0", "latest", Some("a b.v")),
            "/p/p/compare/file?from=release%2F1.0&to=latest&path=a%20b.v"
        );
    }
}
