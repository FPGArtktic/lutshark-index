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
use lutshark_model::{Language, RepoPath};
use serde::Deserialize;

use super::{chrome, empty_state, page_denied, url_encode};
use crate::catalog::{ProjectInfo, language_name};
use crate::html::{Nav, escape, icon, page, svg};
use crate::{AppState, access};

/// Bytes inspected to decide whether a file is binary.
const BINARY_SNIFF: usize = 8000;

fn version_url(project: &str, version: &str) -> String {
    format!("/p/{}/{}/source/", url_encode(project), url_encode(version))
}

fn path_url(project: &str, version: &str, path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(url_encode).collect();
    format!("{}{}", version_url(project, version), encoded.join("/"))
}

/// Civil date (UTC) of a Unix timestamp, `YYYY-MM-DD`.
fn date(secs: i64) -> String {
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

fn version_label(v: &Version) -> String {
    match &v.kind {
        VersionKind::Latest { branch: Some(b) } => {
            format!("latest ({b} @ {})", v.commit.short())
        }
        VersionKind::Latest { branch: None } => format!("latest (@ {})", v.commit.short()),
        VersionKind::Tag => format!("{} @ {}", v.name, v.commit.short()),
    }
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
            let _ = write!(
                s,
                "<li><span class=\"tile\">{ico}</span><span><a class=\"name\" href=\"{href}\">{name}</a><br>\
                 <span class=\"loc\">{latest}</span></span><span class=\"meta\">\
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
        "<h1>Projects</h1><p class=\"subtitle\">Browse every project by tag or latest commit.</p>{}",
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

pub(super) async fn source_root(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version)): Path<(String, String)>,
) -> Response {
    source(state, headers, project, version, String::new()).await
}

pub(super) async fn source_path(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, version, path)): Path<(String, String, String)>,
) -> Response {
    source(state, headers, project, version, path).await
}

enum View {
    Dir(Vec<lutshark_git::DirEntry>),
    File(Vec<u8>),
}

fn not_found(state: &AppState, headers: &HeaderMap, principal: &Principal, text: &str) -> Response {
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

async fn source(
    state: AppState,
    headers: HeaderMap,
    project: String,
    version: String,
    raw_path: String,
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
    let Some(v) = info.version(&version).cloned() else {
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
    let loaded = tokio::task::spawn_blocking(move || -> Result<View, GitError> {
        let repo = &repo_info.repo;
        match &p2 {
            None => repo.list_dir(&commit, None).map(View::Dir),
            Some(p) if repo.is_dir(&commit, p)? => repo.list_dir(&commit, Some(p)).map(View::Dir),
            Some(p) => repo.read_file(&commit, p).map(View::File),
        }
    })
    .await;
    let view = match loaded {
        Ok(Ok(view)) => view,
        Ok(Err(GitError::NotFound(_))) => {
            return not_found(
                &state,
                &headers,
                &principal,
                &format!("\"{trimmed}\" does not exist in {version}."),
            );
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
            );
        }
        Err(e) => {
            tracing::error!(error = %e, "source view task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };
    let content = match view {
        View::Dir(entries) => render_dir(&info.name, &v.name, path.as_ref(), &entries),
        View::File(bytes) => render_file(path.as_ref(), &bytes),
    };
    render(
        &state,
        &headers,
        &principal,
        &info,
        &v,
        path.as_ref(),
        &content,
    )
}

fn render(
    state: &AppState,
    headers: &HeaderMap,
    principal: &Principal,
    info: &ProjectInfo,
    v: &Version,
    path: Option<&RepoPath>,
    content: &str,
) -> Response {
    let here = path.map_or_else(
        || version_url(&info.name, &v.name),
        |p| path_url(&info.name, &v.name, p.as_str()),
    );
    let mut c = chrome(state, headers, Nav::Projects, &here);
    c.principal = Some(principal);

    let mut options = String::new();
    for ver in &info.versions {
        let _ = write!(
            options,
            "<option value=\"{val}\"{sel}>{label}</option>",
            val = escape(&ver.name),
            sel = if ver.name == v.name { " selected" } else { "" },
            label = escape(&version_label(ver)),
        );
    }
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
    let coverage = if principal.can(Permission::ViewCoverage) {
        format!(
            "<a class=\"btn ghost\" href=\"/coverage?commit={}\">Coverage of this version</a>",
            escape(v.commit.as_str())
        )
    } else {
        String::new()
    };
    let body = format!(
        "<div class=\"toolbar\"><h1 class=\"crumbs\">{crumbs}</h1>\
         <form class=\"version\" method=\"get\" action=\"/p/{proj}/switch\">{tag}\
         <select name=\"v\" aria-label=\"Version\">{options}</select>\
         <input type=\"hidden\" name=\"path\" value=\"{path}\">\
         <button class=\"btn\" type=\"submit\">Go</button></form>{coverage}</div>\
         <p class=\"subtitle\">Commit <code>{commit}</code> &middot; {date}</p>{content}",
        proj = escape(&url_encode(&info.name)),
        tag = svg(icon::TAG),
        path = escape(path.map_or("", RepoPath::as_str)),
        commit = escape(v.commit.as_str()),
        date = date(v.time),
    );
    let title = format!("{} {}", info.name, path.map_or("", RepoPath::as_str));
    Html(page(&title, &c, &body)).into_response()
}

fn human_size(n: u64) -> String {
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
        let name = if matches!(e.kind, EntryKind::Dir | EntryKind::File) {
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

fn render_file(path: Option<&RepoPath>, bytes: &[u8]) -> String {
    let lang = path
        .and_then(Language::from_path)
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
    let lines: Vec<&str> = text.split('\n').collect();
    let count = if text.ends_with('\n') {
        lines.len() - 1
    } else {
        lines.len()
    };
    let mut s = format!(
        "<div class=\"filebar\">{lang}{size}<span class=\"badge\">{count} line{}</span>{}</div>\
         <div class=\"card code\"><table><tbody>",
        if count == 1 { "" } else { "s" },
        if lossy {
            "<span class=\"badge partial\">invalid UTF-8 replaced</span>"
        } else {
            ""
        }
    );
    for (i, line) in lines.iter().take(count).enumerate() {
        let n = i + 1;
        let _ = write!(
            s,
            "<tr id=\"L{n}\"><td class=\"ln\"><a href=\"#L{n}\">{n}</a></td><td class=\"src\">{}</td></tr>",
            escape(line.trim_end_matches('\r'))
        );
    }
    s.push_str("</tbody></table></div>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn file_view_escapes_and_numbers_lines() {
        let html = render_file(None, b"<script>\nx\n");
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("id=\"L2\""));
        assert!(!html.contains("id=\"L3\""));
        assert!(render_file(None, b"a\0b").contains("Binary file"));
    }
}
