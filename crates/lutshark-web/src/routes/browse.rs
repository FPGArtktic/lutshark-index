// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Project list and source browser, in the spirit of Bootlin Elixir.
//!
//! URLs: `/projects`, `/p/{project}` (redirects to `latest`),
//! `/p/{project}/{version}/source/{path}` where `version` is `latest` or a
//! tag name (percent-encoded), and `/p/{project}/switch?v=&path=` for the
//! version selector. Every value from a repository (names, paths, file
//! contents) is escaped; file contents are shown as text, never as HTML.

use std::fmt::Write as _;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use lutshark_auth::{Permission, Principal};
use lutshark_git::{EntryKind, GitError, Version, VersionKind};
use lutshark_lexical::TokKind;
use lutshark_model::{Language, RepoPath};
use serde::Deserialize;

use super::{chrome, empty_state, enum_name, page_denied, url_encode};
use crate::catalog::{ProjectInfo, language_name};
use crate::html::{Nav, escape, icon, page, svg};
use crate::{AppState, access};

/// In a file's history (newest first), the change before the one that is
/// in effect at version `v`: the natural base for comparing that file.
pub(super) fn previous_change<'a>(history: &'a [Version], v: &Version) -> Option<&'a Version> {
    let current = history
        .iter()
        .position(|c| c.commit == v.commit || c.time <= v.time)?;
    history.get(current + 1)
}

/// Commits listed in a file's history.
pub(super) const FILE_HISTORY: usize = 50;
/// Commits examined to find them.
pub(super) const FILE_HISTORY_SCAN: usize = 5000;

/// Bytes inspected to decide whether a file is binary.
const BINARY_SNIFF: usize = 8000;

pub(super) fn version_url(project: &str, version: &str) -> String {
    format!("/p/{}/{}/source/", url_encode(project), url_encode(version))
}

pub(super) fn path_url(project: &str, version: &str, path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(url_encode).collect();
    format!("{}{}", version_url(project, version), encoded.join("/"))
}

/// Civil date (UTC) of a Unix timestamp, `YYYY-MM-DD`.
pub(super) fn date(secs: i64) -> String {
    // Howard Hinnant's days-to-civil algorithm.
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub(super) fn version_label(v: &Version) -> String {
    match &v.kind {
        VersionKind::Latest { branch: Some(b) } => {
            format!("latest ({b} @ {})", v.commit.short())
        }
        VersionKind::Latest { branch: None } => format!("latest (@ {})", v.commit.short()),
        VersionKind::Tag | VersionKind::Branch => format!("{} @ {}", v.name, v.commit.short()),
        VersionKind::Commit { .. } => v.commit.short().to_owned(),
    }
}

/// Dropdown with every version of the project (no JavaScript: a
/// `<details>` element). `target` maps a version name to the URL of the
/// current page in that version.
pub(super) fn version_panel(
    info: &ProjectInfo,
    current: &Version,
    target: &dyn Fn(&str) -> String,
) -> String {
    version_panel_titled(
        info,
        current,
        target,
        "Switch version",
        "same page, other version",
        None,
    )
}

/// [`version_panel`] with a custom heading; with `file_history`, the
/// commits that changed the file are offered instead of the recent ones.
pub(super) fn version_panel_titled(
    info: &ProjectInfo,
    current: &Version,
    target: &dyn Fn(&str) -> String,
    title: &str,
    hint: &str,
    file_history: Option<&[Version]>,
) -> String {
    let item = |v: &Version, ico: &str, label: &str, sub: Option<&str>| {
        let here = v.name == current.name;
        let sub = sub.map_or(String::new(), |t| {
            format!("<span class=\"vsub\">{}</span>", escape(t))
        });
        format!(
            "<a class=\"vitem{cur}\" href=\"{href}\">{ico}<span class=\"vtext\"><span class=\"vname\">{label}</span>{sub}</span>\
             <span class=\"vside\"><code class=\"hash\">{hash}</code><span class=\"vdate\">{date}</span></span>{check}</a>",
            cur = if here { " current" } else { "" },
            href = escape(&target(&v.name)),
            ico = svg(ico),
            label = escape(label),
            hash = v.commit.short(),
            date = date(v.time),
            check = if here {
                svg(icon::CHECK)
            } else {
                String::new()
            },
        )
    };
    let section = |title: &str, items: Vec<String>| {
        if items.is_empty() {
            return String::new();
        }
        format!(
            "<div class=\"vsection\"><h3>{title}<span class=\"count\">{}</span></h3>{}</div>",
            items.len(),
            items.concat()
        )
    };
    let of = |pred: &dyn Fn(&Version) -> bool| -> Vec<&Version> {
        info.versions.iter().filter(|v| pred(v)).collect()
    };
    let latest: Vec<String> = of(&|v| matches!(v.kind, VersionKind::Latest { .. }))
        .into_iter()
        .map(|v| {
            let sub = match &v.kind {
                VersionKind::Latest { branch: Some(b) } => format!("HEAD of {b}"),
                _ => "HEAD".to_owned(),
            };
            item(v, icon::COMMIT, "latest", Some(&sub))
        })
        .collect();
    let local: Vec<String> = of(&|v| v.kind == VersionKind::Branch && !v.name.contains('/'))
        .into_iter()
        .map(|v| item(v, icon::BRANCH, &v.name, None))
        .collect();
    let remote: Vec<String> = of(&|v| v.kind == VersionKind::Branch && v.name.contains('/'))
        .into_iter()
        .map(|v| item(v, icon::REMOTE, &v.name, None))
        .collect();
    let tags: Vec<String> = of(&|v| v.kind == VersionKind::Tag)
        .into_iter()
        .map(|v| item(v, icon::TAG, &v.name, None))
        .collect();
    let commit_item = |v: &Version| {
        let summary = match &v.kind {
            VersionKind::Commit { summary } => summary.as_str(),
            _ => "",
        };
        let title = if summary.is_empty() {
            v.commit.short()
        } else {
            summary
        };
        item(v, icon::COMMIT, title, None)
    };
    // For a single file, the commits that changed it replace the recent
    // commits of the project; branches and tags stay (the file may be
    // absent there, which its page then says).
    let commits = match file_history {
        Some(h) => section("Changes to this file", h.iter().map(commit_item).collect()),
        None => section(
            "Recent commits",
            info.history.iter().map(commit_item).collect(),
        ),
    };
    let current_icon = match current.kind {
        VersionKind::Tag => icon::TAG,
        VersionKind::Branch => icon::BRANCH,
        _ => icon::COMMIT,
    };
    format!(
        "<details class=\"versions\"><summary>{ico}<span class=\"vlabel\">{label}</span></summary>\
         <div class=\"panel\"><div class=\"phead\">{title}<span>{hint}</span></div>\
         {latest}{local}{remote}{tags}{commits}</div></details>",
        ico = svg(current_icon),
        label = escape(&version_label(current)),
        title = escape(title),
        hint = escape(hint),
        latest = section("Latest", latest),
        local = section("Branches", local),
        remote = section("Remote branches", remote),
        tags = section("Tags", tags),
    )
}

/// Indexed files per language in a version, most first, so that one can
/// tell from the project list what the index can say about a project.
fn language_mix(report: &lutshark_model::CoverageReport) -> String {
    const SHOWN: usize = 6;
    let mut counts: std::collections::BTreeMap<Language, usize> = std::collections::BTreeMap::new();
    for e in &report.entries {
        if let Some(l) = e.language {
            *counts.entry(l).or_default() += 1;
        }
    }
    if counts.is_empty() {
        return String::new();
    }
    let mut by_count: Vec<(Language, usize)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut s = String::from("<span class=\"langmix\">");
    for (l, n) in by_count.iter().take(SHOWN) {
        let _ = write!(
            s,
            "<span class=\"lang\">{} <b>{n}</b></span>",
            escape(&crate::catalog::language_name(*l))
        );
    }
    if by_count.len() > SHOWN {
        let _ = write!(
            s,
            "<span class=\"lang\">+{} more</span>",
            by_count.len() - SHOWN
        );
    }
    s.push_str("</span>");
    s
}

/// HTML of the project list (shared by `/projects` and the start page).
pub(super) fn project_list(state: &AppState, principal: &Principal) -> String {
    let projects = state.catalog.projects();
    let mut s = String::new();
    if projects.is_empty() {
        s.push_str(&empty_state(
            icon::FOLDER,
            "No projects yet. Put git repositories into the repository directory ([repos] root).",
        ));
    } else {
        s.push_str("<ul class=\"card list\">");
        for p in &projects {
            let tags = p
                .versions
                .iter()
                .filter(|v| v.kind == VersionKind::Tag)
                .count();
            let latest = p.versions.first();
            let mix = latest
                .and_then(|v| state.store.coverage(&v.commit).ok())
                .map_or_else(String::new, |r| language_mix(&r));
            let _ = write!(
                s,
                "<li><span class=\"tile\">{ico}</span><span><a class=\"name\" href=\"{href}\">{name}</a><br>\
                 <span class=\"loc\">{latest}</span>{mix}</span><span class=\"meta\">\
                 <span class=\"badge\">{tags} tag{plural}</span>{date}</span></li>",
                ico = svg(icon::FOLDER),
                href = escape(&version_url(&p.name, lutshark_git::LATEST)),
                name = escape(&p.name),
                latest = escape(&latest.map_or_else(|| "no commits".to_owned(), version_label)),
                plural = if tags == 1 { "" } else { "s" },
                date = latest
                    .map(|v| format!("<span class=\"badge\">{}</span>", date(v.time)))
                    .unwrap_or_default(),
            );
        }
        s.push_str("</ul>");
    }
    let report = state.catalog.report();
    if principal.can(Permission::ViewCoverage) && !report.skipped.is_empty() {
        s.push_str(
            "<h2 class=\"section\">Not indexed</h2><div class=\"card\"><table class=\"grid\">\
             <thead><tr><th>Directory</th><th>Reason</th></tr></thead><tbody>",
        );
        for (path, reason) in &report.skipped {
            let _ = write!(
                s,
                "<tr><td><code>{}</code></td><td>{}</td></tr>",
                escape(&path.display().to_string()),
                escape(reason)
            );
        }
        s.push_str("</tbody></table></div>");
    }
    s
}

pub(super) async fn projects_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let mut c = chrome(&state, &headers, Nav::Projects, "/projects");
    c.principal = Some(&principal);
    let body = format!(
        "<h1>Projects</h1><p class=\"subtitle\">Browse every project by tag or latest commit. \
         Below each name: its files per language in the latest version.</p>{}",
        project_list(&state, &principal)
    );
    Html(page("Projects", &c, &body)).into_response()
}

pub(super) async fn project_root(Path(project): Path<String>) -> Redirect {
    Redirect::to(&version_url(&project, lutshark_git::LATEST))
}

pub(super) async fn version_root(Path((project, version)): Path<(String, String)>) -> Redirect {
    Redirect::to(&version_url(&project, &version))
}

#[derive(Deserialize)]
pub(super) struct SwitchParams {
    v: String,
    #[serde(default)]
    path: String,
}

pub(super) async fn switch_version(
    Path(project): Path<String>,
    Query(q): Query<SwitchParams>,
) -> Redirect {
    let path = q.path.trim_matches('/');
    if path.is_empty() || RepoPath::new(path).is_err() {
        Redirect::to(&version_url(&project, &q.v))
    } else {
        Redirect::to(&path_url(&project, &q.v, path))
    }
}

#[derive(Deserialize, Default)]
pub(super) struct ViewParams {
    /// `source` shows Markdown files as text instead of rendered.
    #[serde(default)]
    view: String,
    /// Identifier whose declarations and references in the file are
    /// marked (set by the links of the identifier page).
    #[serde(default)]
    mark: String,
    /// The marked line the reader went to; kept as text so that a
    /// malformed value is ignored instead of failing the page.
    #[serde(default)]
    at: String,
    /// Lines to open a review thread on (`N` or `N-M`).
    #[serde(default)]
    comment: String,
    /// `problems`: the Evaluated view shows only lines with unknown
    /// commands or Tcl errors.
    #[serde(default)]
    only: String,
}

/// Lines of one file that declare or reference a marked identifier.
pub(super) struct Marks {
    /// The identifier, as requested.
    name: String,
    /// Line -> `true` for a declaration, `false` for a reference only.
    lines: std::collections::BTreeMap<u32, bool>,
    /// The marked line the reader went to, if it is one of `lines`.
    at: Option<u32>,
}

impl Marks {
    /// Link to marked `line`: the page again, with `line` as the current
    /// position, scrolled to it.
    fn href(&self, line: u32) -> String {
        format!("?mark={}&at={line}#L{line}", url_encode(&self.name))
    }

    /// The marked lines before and after the current one (the first marked
    /// line is "next" when there is no current one).
    fn neighbours(&self) -> (Option<u32>, Option<u32>) {
        match self.at {
            Some(at) => (
                self.lines.range(..at).next_back().map(|(l, _)| *l),
                self.lines.range(at + 1..).next().map(|(l, _)| *l),
            ),
            None => (None, self.lines.keys().next().copied()),
        }
    }
}

/// Looks up the declarations and references of `name` in `path`.
async fn file_marks(
    state: &AppState,
    info: &Arc<ProjectInfo>,
    v: &Version,
    path: &RepoPath,
    name: &str,
    at: &str,
) -> Option<Marks> {
    if name.is_empty() || name.len() > 256 {
        return None;
    }
    let (st, inf, commit, n) = (
        state.clone(),
        Arc::clone(info),
        v.commit.clone(),
        name.to_owned(),
    );
    let ident = tokio::task::spawn_blocking(move || {
        crate::catalog::index_commit(
            &inf.repo,
            &commit,
            st.store.as_ref(),
            st.frontends.as_slice(),
            &inf.builds,
            &|c| st.catalog.owner_of(c),
        )
        .ok()?;
        st.store.identifier(&commit, &n).ok()
    })
    .await
    .ok()??;
    let mut lines = std::collections::BTreeMap::new();
    for r in ident.references.iter().filter(|r| &r.location.path == path) {
        lines.entry(r.location.start.line()).or_insert(false);
    }
    for d in ident
        .definitions
        .iter()
        .filter(|d| &d.location.path == path)
    {
        lines.insert(d.location.start.line(), true);
    }
    let at = at.parse().ok().filter(|l| lines.contains_key(l));
    Some(Marks {
        name: name.to_owned(),
        lines,
        at,
    })
}

pub(super) async fn source_root(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version)): Path<(String, String)>,
    Query(q): Query<ViewParams>,
) -> Response {
    source(state, headers, project, version, String::new(), q).await
}

pub(super) async fn source_path(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version, path)): Path<(String, String, String)>,
    Query(q): Query<ViewParams>,
) -> Response {
    source(state, headers, project, version, path, q).await
}

enum View {
    /// Entries, if present the README (name and bytes), and for a
    /// directory inside a mounted submodule the project and commit its
    /// files come from.
    Dir(
        Vec<lutshark_git::DirEntry>,
        Option<(String, Vec<u8>)>,
        Option<(String, lutshark_model::CommitId)>,
    ),
    /// File content and the commits that changed the file.
    File(Vec<u8>, Vec<Version>),
}

pub(super) fn not_found(
    state: &AppState,
    headers: &HeaderMap,
    principal: &Principal,
    text: &str,
) -> Response {
    let mut c = chrome(state, headers, Nav::Projects, "/projects");
    c.principal = Some(principal);
    (
        StatusCode::NOT_FOUND,
        Html(page(
            "Not found",
            &c,
            &format!("<h1>Not found</h1>{}", empty_state(icon::FILE, text)),
        )),
    )
        .into_response()
}

#[allow(clippy::too_many_lines)] // load, then render directory/file/Markdown in one place
async fn source(
    state: AppState,
    headers: HeaderMap,
    project: String,
    version: String,
    raw_path: String,
    params: ViewParams,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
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
    let Some(v) = info.version(&version) else {
        return not_found(
            &state,
            &headers,
            &principal,
            &format!("Project \"{project}\" has no version \"{version}\"."),
        );
    };
    let trimmed = raw_path.trim_end_matches('/');
    let path = if trimmed.is_empty() {
        None
    } else {
        match RepoPath::new(trimmed) {
            Ok(p) => Some(p),
            Err(_) => {
                return not_found(&state, &headers, &principal, "Invalid path.");
            }
        }
    };

    let repo_info = Arc::clone(&info);
    let commit = v.commit.clone();
    let p2 = path.clone();
    let catalog = Arc::clone(&state.catalog);
    let loaded = tokio::task::spawn_blocking(move || -> Result<View, GitError> {
        let repo = &repo_info.repo;
        let cat = catalog.as_ref();
        let dir = |d: Option<&RepoPath>| -> Result<View, GitError> {
            let entries = crate::submodules::list_dir(cat, &repo_info, &commit, d)?;
            let readme = crate::markdown::readme(
                entries
                    .iter()
                    .filter(|e| e.kind == EntryKind::File)
                    .map(|e| e.name.as_str()),
            )
            .and_then(|name| {
                let full = d.map_or_else(|| name.to_owned(), |d| format!("{d}/{name}"));
                let full = RepoPath::new(full).ok()?;
                let bytes = crate::submodules::read_file(cat, &repo_info, &commit, &full).ok()?;
                Some((name.to_owned(), bytes))
            });
            let mount = crate::submodules::mount_note(cat, &repo_info, &commit, d);
            Ok(View::Dir(entries, readme, mount))
        };
        match &p2 {
            None => dir(None),
            Some(p) if crate::submodules::is_dir(cat, &repo_info, &commit, p)? => dir(Some(p)),
            Some(p) => {
                let bytes = crate::submodules::read_file(cat, &repo_info, &commit, p)?;
                let history = repo
                    .file_history(p, FILE_HISTORY, FILE_HISTORY_SCAN)
                    .unwrap_or_default();
                Ok(View::File(bytes, history))
            }
        }
    })
    .await;
    let view = match loaded {
        Ok(Ok(view)) => view,
        Ok(Err(GitError::NotFound(why))) => {
            // A submodule no project has: say which, not just "not found".
            let msg = if why.contains("git submodule") {
                format!("{why}.")
            } else {
                format!("\"{trimmed}\" does not exist in {version}.")
            };
            return not_found(&state, &headers, &principal, &msg);
        }
        Ok(Err(e)) => {
            return render(
                &state,
                &headers,
                &principal,
                &info,
                &v,
                path.as_ref(),
                &empty_state(icon::FILE, &e.to_string()),
                None,
            );
        }
        Err(e) => {
            tracing::error!(error = %e, "source view task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };
    let marks = match (&view, &path) {
        (View::File(..), Some(p)) if !params.mark.is_empty() => {
            file_marks(&state, &info, &v, p, &params.mark, &params.at).await
        }
        _ => None,
    };
    let review = match (&view, &path) {
        (View::File(..), Some(p)) => {
            super::comments::file_review(
                &state,
                &principal,
                &info.name,
                &v,
                p,
                params.view == "source",
                &params.comment,
            )
            .await
        }
        _ => None,
    };
    let source_href = path.as_ref().map_or_else(String::new, |p| {
        format!("{}?view=source", path_url(&info.name, &v.name, p.as_str()))
    });
    let elsewhere = review
        .as_ref()
        .map(|r| r.elsewhere(&source_href))
        .unwrap_or_default();
    let to_url = |p: &str| path_url(&info.name, &v.name, p);
    let raw = |p: &str| super::raw::raw_url(&info.name, &v.name, p);
    // An included file is linked only if it exists next to the file that
    // includes it (no include search paths are known).
    let include = |name: &str| -> Option<String> {
        let file = path.as_ref()?.as_str();
        let dir = file.rfind('/').map_or("", |i| &file[..=i]);
        let target = crate::platform::join(dir, name)?;
        let rp = RepoPath::new(target.clone()).ok()?;
        info.repo
            .read_file(&v.commit, &rp)
            .ok()
            .map(|_| path_url(&info.name, &v.name, &target))
    };
    let history = match &view {
        View::File(_, h) => Some(h.clone()),
        View::Dir(..) => None,
    };
    let content = match view {
        View::Dir(entries, readme, mount) => {
            let mut html = mount.map_or_else(String::new, |(project, commit)| {
                format!(
                    "<div class=\"alert note\" role=\"note\">Git submodule: these files come \
                     from project <a href=\"{}\">{}</a> at commit <code>{}</code>, read-only, \
                     and are indexed as part of this commit.</div>",
                    escape(&version_url(&project, commit.as_str())),
                    escape(&project),
                    escape(commit.short())
                )
            });
            html.push_str(&render_dir(&info.name, &v.name, path.as_ref(), &entries));
            if let Some((name, bytes)) = readme {
                let dir = path.as_ref().map_or("", RepoPath::as_str);
                let full = if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                };
                let body = crate::markdown::render(
                    &String::from_utf8_lossy(&bytes),
                    &crate::markdown::Links {
                        dir,
                        to_url: &to_url,
                        raw_url: &raw,
                    },
                );
                let _ = write!(
                    html,
                    "<div class=\"card md\"><div class=\"mdhead\">{}<a href=\"{}\">{}</a></div>\
                     <article class=\"markdown\">{body}</article></div>",
                    svg(icon::FILE),
                    escape(&to_url(&full)),
                    escape(&name)
                );
            }
            html
        }
        View::File(bytes, _) => {
            let md = path
                .as_ref()
                .is_some_and(|p| crate::markdown::is_markdown(p.as_str()));
            let image = path
                .as_ref()
                .and_then(|p| super::raw::image_type(p.as_str(), &bytes));
            if let (Some(mime), Some(p)) = (image, path.as_ref())
                && (mime != super::raw::SVG || params.view != "source")
            {
                let name = p.as_str().rsplit('/').next().unwrap_or_default();
                let tabs = if mime == super::raw::SVG {
                    "<div class=\"tabs\"><a class=\"active\" href=\"?\">Preview</a><a href=\"?view=source\">Source</a></div>"
                } else {
                    ""
                };
                format!(
                    "{tabs}{elsewhere}<div class=\"filebar\"><span class=\"badge\">{}</span><span class=\"badge\">{}</span></div>{}",
                    escape(mime),
                    human_size(bytes.len() as u64),
                    super::raw::preview(&info.name, &v.name, p.as_str(), name)
                )
            } else if md && params.view != "source" {
                let p = path.as_ref().map_or("", RepoPath::as_str);
                let dir = p.rsplit_once('/').map_or("", |(d, _)| d);
                let body = crate::markdown::render(
                    &String::from_utf8_lossy(&bytes),
                    &crate::markdown::Links {
                        dir,
                        to_url: &to_url,
                        raw_url: &raw,
                    },
                );
                format!(
                    "<div class=\"tabs\"><a class=\"active\" href=\"?\">Rendered</a><a href=\"?view=source\">Source</a></div>{elsewhere}\
                     <div class=\"card md\"><article class=\"markdown\">{body}</article></div>"
                )
            } else if let Some(lang) = path
                .as_ref()
                .and_then(Language::from_path)
                .filter(|l| lutshark_tcl::dialect(*l).is_some())
            {
                let evaluated = params.view == "evaluated";
                let tabs = format!(
                    "<div class=\"tabs\"><a{} href=\"?\">Source</a><a{} href=\"?view=evaluated\">Evaluated (Tcl sandbox)</a></div>",
                    if evaluated { "" } else { " class=\"active\"" },
                    if evaluated { " class=\"active\"" } else { "" },
                );
                if evaluated {
                    let only = params.only == "problems";
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let (p, n, ver) = (path.clone(), info.name.clone(), v.name.clone());
                    let html = tokio::task::spawn_blocking(move || {
                        p.map_or_else(String::new, |p| {
                            super::evaluated::render(&n, &ver, &p, lang, &text, only)
                        })
                    })
                    .await
                    .unwrap_or_default();
                    let elsewhere = review
                        .as_ref()
                        .map(|r| r.elsewhere("?"))
                        .unwrap_or_default();
                    format!("{tabs}{elsewhere}{html}")
                } else {
                    format!(
                        "{tabs}{}",
                        render_file(
                            &info.name,
                            &v.name,
                            path.as_ref(),
                            &bytes,
                            marks.as_ref(),
                            review.as_ref(),
                            &include,
                        )
                    )
                }
            } else if let Some(p) = path
                .as_ref()
                .filter(|p| Language::from_path(p).is_some_and(lutshark_qsys::handles))
            {
                let system = params.view == "system";
                let tabs = format!(
                    "<div class=\"tabs\"><a{} href=\"?\">Source</a><a{} href=\"?view=system\">System</a></div>",
                    if system { "" } else { " class=\"active\"" },
                    if system { " class=\"active\"" } else { "" },
                );
                if system {
                    let elsewhere = review
                        .as_ref()
                        .map(|r| r.elsewhere("?"))
                        .unwrap_or_default();
                    format!(
                        "{tabs}{elsewhere}{}",
                        super::system::render(
                            &info.name,
                            &v.name,
                            p,
                            &String::from_utf8_lossy(&bytes)
                        )
                    )
                } else {
                    format!(
                        "{tabs}{}",
                        render_file(
                            &info.name,
                            &v.name,
                            path.as_ref(),
                            &bytes,
                            marks.as_ref(),
                            review.as_ref(),
                            &include,
                        )
                    )
                }
            } else {
                let tabs = if md {
                    "<div class=\"tabs\"><a href=\"?\">Rendered</a><a class=\"active\" href=\"?view=source\">Source</a></div>"
                } else if image == Some(super::raw::SVG) {
                    "<div class=\"tabs\"><a href=\"?\">Preview</a><a class=\"active\" href=\"?view=source\">Source</a></div>"
                } else {
                    ""
                };
                format!(
                    "{tabs}{}",
                    render_file(
                        &info.name,
                        &v.name,
                        path.as_ref(),
                        &bytes,
                        marks.as_ref(),
                        review.as_ref(),
                        &include,
                    )
                )
            }
        }
    };
    render(
        &state,
        &headers,
        &principal,
        &info,
        &v,
        path.as_ref(),
        &content,
        history.as_deref(),
    )
}

#[allow(clippy::too_many_arguments)] // page context plus optional file history
fn render(
    state: &AppState,
    headers: &HeaderMap,
    principal: &Principal,
    info: &ProjectInfo,
    v: &Version,
    path: Option<&RepoPath>,
    content: &str,
    file_history: Option<&[Version]>,
) -> Response {
    let here = path.map_or_else(
        || version_url(&info.name, &v.name),
        |p| path_url(&info.name, &v.name, p.as_str()),
    );
    let mut c = chrome(state, headers, Nav::Projects, &here);
    c.principal = Some(principal);

    let target = |name: &str| match path {
        Some(p) => path_url(&info.name, name, p.as_str()),
        None => version_url(&info.name, name),
    };
    let panel = match file_history {
        Some(h) => version_panel_titled(
            info,
            v,
            &target,
            "File history",
            "commits that changed this file",
            Some(h),
        ),
        None => version_panel(info, v, &target),
    };
    let mut crumbs = format!(
        "<a href=\"{}\">{}</a>",
        escape(&version_url(&info.name, &v.name)),
        escape(&info.name)
    );
    if let Some(p) = path {
        let mut acc = String::new();
        for part in p.as_str().split('/') {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            let _ = write!(
                crumbs,
                " <span class=\"sep\">/</span> <a href=\"{}\">{}</a>",
                escape(&path_url(&info.name, &v.name, &acc)),
                escape(part)
            );
        }
    }
    let base = match file_history {
        // The previous change to this file, older than the version shown.
        Some(h) => previous_change(h, v).map_or_else(|| v.name.clone(), |c| c.name.clone()),
        None => info
            .history
            .iter()
            .skip_while(|h| h.commit != v.commit)
            .nth(1)
            .or_else(|| info.history.get(1))
            .map_or_else(|| v.name.clone(), |h| h.name.clone()),
    };
    let compare = format!(
        "<a class=\"btn ghost\" href=\"{}\">Compare</a>",
        escape(&super::diff::compare_url(
            &info.name,
            &base,
            &v.name,
            path.map(RepoPath::as_str)
        ))
    );
    let coverage = if principal.can(Permission::ViewCoverage) {
        format!(
            "<a class=\"btn ghost\" href=\"/coverage?project={}&amp;commit={}\" \
             title=\"Index completeness of this version\">Index completeness</a>",
            escape(&url_encode(&info.name)),
            escape(v.commit.as_str())
        )
    } else {
        String::new()
    };
    let comments = if principal.can(Permission::ViewComments) {
        // The report sits next to the comments it is made from, not only
        // inside the comment list.
        format!(
            "<a class=\"btn ghost\" href=\"{}\">Security Evaluation Comments</a>\
             <a class=\"btn ghost\" href=\"/p/{}/report\">Report</a>",
            escape(&super::comments::list_url(&info.name)),
            escape(&url_encode(&info.name))
        )
    } else {
        String::new()
    };
    // Two groups: choosing the version (top right), and the pages about
    // this version and its review (next to the commit they refer to).
    let related = format!("{coverage}{comments}");
    let related = if related.is_empty() {
        related
    } else {
        format!("<nav class=\"btn-group\" aria-label=\"About this version\">{related}</nav>")
    };
    let body = format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\">{crumbs}</h1>\
         <div class=\"tgroup\">{panel}{compare}</div></div>\
         <div class=\"subbar\"><p class=\"subtitle\">Commit <code>{commit}</code> &middot; {date}</p>{related}</div>\
         {content}",
        commit = escape(v.commit.as_str()),
        date = date(v.time),
    );
    let title = format!("{} {}", info.name, path.map_or("", RepoPath::as_str));
    Html(page(&title, &c, &body)).into_response()
}

pub(super) fn human_size(n: u64) -> String {
    #[allow(clippy::cast_precision_loss)] // display only, rounding is fine
    let f = n as f64;
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", f / 1024.0)
    } else {
        format!("{:.1} MiB", f / (1024.0 * 1024.0))
    }
}

fn render_dir(
    project: &str,
    version: &str,
    dir: Option<&RepoPath>,
    entries: &[lutshark_git::DirEntry],
) -> String {
    if entries.is_empty() {
        return empty_state(icon::FOLDER, "Empty directory.");
    }
    let mut s = String::from("<ul class=\"card list files\">");
    if let Some(d) = dir {
        let parent = d.as_str().rsplit_once('/').map_or("", |(p, _)| p);
        let href = if parent.is_empty() {
            version_url(project, version)
        } else {
            path_url(project, version, parent)
        };
        let _ = write!(
            s,
            "<li><span class=\"tile\">{}</span><a class=\"name\" href=\"{}\">..</a><span></span></li>",
            svg(icon::FOLDER),
            escape(&href)
        );
    }
    for e in entries {
        let full = match dir {
            Some(d) => format!("{}/{}", d.as_str(), e.name),
            None => e.name.clone(),
        };
        let (ico, meta) = match e.kind {
            EntryKind::Dir => (icon::FOLDER, String::new()),
            EntryKind::File => (icon::FILE, e.size.map(human_size).unwrap_or_default()),
            EntryKind::Symlink => (icon::FILE, "symbolic link".to_owned()),
            EntryKind::Submodule => (icon::FOLDER, "submodule".to_owned()),
        };
        let lang = RepoPath::new(full.clone())
            .ok()
            .and_then(|p| Language::from_path(&p))
            .map(|l| format!("<span class=\"badge\">{}</span>", escape(&language_name(l))))
            .unwrap_or_default();
        // A submodule is browsable where a project has its commit; its page
        // says so otherwise.
        let name = if matches!(
            e.kind,
            EntryKind::Dir | EntryKind::File | EntryKind::Submodule
        ) {
            format!(
                "<a class=\"name\" href=\"{}\">{}</a>",
                escape(&path_url(project, version, &full)),
                escape(&e.name)
            )
        } else {
            format!("<span class=\"name\">{}</span>", escape(&e.name))
        };
        let meta = if meta.is_empty() {
            String::new()
        } else {
            format!("<span class=\"badge\">{}</span>", escape(&meta))
        };
        let _ = write!(
            s,
            "<li><span class=\"tile\">{}</span>{name}<span class=\"meta\">{lang}{meta}</span></li>",
            svg(ico)
        );
    }
    s.push_str("</ul>");
    s
}

/// A file, opened with every use of `name` marked.
pub(super) fn marked_file_url(project: &str, version: &str, path: &str, name: &str) -> String {
    format!(
        "{}?mark={}",
        path_url(project, version, path),
        url_encode(name)
    )
}

/// A line of a file, opened with every use of `name` marked and `line`
/// as the current position.
pub(super) fn marked_line_url(
    project: &str,
    version: &str,
    path: &str,
    name: &str,
    line: u32,
) -> String {
    format!(
        "{}&at={line}#L{line}",
        marked_file_url(project, version, path, name)
    )
}

pub(super) fn ident_url(project: &str, version: &str, name: &str) -> String {
    format!(
        "/p/{}/{}/ident/{}",
        url_encode(project),
        url_encode(version),
        url_encode(name)
    )
}

/// Source lines as HTML: syntax classes from the lexical lexers and every
/// identifier linked to its identifier page. Unsupported languages are
/// shown as plain escaped text.
pub(super) fn code_lines(
    lang: Option<Language>,
    text: &str,
    link: &dyn Fn(&str) -> String,
) -> Vec<String> {
    code_lines_with(lang, text, link, &|_| None)
}

/// [`code_lines`], with Verilog macro uses linked to their identifier page
/// and the file of an `` `include ``/`#include` linked when `include`
/// resolves it.
pub(super) fn code_lines_with(
    lang: Option<Language>,
    text: &str,
    link: &dyn Fn(&str) -> String,
    include: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let Some(toks) = lang.and_then(|l| lutshark_lexical::highlight(l, text)) else {
        return text
            .split('\n')
            .map(|l| escape(l.trim_end_matches('\r')))
            .collect();
    };
    let mut lines = vec![String::new()];
    let mut after_include = false;
    for t in toks {
        let raw = t.text(text);
        // The file name after `include / #include, linked if it resolves.
        let target = if after_include && t.kind == TokKind::Str {
            let name = raw.trim_matches(|c| matches!(c, '"' | '<' | '>'));
            include(name)
        } else {
            None
        };
        if t.kind != TokKind::Space {
            after_include = t.kind == TokKind::Directive
                && (raw == "`include" || raw.trim_start_matches('#').trim() == "include");
        }
        // A Verilog macro use links to the macro like an identifier.
        let macro_name = (t.kind == TokKind::Directive)
            .then(|| lutshark_lexical::verilog::macro_use(raw))
            .flatten();
        let class = match t.kind {
            TokKind::Ident => "id",
            TokKind::Keyword => "kw",
            TokKind::Directive => "dr",
            TokKind::Comment => "cm",
            TokKind::Str => "st",
            TokKind::Number => "nu",
            TokKind::Punct | TokKind::Space => "",
        };
        for (k, seg) in t.text(text).split('\n').enumerate() {
            if k > 0 {
                lines.push(String::new());
            }
            let seg = seg.trim_end_matches('\r');
            if seg.is_empty() {
                continue;
            }
            let Some(cur) = lines.last_mut() else {
                continue;
            };
            if let Some(url) = &target {
                let _ = write!(
                    cur,
                    "<a class=\"st inc\" href=\"{}\" title=\"open the included file\">{}</a>",
                    escape(url),
                    escape(seg)
                );
            } else if let Some(m) = macro_name {
                let _ = write!(
                    cur,
                    "<a class=\"dr\" href=\"{}\">{}</a>",
                    escape(&link(m)),
                    escape(seg)
                );
            } else if class == "id" {
                let _ = write!(
                    cur,
                    "<a class=\"id\" href=\"{}\">{}</a>",
                    escape(&link(seg)),
                    escape(seg)
                );
            } else if class.is_empty() {
                cur.push_str(&escape(seg));
            } else {
                let _ = write!(cur, "<span class=\"{class}\">{}</span>", escape(seg));
            }
        }
    }
    lines
}

/// Buckets of the overview ruler next to a file with marked lines.
const RULER_BUCKETS: usize = 120;

/// The bar above a file with marked lines: what is marked, where the
/// reader is (previous / position / next), one chip per line, and a link
/// that clears the marks.
fn marks_bar(project: &str, version: &str, m: &Marks) -> String {
    let defs = m.lines.values().filter(|d| **d).count();
    let refs = m.lines.len() - defs;
    let (prev, next) = m.neighbours();
    let step = |target: Option<u32>, label: &str, title: &str| match target {
        Some(l) => format!(
            "<a class=\"step\" href=\"{}\" title=\"{title} (line {l})\">{label}</a>",
            escape(&m.href(l))
        ),
        None => format!("<span class=\"step off\">{label}</span>"),
    };
    let position =
        m.at.and_then(|at| m.lines.keys().position(|l| *l == at))
            .map_or_else(
                || format!("\u{2013} / {}", m.lines.len()),
                |i| format!("{} / {}", i + 1, m.lines.len()),
            );
    let mut s = format!(
        "<div class=\"markbar\"><span class=\"mk\"></span><span>Marked: \
         <a href=\"{}\">{}</a> \u{b7} {defs} declaration{} \u{b7} {refs} reference line{}</span>\
         <span class=\"nav\">{}<span class=\"pos\">{position}</span>{}</span><span class=\"lines\">",
        escape(&ident_url(project, version, &m.name)),
        escape(&m.name),
        if defs == 1 { "" } else { "s" },
        if refs == 1 { "" } else { "s" },
        step(prev, "\u{25c0}", "previous"),
        step(next, "\u{25b6}", "next"),
    );
    for (line, def) in &m.lines {
        let mut class = String::from("ref");
        if *def {
            class.push_str(" def");
        }
        if m.at == Some(*line) {
            class.push_str(" on");
        }
        let _ = write!(
            s,
            "<a class=\"{class}\" href=\"{}\">{line}</a>",
            escape(&m.href(*line))
        );
    }
    s.push_str("</span><a class=\"clear\" href=\"?\">Clear</a></div>");
    s
}

/// A strip along the right edge with a tick per marked region, like the
/// overview ruler of an editor. Built from equal flex buckets so that it
/// needs no inline style (the CSP forbids them).
fn marks_ruler(count: usize, m: &Marks) -> String {
    if count == 0 || m.lines.is_empty() {
        return String::new();
    }
    let buckets = count.min(RULER_BUCKETS);
    let mut slots: Vec<Option<(u32, bool)>> = vec![None; buckets];
    for (line, def) in &m.lines {
        let i = (*line as usize).saturating_sub(1) * buckets / count;
        if let Some(slot) = slots.get_mut(i.min(buckets - 1)) {
            match slot {
                Some((_, d)) => *d |= *def,
                None => *slot = Some((*line, *def)),
            }
        }
    }
    let mut s = String::from("<nav class=\"ruler\" aria-label=\"Marked lines\">");
    for slot in slots {
        match slot {
            Some((line, def)) => {
                let _ = write!(
                    s,
                    "<a class=\"{}{}\" href=\"{}\" title=\"line {line}\"></a>",
                    if def { "def" } else { "ref" },
                    if m.at == Some(line) { " on" } else { "" },
                    escape(&m.href(line))
                );
            }
            None => s.push_str("<i></i>"),
        }
    }
    s.push_str("</nav>");
    s
}

fn render_file(
    project: &str,
    version: &str,
    path: Option<&RepoPath>,
    bytes: &[u8],
    marks: Option<&Marks>,
    review: Option<&super::comments::FileReview>,
    include: &dyn Fn(&str) -> Option<String>,
) -> String {
    let language = path.and_then(Language::from_path);
    let lang = language
        .map(|l| format!("<span class=\"badge\">{}</span>", escape(&language_name(l))))
        .unwrap_or_default();
    let size = format!(
        "<span class=\"badge\">{}</span>",
        human_size(bytes.len() as u64)
    );
    if bytes.iter().take(BINARY_SNIFF).any(|b| *b == 0) {
        return format!(
            "<div class=\"filebar\">{lang}{size}</div>{}",
            empty_state(icon::FILE, "Binary file, not shown.")
        );
    }
    let text = String::from_utf8_lossy(bytes);
    let lossy = matches!(text, std::borrow::Cow::Owned(_));
    let lines = code_lines_with(
        language,
        &text,
        &|name| ident_url(project, version, name),
        include,
    );
    let count = if text.ends_with('\n') {
        lines.len().saturating_sub(1)
    } else {
        lines.len()
    };
    let layout = review.map(|r| r.layout(&text));
    let mut s = format!(
        "<div class=\"filebar\">{lang}{size}<span class=\"badge\">{count} line{}</span>{}</div>{}{}\
         <div class=\"card code\">{}<table><tbody>",
        if count == 1 { "" } else { "s" },
        if lossy {
            "<span class=\"badge partial\">invalid UTF-8 replaced</span>"
        } else {
            ""
        },
        marks
            .map(|m| marks_bar(project, version, m))
            .unwrap_or_default(),
        layout
            .as_ref()
            .map(super::comments::Layout::bar)
            .unwrap_or_default(),
        marks.map(|m| marks_ruler(count, m)).unwrap_or_default(),
    );
    let mut classes = Vec::new();
    for (i, line) in lines.iter().take(count).enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        classes.clear();
        let marked = marks.and_then(|m| m.lines.get(&n).map(|def| (m, *def)));
        // A marked line links to itself as the current position.
        let href = match marked {
            Some((m, def)) => {
                classes.push(if def { "mark-def" } else { "mark-ref" });
                if m.at == Some(n) {
                    classes.push("mark-at");
                }
                escape(&m.href(n))
            }
            None => format!("#L{n}"),
        };
        if let Some(l) = &layout {
            l.row_classes(n, &mut classes);
        }
        let class = if classes.is_empty() {
            String::new()
        } else {
            format!(" class=\"{}\"", classes.join(" "))
        };
        let add = layout.as_ref().map(|l| l.line_link(n)).unwrap_or_default();
        let _ = write!(
            s,
            "<tr id=\"L{n}\"{class}><td class=\"ln\">{add}<a href=\"{href}\">{n}</a></td><td class=\"src\">{line}</td></tr>"
        );
        if let Some(l) = &layout {
            s.push_str(&l.after(n, 2));
        }
    }
    s.push_str("</tbody></table></div>");
    if let Some(l) = &layout {
        s.push_str(&l.outdated());
    }
    s
}

pub(super) async fn ident_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version, name)): Path<(String, String, String)>,
    Query(params): Query<IdentParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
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
    let Some(v) = info.version(&version) else {
        return not_found(
            &state,
            &headers,
            &principal,
            &format!("Project \"{project}\" has no version \"{version}\"."),
        );
    };
    let requested = name.clone();
    // Versions outside the indexed set are indexed on first use.
    let (st, inf, commit) = (state.clone(), Arc::clone(&info), v.commit.clone());
    let indexed = tokio::task::spawn_blocking(move || {
        crate::catalog::index_commit(
            &inf.repo,
            &commit,
            st.store.as_ref(),
            st.frontends.as_slice(),
            &inf.builds,
            &|c| st.catalog.owner_of(c),
        )
        .and_then(|_| {
            st.store
                .identifier(&commit, &name)
                .map_err(|e| e.to_string())
        })
    })
    .await;
    let ident = match indexed {
        Ok(Ok(i)) => i,
        Ok(Err(e)) => {
            tracing::error!(error = %e, "identifier lookup failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
        Err(e) => {
            tracing::error!(error = %e, "identifier task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };
    // The name as written when a declaration has it; otherwise the
    // spelling of the first declaration (lookup ignores case for VHDL).
    let shown = if ident.definitions.iter().any(|d| d.name == requested) {
        requested
    } else {
        ident
            .definitions
            .first()
            .map_or(requested, |d| d.name.clone())
    };
    let compact = params.view.as_deref() == Some("compact");
    render_ident(
        &state, &headers, &principal, &info, &v, &shown, &ident, compact,
    )
}

/// Says so when declarations that differ only in case are listed together:
/// lookup ignores case because VHDL does, Verilog does not.
fn case_note(ident: &lutshark_store::Identifier) -> String {
    let spellings: std::collections::BTreeSet<&str> =
        ident.definitions.iter().map(|d| d.name.as_str()).collect();
    if spellings.len() < 2 {
        return String::new();
    }
    let list: Vec<String> = spellings
        .iter()
        .map(|n| format!("<code>{}</code>", escape(n)))
        .collect();
    format!(
        "<p class=\"subtitle note\">Names are compared without regard to case, because VHDL is \
         case-insensitive: this page lists {}. In Verilog and SystemVerilog these are different names.</p>",
        list.join(", ")
    )
}

/// Query of an identifier page.
#[derive(Debug, Default, Deserialize)]
pub(super) struct IdentParams {
    /// `compact`: one chip per line instead of one row per reference.
    view: Option<String>,
}

#[allow(clippy::too_many_arguments)] // page context plus the result
fn render_ident(
    state: &AppState,
    headers: &HeaderMap,
    principal: &Principal,
    info: &ProjectInfo,
    v: &Version,
    shown: &str,
    ident: &lutshark_store::Identifier,
    compact: bool,
) -> Response {
    let here = ident_url(&info.name, &v.name, shown);
    let mut c = chrome(state, headers, Nav::Projects, &here);
    c.principal = Some(principal);
    let panel = version_panel(info, v, &|ver| ident_url(&info.name, ver, shown));
    let src = |path: &str, line: u32| marked_line_url(&info.name, &v.name, path, shown, line);

    let mut defs = String::new();
    if ident.definitions.is_empty() {
        defs.push_str(&empty_state(icon::SYMBOL, "No declaration found."));
    } else {
        defs.push_str("<ul class=\"card list\">");
        for d in &ident.definitions {
            let kind = enum_name(&d.kind);
            let _ = write!(
                defs,
                "<li><span class=\"tile\">{ico}</span><span><a class=\"name\" href=\"{href}\">{loc}</a></span>\
                 <span class=\"meta\"><span class=\"badge\">{kind}</span><span class=\"badge\">{lang}</span>\
                 <span class=\"badge prov\" title=\"frontend that found this declaration\">{fe} {fv}</span></span></li>",
                ico = svg(super::symbol_icon(&kind)),
                href = escape(&src(d.location.path.as_str(), d.location.start.line())),
                loc = escape(&format!("{}:{}", d.location.path, d.location.start.line())),
                kind = escape(&kind),
                lang = escape(&enum_name(&d.language)),
                fe = escape(&d.provenance.frontend),
                fv = escape(&d.provenance.frontend_version),
            );
        }
        defs.push_str("</ul>");
    }

    let refs = if ident.references.is_empty() {
        empty_state(icon::SEARCH, "Not referenced anywhere.")
    } else {
        super::refs::sections(
            &ident.references,
            &|path| marked_file_url(&info.name, &v.name, path, shown),
            &|path, line| src(path, line),
            compact,
        )
    };
    let body = format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\"><a href=\"{root}\">{proj}</a> <span class=\"sep\">/</span> \
         <span class=\"identname\">{name}</span></h1>{panel}</div>\
         <p class=\"subtitle\">{nd} declaration{pd} &middot; {nr} reference{pr}{totals}</p>{case}{legend}\
         <h2 class=\"section\">Defined in</h2>{defs}\
         <h2 class=\"section\">Referenced in <a class=\"viewswitch\" href=\"{switch}\">{switch_label}</a></h2>{refs}",
        case = case_note(ident),
        totals = if ident.references.is_empty() {
            String::new()
        } else {
            format!(": {}", super::refs::totals(&ident.references))
        },
        legend = super::refs::legend(),
        switch = escape(&if compact {
            here.clone()
        } else {
            format!("{here}?view=compact")
        }),
        switch_label = if compact {
            "one row per reference"
        } else {
            "compact view"
        },
        root = escape(&version_url(&info.name, &v.name)),
        proj = escape(&info.name),
        name = escape(shown),
        nd = ident.definitions.len(),
        pd = if ident.definitions.len() == 1 {
            ""
        } else {
            "s"
        },
        nr = ident.references.len(),
        pr = if ident.references.len() == 1 { "" } else { "s" },
    );
    Html(page(shown, &c, &body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_and_macro_uses_are_links() {
        let src = "`include \"defs.vh\"\n`include \"missing.vh\"\nwire [`CNT_WIDTH-1:0] c;\n`timescale 1ns/1ps\n";
        let lines = code_lines_with(
            Some(Language::Verilog),
            src,
            &|n| format!("/ident/{n}"),
            &|name| (name == "defs.vh").then(|| "/src/defs.vh".to_owned()),
        );
        assert!(
            lines[0].contains("<a class=\"st inc\" href=\"/src/defs.vh\""),
            "{}",
            lines[0]
        );
        assert!(!lines[1].contains("class=\"st inc\""), "{}", lines[1]);
        assert!(
            lines[2].contains("<a class=\"dr\" href=\"/ident/CNT_WIDTH\">`CNT_WIDTH</a>"),
            "{}",
            lines[2]
        );
        assert!(!lines[3].contains("<a class=\"dr\""), "{}", lines[3]);
    }

    #[test]
    fn dates_are_utc_civil_dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_795_193_253), "2026-11-20");
    }

    #[test]
    fn urls_encode_versions_and_path_segments() {
        assert_eq!(
            version_url("demo", "release/1.0"),
            "/p/demo/release%2F1.0/source/"
        );
        assert_eq!(
            path_url("demo", "latest", "a b/c.v"),
            "/p/demo/latest/source/a%20b/c.v"
        );
    }

    fn marks(lines: &[(u32, bool)]) -> Marks {
        Marks {
            name: "led".into(),
            lines: lines.iter().copied().collect(),
            at: None,
        }
    }

    #[test]
    fn marked_lines_get_a_class_a_chip_and_a_ruler_tick() {
        let m = marks(&[(2, true), (4, false)]);
        let html = render_file(
            "p",
            "latest",
            None,
            b"a\nb\nc\nd\n",
            Some(&m),
            None,
            &|_| None,
        );
        assert!(html.contains("<tr id=\"L2\" class=\"mark-def\">"), "{html}");
        assert!(html.contains("<tr id=\"L4\" class=\"mark-ref\">"), "{html}");
        assert!(html.contains("<tr id=\"L1\"><td"), "{html}");
        assert!(
            html.contains("1 declaration \u{b7} 1 reference line"),
            "{html}"
        );
        assert!(html.contains("href=\"/p/p/latest/ident/led\""), "{html}");
        assert!(
            html.contains("<a class=\"ref def\" href=\"?mark=led&amp;at=2#L2\">2</a>"),
            "{html}"
        );
        // Four lines, four buckets: ticks in the second and fourth.
        assert!(
            html.contains(
                "<i></i><a class=\"def\" href=\"?mark=led&amp;at=2#L2\" title=\"line 2\"></a><i></i><a class=\"ref\""
            ),
            "{html}"
        );
        // Marked line numbers set the position; others are plain anchors.
        assert!(
            html.contains("<a href=\"?mark=led&amp;at=4#L4\">4</a>"),
            "{html}"
        );
        assert!(html.contains("<a href=\"#L3\">3</a>"), "{html}");
        // No position yet: "next" goes to the first marked line.
        assert!(html.contains("\u{2013} / 2"), "{html}");
        assert!(
            html.contains("<span class=\"step off\">\u{25c0}</span>"),
            "{html}"
        );
        assert!(html.contains("title=\"next (line 2)\""), "{html}");
    }

    #[test]
    fn the_current_marked_line_is_shown_everywhere() {
        let mut m = marks(&[(2, true), (4, false), (9, false)]);
        m.at = Some(4);
        let html = render_file(
            "p",
            "latest",
            None,
            b"a\nb\nc\nd\ne\nf\ng\nh\ni\n",
            Some(&m),
            None,
            &|_| None,
        );
        assert!(
            html.contains("<tr id=\"L4\" class=\"mark-ref mark-at\">"),
            "{html}"
        );
        assert!(
            html.contains("<a class=\"ref on\" href=\"?mark=led&amp;at=4#L4\">4</a>"),
            "{html}"
        );
        assert!(html.contains("<span class=\"pos\">2 / 3</span>"), "{html}");
        assert!(html.contains("title=\"previous (line 2)\""), "{html}");
        assert!(html.contains("title=\"next (line 9)\""), "{html}");
        assert!(
            html.contains("class=\"ref on\" href=\"?mark=led&amp;at=4#L4\" title"),
            "{html}"
        );
        // At the last line there is no next.
        m.at = Some(9);
        let html = render_file(
            "p",
            "latest",
            None,
            b"a\nb\nc\nd\ne\nf\ng\nh\ni\n",
            Some(&m),
            None,
            &|_| None,
        );
        assert!(
            html.contains("<span class=\"step off\">\u{25b6}</span>"),
            "{html}"
        );
    }

    #[test]
    fn ruler_folds_long_files_into_buckets() {
        let m = marks(&[(1, false), (2, true), (10_000, false)]);
        let r = marks_ruler(10_000, &m);
        assert_eq!(r.matches("<i></i>").count(), RULER_BUCKETS - 2);
        // Lines 1 and 2 share the first bucket; the declaration wins.
        assert!(
            r.starts_with(
                "<nav class=\"ruler\" aria-label=\"Marked lines\"><a class=\"def\" href=\"?mark=led&amp;at=1#L1\""
            ),
            "{r}"
        );
        assert!(r.contains("#L10000"));
        assert_eq!(marks_ruler(0, &m), "");
    }

    #[test]
    fn file_view_escapes_and_numbers_lines() {
        let html = render_file("p", "latest", None, b"<script>\nx\n", None, None, &|_| None);
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("id=\"L2\""));
        assert!(!html.contains("id=\"L3\""));
        assert!(
            render_file("p", "latest", None, b"a\0b", None, None, &|_| None)
                .contains("Binary file")
        );
    }
}
