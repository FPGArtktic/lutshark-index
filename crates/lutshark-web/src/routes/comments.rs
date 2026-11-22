// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Review comments: threads on line ranges of a file, like comments in a
//! word processor.
//!
//! * In the file view, commented lines are highlighted and each thread is
//!   shown below its last line; `+` next to a line number (for users with
//!   [`Permission::Comment`]) opens a new thread there (`?comment=N` or
//!   `?comment=N-M`).
//! * A thread written on another commit is shown on this version only if
//!   its lines are still exactly the same text at the same place;
//!   otherwise it is listed as *outdated* below the file, never moved.
//! * `/p/{project}/comments` lists every thread of a project; the API
//!   `/api/v1/comments` returns them with their complete history.
//!
//! Everything works without JavaScript: forms post, the server redirects
//! back. Requests that change review data must come from this site's own
//! pages ([`same_origin`]), which protects mode `none`, where no session
//! cookie exists.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use lutshark_auth::{Permission, Principal};
use lutshark_git::Version;
use lutshark_model::{CommitId, RepoPath};
use lutshark_store::StoreError;
use lutshark_store::review::{
    self, Action, Anchor, Comment, Event, EventId, Stamp, Thread, ThreadId,
};
use serde::{Deserialize, Serialize};

use super::browse::{date, not_found, path_url};
use super::{api_denied, api_error, chrome, page_denied, url_encode};
use crate::html::{Nav, escape, page};
use crate::{AppState, access};

// ----- helpers -------------------------------------------------------------

/// How an actor is shown.
pub(super) fn who(actor: Option<&str>) -> String {
    actor.map_or_else(|| "anonymous (no login)".to_owned(), str::to_owned)
}

/// `YYYY-MM-DD HH:MM UTC`.
pub(super) fn datetime(secs: i64) -> String {
    let t = secs.rem_euclid(86_400);
    format!("{} {:02}:{:02} UTC", date(secs), t / 3600, t % 3600 / 60)
}

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Lines of a text as anchors count them: split at `\n`, a final newline
/// does not start another line.
pub(super) fn text_lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        v.pop();
    }
    v
}

/// Lines `start..=end` (1-based) joined with `\n`, if they exist.
fn excerpt(lines: &[&str], start: u32, end: u32) -> Option<String> {
    let s = usize::try_from(start).ok()?.checked_sub(1)?;
    let e = usize::try_from(end).ok()?;
    lines.get(s..e).map(|l| l.join("\n"))
}

/// `N` or `N-M` from `?comment=`.
fn parse_range(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a >= 1 && b >= a && b - a < review::MAX_ANCHOR_LINES).then_some((a, b))
}

fn lines_label(a: &Anchor) -> String {
    if a.start == a.end {
        format!("Line {}", a.start)
    } else {
        format!("Lines {}\u{2013}{}", a.start, a.end)
    }
}

/// Whether a request that changes data comes from this site's own pages.
///
/// Browsers say where a request comes from in `Sec-Fetch-Site` (all
/// current ones) or `Origin`; a cross-site form post is refused. A request
/// with neither header does not come from a current browser, so it cannot
/// be a cross-site request forgery and is accepted (the permission check
/// still applies).
pub(super) fn same_origin(headers: &HeaderMap, uri: &Uri) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return matches!(site.to_str(), Ok("same-origin" | "none"));
    }
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| uri.authority().map(axum::http::uri::Authority::as_str));
    match (origin.to_str(), host) {
        (Ok(origin), Some(host)) => origin
            .split_once("://")
            .is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(host)),
        _ => false,
    }
}

/// A local URL to return to, without a fragment; `fallback` if `back` is
/// not a local path.
pub(super) fn back_to(back: &str, fallback: String) -> String {
    let back = back.split('#').next().unwrap_or_default();
    if crate::html::is_local_path(back) {
        back.to_owned()
    } else {
        fallback
    }
}

/// Link to a thread on the commit it was written on.
pub(super) fn thread_url(t: &Thread) -> String {
    let a = &t.anchor;
    format!(
        "{}#T{}",
        path_url(&a.project, a.commit.as_str(), a.path.as_str()),
        t.id
    )
}

/// Link to the project's comment list.
pub(super) fn list_url(project: &str) -> String {
    format!("/p/{}/comments", url_encode(project))
}

/// What review data is worth without login.
pub(super) const NO_LOGIN: &str = "This server runs without login: comments, findings and reports \
    are recorded as \u{201c}anonymous (no login)\u{201d} and cannot be attributed to a person. Do not \
    use them as signed evaluation evidence; for that, run the server with login (auth.mode = \"local\").";

/// A notice on review pages when nobody is logged in (auth mode `none`):
/// requests without a user name only exist in that mode.
pub(super) fn no_login_notice(user: Option<&str>) -> String {
    if user.is_some() {
        return String::new();
    }
    format!(
        "<div class=\"alert note\" role=\"note\">{}</div>",
        escape(NO_LOGIN)
    )
}

// ----- thread cards ----------------------------------------------------------

/// What a card may offer to the reader.
pub(super) struct Ctx<'a> {
    pub(super) user: Option<&'a str>,
    pub(super) can_write: bool,
    /// The page to return to after a form post.
    pub(super) back: &'a str,
    /// Show the commented lines (in lists, away from the code).
    pub(super) excerpt: bool,
}

pub(super) fn hidden_back(ctx: &Ctx<'_>) -> String {
    format!(
        "<input type=\"hidden\" name=\"back\" value=\"{}\">",
        escape(ctx.back)
    )
}

fn revisions(c: &Comment) -> String {
    if !c.edited() && c.deleted.is_none() {
        return String::new();
    }
    let mut s = format!(
        "<details class=\"hist\"><summary>History ({} version{})</summary><ol>",
        c.revisions.len(),
        if c.revisions.len() == 1 { "" } else { "s" }
    );
    for r in &c.revisions {
        let _ = write!(
            s,
            "<li><div class=\"cmeta\"><b>{}</b><span>{}</span></div><div class=\"cbody\">{}</div></li>",
            escape(&who(r.actor.as_deref())),
            datetime(r.at),
            escape(&r.body)
        );
    }
    if let Some(d) = &c.deleted {
        let _ = write!(
            s,
            "<li><div class=\"cmeta\"><b>{}</b><span>{}</span></div><div class=\"cbody gone\">deleted</div></li>",
            escape(&who(d.actor.as_deref())),
            datetime(d.at)
        );
    }
    s.push_str("</ol></details>");
    s
}

fn comment_html(t: &Thread, c: &Comment, ctx: &Ctx<'_>) -> String {
    let mut s = format!(
        "<div class=\"comment{}\" id=\"C{}\"><div class=\"cmeta\"><b>{}</b><span>{}</span>{}</div>",
        if c.deleted.is_some() { " deleted" } else { "" },
        c.id,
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
                "<p class=\"gone\">Comment deleted by {} on {}.</p>",
                escape(&who(d.actor.as_deref())),
                datetime(d.at)
            );
        }
        None => {
            let _ = write!(s, "<div class=\"cbody\">{}</div>", escape(c.body()));
        }
    }
    s.push_str(&revisions(c));
    if ctx.can_write && c.deleted.is_none() && c.author.as_deref() == ctx.user {
        let base = format!("/review/{}/comments/{}", t.id, c.id);
        let _ = write!(
            s,
            "<details class=\"cedit\"><summary>Edit or delete</summary>\
             <form method=\"post\" action=\"{base}/edit\">{back}\
             <textarea name=\"body\" required maxlength=\"{max}\" rows=\"4\">{body}</textarea>\
             <button class=\"btn small\" type=\"submit\">Save</button></form>\
             <form method=\"post\" action=\"{base}/delete\">{back}\
             <button class=\"btn small danger\" type=\"submit\">Delete comment</button>\
             <span class=\"muted\">The text stays in the history.</span></form></details>",
            back = hidden_back(ctx),
            max = review::MAX_BODY_BYTES,
            body = escape(c.body()),
        );
    }
    s.push_str("</div>");
    s
}

/// One thread. `note` is extra header content (where it comes from).
pub(super) fn thread_card(t: &Thread, ctx: &Ctx<'_>, note: &str) -> String {
    let resolved = t.resolution();
    let comments = t.comments();
    let live = comments.iter().filter(|c| c.deleted.is_none()).count();
    let state = match &resolved {
        Some(r) => format!(
            "<span class=\"badge done\">Resolved by {} \u{b7} {}</span>",
            escape(&who(r.actor.as_deref())),
            date(r.at)
        ),
        None => "<span class=\"badge open\">Open</span>".to_owned(),
    };
    let finding = t.finding();
    let badges = finding
        .as_ref()
        .map(super::findings::badges)
        .unwrap_or_default();
    let mut s = format!(
        "<details class=\"thread{}\" id=\"T{}\"{}><summary><span class=\"tl\">{}</span>{state}{badges}{note}\
         <span class=\"tn\">{live} comment{}</span></summary>",
        if resolved.is_some() { " done" } else { "" },
        t.id,
        if resolved.is_some() { "" } else { " open" },
        escape(&lines_label(&t.anchor)),
        if live == 1 { "" } else { "s" },
    );
    if ctx.excerpt {
        let _ = write!(
            s,
            "<pre class=\"excerpt\">{}</pre>",
            escape(&t.anchor.excerpt)
        );
    }
    s.push_str(&super::findings::block(t, finding.as_ref()));
    for c in &comments {
        s.push_str(&comment_html(t, c, ctx));
    }
    if ctx.can_write {
        let (verb, label) = if resolved.is_some() {
            ("reopen", "Reopen")
        } else {
            ("resolve", "Resolve")
        };
        let _ = write!(
            s,
            "<form class=\"reply\" method=\"post\" action=\"/review/{id}/reply\">{back}\
             <details class=\"replybox\"><summary class=\"btn small\">Reply\u{2026}</summary>\
             <textarea name=\"body\" required maxlength=\"{max}\" rows=\"3\" placeholder=\"Reply\u{2026}\"></textarea>\
             <div class=\"actions\"><button class=\"btn small\" type=\"submit\">Send reply</button></div></details>\
             <div class=\"actions\">\
             <button class=\"btn small ghost\" type=\"submit\" formaction=\"/review/{id}/{verb}\" formnovalidate>{label}</button>\
             <a class=\"btn small ghost\" href=\"{finding}\" title=\"Classify this thread as a security \
             evaluation finding: a verdict and the Common Criteria components it is evidence for\">{finding_label}</a></div></form>",
            id = t.id,
            back = hidden_back(ctx),
            max = review::MAX_BODY_BYTES,
            finding = escape(&super::findings::finding_url(t.id, ctx.back)),
            finding_label = if finding.is_some() {
                "Change Common Criteria finding\u{2026}"
            } else {
                "Mark as Common Criteria finding\u{2026}"
            },
        );
    }
    s.push_str("</details>");
    s
}

// ----- the file view ---------------------------------------------------------

/// Review threads of one file, prepared for the file view.
pub(super) struct FileReview {
    project: String,
    commit: CommitId,
    path: RepoPath,
    /// This page, to return to after a form post.
    here: String,
    /// Query prefix that keeps the current view (`view=source&`).
    query: &'static str,
    threads: Vec<Thread>,
    user: Option<String>,
    can_write: bool,
    /// Lines a new thread was asked for.
    draft: Option<(u32, u32)>,
}

/// Loads the threads of `path` for a reader with
/// [`Permission::ViewComments`]. `None` if the reader lacks it or the
/// store fails (logged): the file is still shown.
pub(super) async fn file_review(
    state: &AppState,
    principal: &Principal,
    project: &str,
    v: &Version,
    path: &RepoPath,
    source_view: bool,
    comment: &str,
) -> Option<FileReview> {
    if !principal.can(Permission::ViewComments) {
        return None;
    }
    let (store, name, p) = (state.review.clone(), project.to_owned(), path.clone());
    let threads = match tokio::task::spawn_blocking(move || store.threads(&name, Some(&p))).await {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            tracing::error!(error = %e, "review threads not readable");
            return None;
        }
        Err(e) => {
            tracing::error!(error = %e, "review task failed");
            return None;
        }
    };
    let mut here = path_url(project, &v.name, path.as_str());
    if source_view {
        here.push_str("?view=source");
    }
    Some(FileReview {
        project: project.to_owned(),
        commit: v.commit.clone(),
        path: path.clone(),
        here,
        query: if source_view { "view=source&" } else { "" },
        threads,
        user: principal.user.clone(),
        can_write: principal.can(Permission::Comment),
        draft: parse_range(comment),
    })
}

impl FileReview {
    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            user: self.user.as_deref(),
            can_write: self.can_write,
            back: &self.here,
            excerpt: false,
        }
    }

    /// Where each thread goes in `text`.
    pub(super) fn layout(&self, text: &str) -> Layout<'_> {
        let lines = text_lines(text);
        let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        let mut layout = Layout {
            review: self,
            count,
            ending: BTreeMap::new(),
            covered: BTreeMap::new(),
            outdated: Vec::new(),
            draft: self
                .draft
                .filter(|(_, end)| self.can_write && *end <= count),
        };
        for t in &self.threads {
            let a = &t.anchor;
            let same = a.commit == self.commit;
            let still = excerpt(&lines, a.start, a.end).is_some_and(|e| e == a.excerpt);
            if still {
                let open = t.resolution().is_none();
                for l in a.start..=a.end {
                    *layout.covered.entry(l).or_insert(false) |= open;
                }
                layout.ending.entry(a.end).or_default().push((t, !same));
            } else {
                layout.outdated.push(t);
            }
        }
        layout
    }

    /// A note for views that do not show line numbers (rendered Markdown,
    /// evaluated Tcl, image preview): the comments are in the source view.
    pub(super) fn elsewhere(&self, source_href: &str) -> String {
        if self.threads.is_empty() {
            return String::new();
        }
        let n = self.threads.len();
        format!(
            "<div class=\"reviewbar\"><b>{n}</b> comment thread{} on this file. \
             <a href=\"{}\">Show the source to read them</a>.</div>",
            if n == 1 { "" } else { "s" },
            escape(source_href)
        )
    }
}

/// The threads of a file placed on the lines of one version.
pub(super) struct Layout<'a> {
    review: &'a FileReview,
    count: u32,
    /// Last line -> threads ending there (and whether each was written on
    /// another commit).
    ending: BTreeMap<u32, Vec<(&'a Thread, bool)>>,
    /// Commented line -> whether an open thread covers it.
    covered: BTreeMap<u32, bool>,
    /// Threads whose lines changed.
    outdated: Vec<&'a Thread>,
    draft: Option<(u32, u32)>,
}

impl Layout<'_> {
    /// Classes of the row of line `n`.
    pub(super) fn row_classes(&self, n: u32, out: &mut Vec<&'static str>) {
        match self.covered.get(&n) {
            Some(true) => out.push("cmt"),
            Some(false) => out.push("cmt-done"),
            None => {}
        }
        if self.draft.is_some_and(|(s, e)| (s..=e).contains(&n)) {
            out.push("cmt-new");
        }
    }

    /// Content put before the number of line `n`: the `+` link.
    pub(super) fn line_link(&self, n: u32) -> String {
        if self.review.can_write {
            format!(
                "<a class=\"addc\" href=\"?{}comment={n}#new\" title=\"Comment on line {n}\">+</a>",
                self.review.query
            )
        } else {
            String::new()
        }
    }

    /// Rows after line `n`: its threads and the new-thread form.
    pub(super) fn after(&self, n: u32, columns: usize) -> String {
        let mut s = String::new();
        let ctx = self.review.ctx();
        for (t, carried) in self.ending.get(&n).into_iter().flatten() {
            let note = if *carried {
                format!(
                    "<a class=\"badge carried\" href=\"{}\" title=\"Written on this commit; the lines are unchanged here\">from {}</a>",
                    escape(&thread_url(t)),
                    escape(t.anchor.commit.short())
                )
            } else {
                String::new()
            };
            let _ = write!(
                s,
                "<tr class=\"thread-row\"><td colspan=\"{columns}\">{}</td></tr>",
                thread_card(t, &ctx, &note)
            );
        }
        if let Some((start, end)) = self.draft.filter(|(_, e)| *e == n) {
            let _ = write!(
                s,
                "<tr class=\"thread-row\" id=\"new\"><td colspan=\"{columns}\">{}</td></tr>",
                self.draft_form(start, end)
            );
        }
        s
    }

    fn draft_form(&self, start: u32, end: u32) -> String {
        let r = self.review;
        format!(
            "<form class=\"thread new\" method=\"post\" action=\"/p/{}/comment\">\
             <input type=\"hidden\" name=\"commit\" value=\"{}\">\
             <input type=\"hidden\" name=\"path\" value=\"{}\">{}\
             <div class=\"thead\">New comment on <code>{file}</code> lines \
             <input type=\"number\" name=\"start\" value=\"{start}\" min=\"1\" max=\"{count}\" required> to \
             <input type=\"number\" name=\"end\" value=\"{end}\" min=\"1\" max=\"{count}\" required> \
             at commit <code>{short}</code> <span class=\"muted\">(the comment stays anchored to this commit)</span></div>\
             <textarea name=\"body\" required maxlength=\"{max}\" rows=\"4\" placeholder=\"Comment\u{2026}\" autofocus></textarea>\
             <div class=\"actions\"><button class=\"btn small\" type=\"submit\">Comment</button>\
             <a class=\"btn small ghost\" href=\"{cancel}\">Cancel</a>\
             <span class=\"muted\">Signed as {who}, kept with its history.</span></div></form>",
            escape(&url_encode(&r.project)),
            escape(r.commit.as_str()),
            escape(r.path.as_str()),
            hidden_back(&r.ctx()),
            count = self.count,
            max = review::MAX_BODY_BYTES,
            cancel = escape(&format!("{}#L{start}", r.here)),
            who = escape(&who(r.user.as_deref())),
            file = escape(r.path.as_str()),
            short = escape(r.commit.short()),
        )
    }

    /// The bar above the code: how many threads, links to them.
    pub(super) fn bar(&self) -> String {
        let r = self.review;
        if r.threads.is_empty() && !r.can_write {
            return String::new();
        }
        let mut chips = String::new();
        for (t, _) in self.ending.values().flatten() {
            let _ = write!(
                chips,
                "<a class=\"{}\" href=\"#T{}\">{}</a>",
                if t.resolution().is_some() {
                    "done"
                } else {
                    "open"
                },
                t.id,
                escape(&lines_label(&t.anchor))
            );
        }
        let open = r
            .threads
            .iter()
            .filter(|t| t.resolution().is_none())
            .count();
        let outdated = if self.outdated.is_empty() {
            String::new()
        } else {
            format!(
                " \u{b7} <a href=\"#outdated\">{} outdated</a>",
                self.outdated.len()
            )
        };
        let hint = match (r.can_write, r.user.is_some()) {
            (true, true) => {
                "<span class=\"muted\">Click + next to a line number to comment.</span>"
            }
            (true, false) => {
                "<span class=\"muted\">Click + next to a line number to comment. Without login, \
                 comments are not attributable to a person.</span>"
            }
            _ => "",
        };
        format!(
            "<div class=\"reviewbar\"><span><b>{}</b> comment thread{} \u{b7} {open} open{outdated}</span>\
             <span class=\"chips\">{chips}</span>{hint}<a class=\"all\" href=\"{}\">All security evaluation comments of {}</a></div>",
            r.threads.len(),
            if r.threads.len() == 1 { "" } else { "s" },
            escape(&list_url(&r.project)),
            escape(&r.project)
        )
    }

    /// Threads whose lines changed, below the code.
    pub(super) fn outdated(&self) -> String {
        if self.outdated.is_empty() {
            return String::new();
        }
        let ctx = Ctx {
            excerpt: true,
            ..self.review.ctx()
        };
        let mut s = String::from(
            "<div class=\"card pad outdated\" id=\"outdated\"><h2>Outdated comments</h2>\
             <p class=\"muted\">The lines these comments were written on are different or gone \
             in this version. They are listed here, not moved; open them on their own commit.</p>",
        );
        for t in &self.outdated {
            let note = format!(
                "<a class=\"badge carried\" href=\"{}\">on {}</a>",
                escape(&thread_url(t)),
                escape(t.anchor.commit.short())
            );
            s.push_str(&thread_card(t, &ctx, &note));
        }
        s.push_str("</div>");
        s
    }
}

// ----- the project list ----------------------------------------------------

#[derive(Deserialize, Default)]
pub(super) struct ListParams {
    #[serde(default)]
    state: String,
    /// Only findings tagged with this component id.
    #[serde(default)]
    component: String,
}

/// `GET /p/{project}/comments`: every thread of a project, by file.
pub(super) async fn project_comments(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project): Path<String>,
    Query(q): Query<ListParams>,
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
    let (store, name) = (state.review.clone(), project.clone());
    let threads = match tokio::task::spawn_blocking(move || store.threads(&name, None)).await {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            tracing::error!(error = %e, "review threads not readable");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
        Err(e) => {
            tracing::error!(error = %e, "review task failed");
            return page_denied(&state, &headers, &crate::Denied::Internal);
        }
    };
    let filter = match q.state.as_str() {
        "resolved" | "all" | "findings" => q.state.as_str(),
        _ => "open",
    };
    let component = Some(q.component.as_str()).filter(|c| !c.is_empty() && filter == "findings");
    let open = threads.iter().filter(|t| t.resolution().is_none()).count();
    let findings = threads.iter().filter(|t| t.finding().is_some()).count();
    let counts = [
        ("open", "Open", open),
        ("resolved", "Resolved", threads.len() - open),
        ("findings", "CC findings", findings),
        ("all", "All", threads.len()),
    ];
    let mut tabs = String::from("<div class=\"tabs\">");
    for (key, label, n) in counts {
        let _ = write!(
            tabs,
            "<a{} href=\"?state={key}\">{label} ({n})</a>",
            if key == filter {
                " class=\"active\""
            } else {
                ""
            }
        );
    }
    tabs.push_str("</div>");
    if filter == "findings" {
        tabs.push_str(&super::findings::summary(&threads, component));
    }

    let body = list_body(&info.name, &principal, &threads, filter, component);
    let mut c = chrome(&state, &headers, Nav::Projects, "/projects");
    c.principal = Some(&principal);
    Html(page(
        &format!("Security evaluation comments \u{b7} {project}"),
        &c,
        &format!(
            "<div class=\"toolbar\"><h1 class=\"crumbs\"><a href=\"{}\">{}</a> / security evaluation comments</h1>\
             <a class=\"btn ghost\" href=\"{}\">Report</a></div>{notice}{tabs}<div class=\"comments\">{body}</div>",
            escape(&super::browse::version_url(&info.name, lutshark_git::LATEST)),
            escape(&info.name),
            escape(&format!("/p/{}/report", url_encode(&info.name))),
            notice = no_login_notice(principal.user.as_deref())
        ),
    ))
    .into_response()
}

/// The threads of a project shown by the list page, grouped by file.
fn list_body(
    project: &str,
    principal: &Principal,
    threads: &[Thread],
    filter: &str,
    component: Option<&str>,
) -> String {
    let here = match component {
        Some(c) => format!(
            "{}?state={filter}&component={}",
            list_url(project),
            url_encode(c)
        ),
        None => format!("{}?state={filter}", list_url(project)),
    };
    let ctx = Ctx {
        user: principal.user.as_deref(),
        can_write: principal.can(Permission::Comment),
        back: &here,
        excerpt: true,
    };
    let mut by_file: BTreeMap<&str, Vec<&Thread>> = BTreeMap::new();
    for t in threads.iter().filter(|t| match filter {
        "open" => t.resolution().is_none(),
        "resolved" => t.resolution().is_some(),
        "findings" => t
            .finding()
            .is_some_and(|f| component.is_none_or(|c| f.components.iter().any(|r| r.id == c))),
        _ => true,
    }) {
        by_file.entry(t.anchor.path.as_str()).or_default().push(t);
    }
    let mut body = String::new();
    for (path, list) in &by_file {
        let _ = write!(
            body,
            "<h2 class=\"cfile\"><a href=\"{}\">{}</a></h2>",
            escape(&path_url(project, lutshark_git::LATEST, path)),
            escape(path)
        );
        let mut list = list.clone();
        list.sort_by_key(|t| (t.anchor.start, t.id.0));
        for t in list {
            let note = format!(
                "<a class=\"badge commit\" href=\"{}\" title=\"the commit this thread was written on\">written at {}</a>{}",
                escape(&thread_url(t)),
                escape(t.anchor.commit.short()),
                t.opened().map_or_else(String::new, |o| format!(
                    "<span class=\"muted\">by {} \u{b7} {}</span>",
                    escape(&who(o.actor.as_deref())),
                    date(o.at)
                ))
            );
            body.push_str(&thread_card(t, &ctx, &note));
        }
    }
    if by_file.is_empty() {
        body = super::empty_state(
            crate::html::icon::FILE,
            "No comments here. Open a file and click + next to a line number to comment.",
        );
    }
    body
}

// ----- the API ---------------------------------------------------------------

#[derive(Deserialize)]
pub(super) struct ApiParams {
    project: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Serialize)]
struct ApiThread<'a> {
    id: ThreadId,
    anchor: &'a Anchor,
    resolved: Option<Stamp>,
    finding: Option<review::Finding>,
    comments: Vec<Comment>,
    events: &'a [Event],
}

/// `GET /api/v1/comments?project=&path=`: threads with current state and
/// complete history.
pub(super) async fn api_comments(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ApiParams>,
) -> Response {
    if let Err(d) = access(&state, &headers, Some(Permission::ViewComments)) {
        return api_denied(&d);
    }
    let path = match q.path.as_deref().map(RepoPath::new).transpose() {
        Ok(p) => p,
        Err(e) => return api_error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let (store, name) = (state.review.clone(), q.project.clone());
    let threads =
        match tokio::task::spawn_blocking(move || store.threads(&name, path.as_ref())).await {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                tracing::error!(error = %e, "review threads not readable");
                return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
            }
            Err(_) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"),
        };
    let list: Vec<ApiThread<'_>> = threads
        .iter()
        .map(|t| ApiThread {
            id: t.id,
            anchor: &t.anchor,
            resolved: t.resolution(),
            finding: t.finding(),
            comments: t.comments(),
            events: &t.events,
        })
        .collect();
    Json(serde_json::json!({ "project": q.project, "threads": list })).into_response()
}

// ----- changes -----------------------------------------------------------------

/// Why a change was not made.
pub(super) enum Refused {
    Denied(crate::Denied),
    CrossSite,
    NotFound(String),
    Invalid(String),
    NotAuthor,
    Internal,
}

impl From<StoreError> for Refused {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Rejected(m) => Self::Invalid(m),
            StoreError::NoSuchThread(t) => Self::NotFound(format!("There is no thread {t}.")),
            other => {
                tracing::error!(error = %other, "review change failed");
                Self::Internal
            }
        }
    }
}

pub(super) fn refused(state: &AppState, headers: &HeaderMap, r: Refused) -> Response {
    let (status, text) = match r {
        Refused::Denied(d) => return page_denied(state, headers, &d),
        Refused::CrossSite => (
            StatusCode::FORBIDDEN,
            "The request did not come from a page of this server and was refused.".to_owned(),
        ),
        Refused::NotFound(m) => (StatusCode::NOT_FOUND, m),
        Refused::Invalid(m) => (StatusCode::BAD_REQUEST, format!("Not saved: {m}.")),
        Refused::NotAuthor => (
            StatusCode::FORBIDDEN,
            "Only the author of a comment can edit or delete it.".to_owned(),
        ),
        Refused::Internal => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal error.".to_owned(),
        ),
    };
    let c = chrome(state, headers, Nav::None, "/");
    (
        status,
        Html(page(
            "Comment not saved",
            &c,
            &super::message("Comment not saved", &text),
        )),
    )
        .into_response()
}

pub(super) fn writer(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<Principal, Refused> {
    if !same_origin(headers, uri) {
        tracing::warn!("cross-site review change refused");
        return Err(Refused::CrossSite);
    }
    access(state, headers, Some(Permission::Comment)).map_err(Refused::Denied)
}

#[derive(Deserialize)]
pub(super) struct NewThreadForm {
    commit: String,
    path: String,
    start: String,
    end: String,
    body: String,
    #[serde(default)]
    back: String,
}

/// `POST /p/{project}/comment`: opens a thread.
pub(super) async fn open_thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(project): Path<String>,
    Form(f): Form<NewThreadForm>,
) -> Response {
    match open_thread_inner(&state, &headers, &uri, project, f).await {
        Ok(to) => Redirect::to(&to).into_response(),
        Err(r) => refused(&state, &headers, r),
    }
}

async fn open_thread_inner(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    project: String,
    f: NewThreadForm,
) -> Result<String, Refused> {
    let principal = writer(state, headers, uri)?;
    let info = state
        .catalog
        .project(&project)
        .ok_or_else(|| Refused::NotFound(format!("No project \"{project}\".")))?;
    let commit = CommitId::new(f.commit.trim()).map_err(|e| Refused::Invalid(e.to_string()))?;
    let path = RepoPath::new(f.path.as_str()).map_err(|e| Refused::Invalid(e.to_string()))?;
    let (start, end) = parse_range(&format!("{}-{}", f.start, f.end))
        .ok_or_else(|| Refused::Invalid(format!("invalid line range {}-{}", f.start, f.end)))?;
    let v = info
        .version(commit.as_str())
        .ok_or_else(|| Refused::NotFound(format!("No commit {commit} in {project}.")))?;
    let (repo_info, at, p) = (info.clone(), v.commit.clone(), path.clone());
    let catalog = std::sync::Arc::clone(&state.catalog);
    let bytes = tokio::task::spawn_blocking(move || {
        crate::submodules::read_file(&catalog, &repo_info, &at, &p)
    })
    .await
    .map_err(|_| Refused::Internal)?
    .map_err(|e| Refused::NotFound(e.to_string()))?;
    if bytes.contains(&0) {
        return Err(Refused::Invalid("binary files cannot be commented".into()));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines = text_lines(&text);
    let excerpt = excerpt(&lines, start, end).ok_or_else(|| {
        Refused::Invalid(format!(
            "lines {start}-{end} do not exist (the file has {} lines)",
            lines.len()
        ))
    })?;
    let anchor = Anchor {
        project: info.name.clone(),
        commit: v.commit.clone(),
        path: path.clone(),
        start,
        end,
        excerpt,
    };
    let (store, user, body) = (state.review.clone(), principal.user.clone(), f.body);
    let id = tokio::task::spawn_blocking(move || {
        store.open_thread(&anchor, &body, user.as_deref(), now())
    })
    .await
    .map_err(|_| Refused::Internal)??;
    tracing::info!(project = %info.name, thread = %id, "review thread opened");
    let back = back_to(
        &f.back,
        path_url(&info.name, v.commit.as_str(), path.as_str()),
    );
    Ok(format!("{back}#T{id}"))
}

#[derive(Deserialize)]
pub(super) struct BodyForm {
    body: String,
    #[serde(default)]
    back: String,
}

#[derive(Deserialize)]
pub(super) struct BackForm {
    #[serde(default)]
    back: String,
}

/// Appends `action` to `thread`; `own` names a comment the principal
/// must have written.
pub(super) async fn act(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    thread: ThreadId,
    own: Option<EventId>,
    action: Action,
    back: &str,
) -> Response {
    let principal = match writer(state, headers, uri) {
        Ok(p) => p,
        Err(r) => return refused(state, headers, r),
    };
    let (store, user) = (state.review.clone(), principal.user.clone());
    let done = tokio::task::spawn_blocking(move || -> Result<Thread, Refused> {
        let t = store
            .thread(thread)?
            .ok_or(StoreError::NoSuchThread(thread))?;
        if let Some(c) = own {
            let comment = t
                .comments()
                .into_iter()
                .find(|x| x.id == c)
                .ok_or_else(|| Refused::NotFound(format!("Thread {thread} has no comment {c}.")))?;
            if comment.author != user {
                return Err(Refused::NotAuthor);
            }
        }
        store.append(thread, &action, user.as_deref(), now())?;
        tracing::info!(thread = %thread, action = action.name(), "review thread changed");
        Ok(t)
    })
    .await;
    match done {
        Ok(Ok(t)) => {
            let fallback = path_url(
                &t.anchor.project,
                t.anchor.commit.as_str(),
                t.anchor.path.as_str(),
            );
            Redirect::to(&format!("{}#T{}", back_to(back, fallback), t.id)).into_response()
        }
        Ok(Err(r)) => refused(state, headers, r),
        Err(_) => refused(state, headers, Refused::Internal),
    }
}

/// `POST /review/{thread}/reply`.
pub(super) async fn reply(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(thread): Path<i64>,
    Form(f): Form<BodyForm>,
) -> Response {
    let action = Action::Comment { body: f.body };
    act(
        &state,
        &headers,
        &uri,
        ThreadId(thread),
        None,
        action,
        &f.back,
    )
    .await
}

/// `POST /review/{thread}/resolve`.
pub(super) async fn resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(thread): Path<i64>,
    Form(f): Form<BackForm>,
) -> Response {
    act(
        &state,
        &headers,
        &uri,
        ThreadId(thread),
        None,
        Action::Resolve,
        &f.back,
    )
    .await
}

/// `POST /review/{thread}/reopen`.
pub(super) async fn reopen(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path(thread): Path<i64>,
    Form(f): Form<BackForm>,
) -> Response {
    act(
        &state,
        &headers,
        &uri,
        ThreadId(thread),
        None,
        Action::Reopen,
        &f.back,
    )
    .await
}

/// `POST /review/{thread}/comments/{comment}/edit` (author only).
pub(super) async fn edit(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path((thread, comment)): Path<(i64, i64)>,
    Form(f): Form<BodyForm>,
) -> Response {
    let action = Action::Edit {
        comment: EventId(comment),
        body: f.body,
    };
    let own = Some(EventId(comment));
    act(
        &state,
        &headers,
        &uri,
        ThreadId(thread),
        own,
        action,
        &f.back,
    )
    .await
}

/// `POST /review/{thread}/comments/{comment}/delete` (author only).
pub(super) async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Path((thread, comment)): Path<(i64, i64)>,
    Form(f): Form<BackForm>,
) -> Response {
    let action = Action::Delete {
        comment: EventId(comment),
    };
    let own = Some(EventId(comment));
    act(
        &state,
        &headers,
        &uri,
        ThreadId(thread),
        own,
        action,
        &f.back,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_parsed_and_bounded() {
        assert_eq!(parse_range("7"), Some((7, 7)));
        assert_eq!(parse_range("3-9"), Some((3, 9)));
        assert_eq!(parse_range("9-3"), None);
        assert_eq!(parse_range("0"), None);
        assert_eq!(parse_range("x"), None);
        assert_eq!(parse_range("1-5000"), None);
    }

    #[test]
    fn excerpts_follow_the_line_count_of_the_file_view() {
        let lines = text_lines("a\nb\nc\n");
        assert_eq!(lines, ["a", "b", "c"]);
        assert_eq!(excerpt(&lines, 2, 3).as_deref(), Some("b\nc"));
        assert_eq!(excerpt(&lines, 3, 4), None);
        assert_eq!(excerpt(&lines, 0, 1), None);
    }

    #[test]
    fn cross_site_posts_are_refused() {
        let uri: Uri = "/review/1/reply".parse().unwrap();
        let h = |pairs: &[(&'static str, &'static str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.insert(*k, v.parse().unwrap());
            }
            m
        };
        assert!(same_origin(&h(&[("sec-fetch-site", "same-origin")]), &uri));
        assert!(!same_origin(&h(&[("sec-fetch-site", "cross-site")]), &uri));
        assert!(!same_origin(&h(&[("sec-fetch-site", "same-site")]), &uri));
        assert!(same_origin(
            &h(&[
                ("origin", "https://lut.example:8443"),
                ("host", "lut.example:8443")
            ]),
            &uri
        ));
        assert!(!same_origin(
            &h(&[("origin", "https://evil.example"), ("host", "lut.example")]),
            &uri
        ));
        assert!(!same_origin(
            &h(&[("origin", "null"), ("host", "lut.example")]),
            &uri
        ));
        // Not a browser: no forgery possible, the permission check decides.
        assert!(same_origin(&h(&[]), &uri));
    }

    #[test]
    fn back_links_stay_local_and_lose_their_fragment() {
        assert_eq!(
            back_to("/p/x/latest/source/a.v#L3", "/f".into()),
            "/p/x/latest/source/a.v"
        );
        assert_eq!(back_to("https://evil.example/", "/f".into()), "/f");
        assert_eq!(back_to("//evil.example/", "/f".into()), "/f");
    }

    #[test]
    fn times_are_shown_in_utc() {
        assert_eq!(datetime(0), "1970-01-01 00:00 UTC");
        assert_eq!(datetime(1_795_275_499), "2026-11-21 15:38 UTC");
    }
}
