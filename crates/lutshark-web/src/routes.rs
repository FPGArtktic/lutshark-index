// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Route handlers.

use std::fmt::Write as _;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use lutshark_auth::{AuthError, AuthMode, Permission};
use lutshark_model::{CommitId, CoverageReport, Symbol};
use lutshark_store::StoreError;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::html::{self, Chrome, Nav, THEME_COOKIE, Theme, escape, icon, page, svg};
use crate::{AppState, Denied, SESSION_COOKIE, access, session_token};

/// Maximum number of search results per request.
const MAX_LIMIT: usize = 500;
const DEFAULT_LIMIT: usize = 50;

mod browse;
mod cdiff;
mod comments;
mod coverage;
mod diff;
mod evaluated;
mod findings;
mod raw;
mod refs;
mod report;
mod system;

pub(crate) use raw::has_image_extension;

pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/", get(index_page))
        .route("/coverage", get(coverage_page))
        .route("/projects", get(browse::projects_page))
        .route("/p/{project}", get(browse::project_root))
        .route("/p/{project}/switch", get(browse::switch_version))
        .route("/p/{project}/{version}", get(browse::version_root))
        .route("/p/{project}/{version}/source", get(browse::version_root))
        .route("/p/{project}/{version}/source/", get(browse::source_root))
        .route(
            "/p/{project}/{version}/source/{*path}",
            get(browse::source_path),
        )
        .route("/p/{project}/{version}/raw/{*path}", get(raw::raw_file))
        .route(
            "/p/{project}/{version}/ident/{name}",
            get(browse::ident_page),
        )
        .route("/p/{project}/comments", get(comments::project_comments))
        .route("/p/{project}/comment", post(comments::open_thread))
        .route("/p/{project}/report", get(report::report))
        .route("/review/{thread}/reply", post(comments::reply))
        .route("/review/{thread}/resolve", post(comments::resolve))
        .route("/review/{thread}/reopen", post(comments::reopen))
        .route(
            "/review/{thread}/finding",
            get(findings::finding_page).post(findings::save_finding),
        )
        .route("/criteria", get(findings::criteria_page))
        .route(
            "/review/{thread}/comments/{comment}/edit",
            post(comments::edit),
        )
        .route(
            "/review/{thread}/comments/{comment}/delete",
            post(comments::delete),
        )
        .route("/p/{project}/compare", get(diff::compare_page))
        .route("/p/{project}/compare/file", get(diff::file_diff_page))
        .route("/about", get(about_page))
        .route("/login", get(login_page).post(login_submit))
        .route("/logout", post(logout))
        .route("/theme", post(set_theme))
        .route("/static/style.css", get(stylesheet))
        .route("/api/v1/about", get(about))
        .route("/api/v1/whoami", get(whoami))
        .route("/api/v1/symbols", get(symbols))
        .route("/api/v1/coverage", get(coverage))
        .route("/api/v1/comments", get(comments::api_comments))
        .route("/api/v1/criteria", get(findings::api_criteria))
        .layer(middleware::map_response(security_headers))
        .with_state(state)
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    // Images only from this server (the raw route, which serves nothing but
    // images); never scripts. A handler may set a stricter policy (the raw
    // route does), which is kept.
    h.entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(
            "default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; \
             frame-ancestors 'none'; base-uri 'none'",
        ));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Nothing to other sites, but this server sees where a request comes
    // from. With "no-referrer" browsers send `Origin: null` on every form
    // POST, and over plain HTTP to a non-local address they send no
    // Sec-Fetch-Site either, so the same-origin check (comments) refused
    // every form.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    res
}

// ----- error mapping -------------------------------------------------------

fn api_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

fn api_denied(d: &Denied) -> Response {
    match d {
        Denied::Unauthenticated => api_error(StatusCode::UNAUTHORIZED, "authentication required"),
        Denied::Forbidden(p) => api_error(
            StatusCode::FORBIDDEN,
            &format!("missing permission {}", permission_name(*p)),
        ),
        Denied::Internal => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"),
    }
}

fn chrome<'a>(state: &'a AppState, headers: &HeaderMap, nav: Nav, path: &'a str) -> Chrome<'a> {
    Chrome {
        principal: None,
        theme: Theme::from_headers(headers),
        about: &state.about,
        nav,
        path,
        query: "",
        scope: None,
    }
}

fn message(title: &str, text: &str) -> String {
    format!(
        "<h1>{}</h1><div class=\"card pad\"><p>{}</p></div>",
        escape(title),
        escape(text)
    )
}

fn page_denied(state: &AppState, headers: &HeaderMap, d: &Denied) -> Response {
    let c = chrome(state, headers, Nav::None, "/");
    match d {
        Denied::Unauthenticated => Redirect::to("/login").into_response(),
        Denied::Forbidden(p) => (
            StatusCode::FORBIDDEN,
            Html(page(
                "Forbidden",
                &c,
                &message(
                    "Forbidden",
                    &format!(
                        "Your role lacks the permission \"{}\".",
                        permission_name(*p)
                    ),
                ),
            )),
        )
            .into_response(),
        Denied::Internal => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(page("Error", &c, &message("Error", "Internal error."))),
        )
            .into_response(),
    }
}

fn permission_name(p: Permission) -> &'static str {
    match p {
        Permission::Browse => "browse",
        Permission::Search => "search",
        Permission::ViewCoverage => "view_coverage",
        Permission::ViewUnresolved => "view_unresolved",
        Permission::ManageIndex => "manage_index",
        Permission::ViewComments => "view_comments",
        Permission::Comment => "comment",
    }
}

/// A failed API lookup. Kept small; turned into a response at the edge.
enum Fail {
    BadRequest(String),
    NotFound(String),
    Internal,
}

impl Fail {
    fn response(self) -> Response {
        match self {
            Self::BadRequest(m) => api_error(StatusCode::BAD_REQUEST, &m),
            Self::NotFound(m) => api_error(StatusCode::NOT_FOUND, &m),
            Self::Internal => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"),
        }
    }
}

fn store_error(e: &StoreError) -> Fail {
    match e {
        StoreError::UnknownCommit(c) => Fail::NotFound(format!("commit {c} is not indexed")),
        other => {
            tracing::error!(error = %other, "store failure");
            Fail::Internal
        }
    }
}

/// One commit a search or coverage request applies to.
struct Target {
    /// The project, unless the request named only a commit.
    project: Option<String>,
    /// Label of the version (`latest (main @ abc)`), if a project version.
    version: Option<String>,
    commit: CommitId,
}

/// The commits a request applies to: an explicit `commit`; else the
/// `latest` version of `project`; else the `latest` version of every
/// project. A server without projects (a store filled by other means)
/// falls back to the most recently indexed commit.
fn targets(
    state: &AppState,
    project: Option<&str>,
    commit: Option<&str>,
) -> Result<Vec<Target>, Fail> {
    if let Some(c) = commit {
        let commit = CommitId::new(c).map_err(|e| Fail::BadRequest(e.to_string()))?;
        return Ok(vec![Target {
            project: project.map(str::to_owned),
            version: None,
            commit,
        }]);
    }
    let latest = |info: &crate::catalog::ProjectInfo| {
        info.version(lutshark_git::LATEST).map(|v| Target {
            project: Some(info.name.clone()),
            version: Some(browse::version_label(&v)),
            commit: v.commit,
        })
    };
    if let Some(name) = project {
        let info = state
            .catalog
            .project(name)
            .ok_or_else(|| Fail::NotFound(format!("no project {name}")))?;
        return latest(&info)
            .map(|t| vec![t])
            .ok_or_else(|| Fail::NotFound(format!("project {name} has no latest version")));
    }
    let projects = state.catalog.projects();
    if projects.is_empty() {
        return Ok(state
            .store
            .latest_commit()
            .map_err(|e| store_error(&e))?
            .into_iter()
            .map(|commit| Target {
                project: None,
                version: None,
                commit,
            })
            .collect());
    }
    Ok(projects.iter().filter_map(|p| latest(p)).collect())
}

// ----- plain routes -------------------------------------------------------

async fn healthz() -> &'static str {
    "ok"
}

async fn about(State(state): State<AppState>) -> Json<crate::About> {
    Json((*state.about).clone())
}

#[derive(Serialize)]
struct WhoAmI {
    user: Option<String>,
    role: String,
    permissions: Vec<&'static str>,
    auth_mode: &'static str,
}

async fn whoami(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match access(&state, &headers, None) {
        Ok(p) => Json(WhoAmI {
            user: p.user.clone(),
            role: p.role.as_str().to_owned(),
            permissions: p
                .role
                .permissions()
                .iter()
                .map(|p| permission_name(*p))
                .collect(),
            auth_mode: match state.auth.mode() {
                AuthMode::None => "none",
                AuthMode::Local => "local",
            },
        })
        .into_response(),
        Err(d) => api_denied(&d),
    }
}

// ----- search -------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct SearchParams {
    #[serde(default)]
    q: String,
    commit: Option<String>,
    project: Option<String>,
    /// With `project`: search that version (branch, tag, `latest`, commit)
    /// instead of `latest`.
    version: Option<String>,
    limit: Option<usize>,
}

/// Matches in one commit.
#[derive(Serialize)]
struct SearchHits {
    project: Option<String>,
    version: Option<String>,
    commit: CommitId,
    /// `false` while the commit waits for the indexer; `symbols` is empty.
    indexed: bool,
    symbols: Vec<Symbol>,
    /// Indexed files whose path contains the query (case-insensitive).
    files: Vec<String>,
}

#[derive(Serialize)]
struct SearchResult {
    /// The commit and its matches when exactly one commit was searched;
    /// `null` and empty otherwise (see `results`).
    commit: Option<CommitId>,
    symbols: Vec<Symbol>,
    /// Matches per searched commit (one per project by default).
    results: Vec<SearchHits>,
}

/// The commits a search covers: one version of one project when both are
/// given, else as [`targets`].
fn search_targets(state: &AppState, params: &SearchParams) -> Result<Vec<Target>, Fail> {
    match (params.project.as_deref(), params.version.as_deref()) {
        (Some(p), Some(v)) if params.commit.is_none() => {
            let info = state
                .catalog
                .project(p)
                .ok_or_else(|| Fail::NotFound(format!("no project {p}")))?;
            let ver = info
                .version(v)
                .ok_or_else(|| Fail::NotFound(format!("project {p} has no version {v}")))?;
            Ok(vec![Target {
                project: Some(info.name.clone()),
                version: Some(browse::version_label(&ver)),
                commit: ver.commit,
            }])
        }
        _ => targets(state, params.project.as_deref(), params.commit.as_deref()),
    }
}

fn search(state: &AppState, params: &SearchParams) -> Result<SearchResult, Fail> {
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let mut results = Vec::new();
    let needle = params.q.to_lowercase();
    for t in search_targets(state, params)? {
        let files: Vec<String> = if needle.is_empty() {
            Vec::new()
        } else {
            state
                .store
                .coverage(&t.commit)
                .map(|r| {
                    r.entries
                        .iter()
                        .map(|e| e.path.as_str())
                        .filter(|p| p.to_lowercase().contains(&needle))
                        .take(limit)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        let (indexed, symbols) = match state.store.search_symbols(&t.commit, &params.q, limit) {
            Ok(symbols) => (true, symbols),
            // A project's latest commit may still wait for the scan; an
            // explicitly requested commit must exist.
            Err(StoreError::UnknownCommit(_)) if params.commit.is_none() => (false, Vec::new()),
            Err(e) => return Err(store_error(&e)),
        };
        results.push(SearchHits {
            project: t.project,
            version: t.version,
            commit: t.commit,
            indexed,
            symbols,
            files,
        });
    }
    let (commit, symbols) = match results.as_slice() {
        [one] => (Some(one.commit.clone()), one.symbols.clone()),
        _ => (None, Vec::new()),
    };
    Ok(SearchResult {
        commit,
        symbols,
        results,
    })
}

async fn symbols(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Response {
    if let Err(d) = access(&state, &headers, Some(Permission::Search)) {
        return api_denied(&d);
    }
    match search(&state, &params) {
        Ok(r) => Json(r).into_response(),
        Err(f) => f.response(),
    }
}

#[derive(Debug, Deserialize)]
struct CoverageParams {
    commit: Option<String>,
    project: Option<String>,
    /// Only the files of one group of the coverage page (HTML only).
    show: Option<String>,
}

/// Coverage summary of one project's `latest` version.
#[derive(Serialize)]
struct ProjectCoverage {
    project: String,
    version: Option<String>,
    commit: CommitId,
    /// `null` while the commit waits for the indexer.
    summary: Option<lutshark_model::CoverageSummary>,
}

/// One row per project, for requests that name neither a commit nor a
/// project on a server with projects.
fn coverage_overview(state: &AppState) -> Option<Vec<ProjectCoverage>> {
    if state.catalog.projects().is_empty() {
        return None;
    }
    let rows = targets(state, None, None).ok()?;
    Some(
        rows.into_iter()
            .map(|t| ProjectCoverage {
                summary: state.store.coverage(&t.commit).ok().map(|r| r.summary()),
                project: t.project.unwrap_or_default(),
                version: t.version,
                commit: t.commit,
            })
            .collect(),
    )
}

#[derive(Serialize)]
struct CoverageOverview {
    projects: Vec<ProjectCoverage>,
}

#[derive(Serialize)]
struct CoverageResult {
    commit: Option<CommitId>,
    summary: lutshark_model::CoverageSummary,
    report: CoverageReport,
}

async fn coverage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<CoverageParams>,
) -> Response {
    if let Err(d) = access(&state, &headers, Some(Permission::ViewCoverage)) {
        return api_denied(&d);
    }
    if params.commit.is_none()
        && params.project.is_none()
        && let Some(projects) = coverage_overview(&state)
    {
        return Json(CoverageOverview { projects }).into_response();
    }
    let commit = match targets(&state, params.project.as_deref(), params.commit.as_deref()) {
        Ok(t) => t.into_iter().next().map(|t| t.commit),
        Err(f) => return f.response(),
    };
    let report = match &commit {
        Some(c) => match state.store.coverage(c) {
            Ok(r) => r,
            Err(e) => return store_error(&e).response(),
        },
        None => CoverageReport::new(),
    };
    Json(CoverageResult {
        commit,
        summary: report.summary(),
        report,
    })
    .into_response()
}

// ----- HTML pages ---------------------------------------------------------

fn enum_name<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

async fn stylesheet() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        html::STYLESHEET,
    )
        .into_response()
}

#[derive(Deserialize)]
struct ThemeForm {
    theme: String,
    #[serde(default)]
    back: String,
}

async fn set_theme(Form(form): Form<ThemeForm>) -> Response {
    let theme = Theme::parse(&form.theme);
    let back = if html::is_local_path(&form.back) {
        form.back.as_str()
    } else {
        "/"
    };
    let mut res = Redirect::to(back).into_response();
    let cookie = format!(
        "{THEME_COOKIE}={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax",
        theme.as_str()
    );
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

fn symbol_icon(kind: &str) -> &'static str {
    match kind {
        "port" => icon::PORT,
        "module" | "entity" | "architecture" | "package" | "interface" | "instance" => icon::MODULE,
        "net" | "variable" => icon::NET,
        _ => icon::SYMBOL,
    }
}

async fn index_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let path = if params.q.is_empty() {
        "/".to_owned()
    } else {
        format!("/?q={}", url_encode(&params.q))
    };
    let mut c = chrome(&state, &headers, Nav::Search, &path);
    c.principal = Some(&principal);
    c.query = &params.q;
    // A scoped search stays scoped when refined from its result page.
    if let (Some(p), Some(v)) = (&params.project, &params.version) {
        c.scope = Some((p, v));
    }

    let mut body = String::from("<h1>Symbols</h1>");
    let projects = state.catalog.projects().len();
    if projects > 0 {
        let _ = write!(
            body,
            "<p class=\"subtitle\">Searching the latest version of {projects} project{}</p>",
            if projects == 1 { "" } else { "s" }
        );
    } else {
        match state.store.latest_commit().ok().flatten() {
            Some(commit) => {
                let _ = write!(
                    body,
                    "<p class=\"subtitle\">Indexed commit <code>{}</code></p>",
                    escape(commit.as_str())
                );
            }
            None => body.push_str("<p class=\"subtitle\">No commit has been indexed yet.</p>"),
        }
    }
    if !principal.can(Permission::Search) {
        body.push_str(&empty_state(icon::SEARCH, "Your role cannot search."));
    } else if params.q.is_empty() {
        body.push_str(&empty_state(
            icon::SEARCH,
            "Type a port, net, module or entity name in the search bar.",
        ));
        if !state.catalog.projects().is_empty() {
            body.push_str("<h2 class=\"section\">Projects</h2>");
            body.push_str(&browse::project_list(&state, &principal));
        }
    } else {
        body.push_str(&render_results(&state, &params));
    }
    Html(page("Symbols", &c, &body)).into_response()
}

fn empty_state(ico: &str, text: &str) -> String {
    format!(
        "<div class=\"card empty\">{}<div>{}</div></div>",
        svg(ico),
        escape(text)
    )
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn render_results(state: &AppState, params: &SearchParams) -> String {
    let Ok(result) = search(state, params) else {
        return empty_state(icon::ABOUT, "Search failed.");
    };
    let waiting: Vec<&str> = result
        .results
        .iter()
        .filter(|r| !r.indexed)
        .filter_map(|r| r.project.as_deref())
        .collect();
    let waiting = if waiting.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=\"subtitle\">Not indexed yet, not searched: {}</p>",
            escape(&waiting.join(", "))
        )
    };
    let scope = match (&params.project, &params.version) {
        (Some(p), Some(_)) => format!(
            "<p class=\"subtitle\">Searched {} {} \u{b7} <a href=\"/?q={}\">Search all projects</a></p>",
            escape(p),
            escape(
                result
                    .results
                    .first()
                    .and_then(|r| r.version.as_deref())
                    .unwrap_or("")
            ),
            escape(&url_encode(&params.q))
        ),
        _ => String::new(),
    };
    if result
        .results
        .iter()
        .all(|r| r.symbols.is_empty() && r.files.is_empty())
    {
        return format!(
            "{scope}{}{waiting}",
            empty_state(
                icon::SEARCH,
                &format!(
                    "Nothing matches \"{}\". Search covers declarations (ports, nets, modules, \
                     entities, clocks, device pins, Platform Designer systems and interfaces) and \
                     the paths of indexed files.",
                    params.q
                ),
            )
        );
    }
    let mut s = scope;
    for r in result
        .results
        .iter()
        .filter(|r| !r.symbols.is_empty() || !r.files.is_empty())
    {
        // Links stay on the version that was searched.
        let version = match (&params.version, &params.commit) {
            (Some(v), None) => v.as_str(),
            (_, Some(_)) => r.commit.as_str(),
            (None, None) => lutshark_git::LATEST,
        };
        if let Some(p) = &r.project {
            let _ = write!(
                s,
                "<h2 class=\"section\"><a href=\"{}\">{}</a> <span class=\"muted\">{}</span> \
                 <span class=\"badge\">{}</span></h2>",
                escape(&browse::version_url(p, version)),
                escape(p),
                escape(r.version.as_deref().unwrap_or(r.commit.as_str())),
                r.symbols.len() + r.files.len()
            );
        }
        s.push_str(&symbol_list(r, version));
        s.push_str(&file_list(r, version));
    }
    s.push_str(&waiting);
    s
}

/// The matching declarations of one searched commit.
fn symbol_list(r: &SearchHits, version: &str) -> String {
    let mut s = String::new();
    if !r.symbols.is_empty() {
        s.push_str("<ul class=\"card list\">");
    }
    for sym in &r.symbols {
        let kind = enum_name(&sym.kind);
        let (name, loc) = match &r.project {
            Some(p) => (
                format!(
                    "<a class=\"name\" href=\"{}\">{}</a>",
                    escape(&browse::ident_url(p, version, &sym.name)),
                    escape(&sym.name)
                ),
                format!(
                    "<a class=\"loc\" href=\"{}\">{}</a>",
                    escape(&browse::marked_line_url(
                        p,
                        version,
                        sym.location.path.as_str(),
                        &sym.name,
                        sym.location.start.line()
                    )),
                    escape(&sym.location.to_string())
                ),
            ),
            None => (
                format!("<span class=\"name\">{}</span>", escape(&sym.name)),
                format!(
                    "<span class=\"loc\">{}</span>",
                    escape(&sym.location.to_string())
                ),
            ),
        };
        let _ = write!(
            s,
            "<li><span class=\"tile\">{ico}</span>\
             <span>{name}<br>{loc}</span>\
             <span class=\"meta\"><span class=\"badge\">{kind}</span>\
             <span class=\"badge\">{lang}</span></span></li>",
            ico = svg(symbol_icon(&kind)),
            kind = escape(&kind),
            lang = escape(&enum_name(&sym.language)),
        );
    }
    if !r.symbols.is_empty() {
        s.push_str("</ul>");
    }
    s
}

/// The matching file paths of one searched commit.
fn file_list(r: &SearchHits, version: &str) -> String {
    let mut s = String::new();
    if let (Some(p), false) = (&r.project, r.files.is_empty()) {
        let _ = write!(
            s,
            "<h3 class=\"refsection\">Files <span class=\"badge\">{}</span></h3><ul class=\"card list\">",
            r.files.len()
        );
        for f in &r.files {
            let _ = write!(
                s,
                "<li><span class=\"tile\">{}</span><span><a class=\"name\" href=\"{}\">{}</a></span></li>",
                svg(icon::FILE),
                escape(&browse::path_url(p, version, f)),
                escape(f)
            );
        }
        s.push_str("</ul>");
    }
    s
}

/// The coverage page without a commit: one row per project.
fn coverage_overview_html(state: &AppState, rows: &[ProjectCoverage]) -> String {
    use coverage::{Counts, Group};
    let counts: Vec<Option<Counts>> = rows
        .iter()
        .map(|r| {
            state
                .store
                .coverage(&r.commit)
                .ok()
                .map(|rep| Counts::of(&rep))
        })
        .collect();
    let mut total = Counts::default();
    for c in counts.iter().flatten() {
        total.add(*c);
    }
    let mut body = String::from(
        "<p class=\"subtitle\">Latest version of every project; open a project for every file \
         and its reason</p>",
    );
    body.push_str(&coverage::tiles(total, &|_| "#projects".to_owned(), None));
    body.push_str(
        "<div class=\"card\" id=\"projects\"><table class=\"grid\"><thead><tr><th>Project</th><th>Version</th>",
    );
    for g in Group::ALL {
        let _ = write!(body, "<th>{}</th>", g.label());
    }
    body.push_str("</tr></thead><tbody>");
    for (r, c) in rows.iter().zip(&counts) {
        let href = format!(
            "/coverage?project={}&commit={}",
            url_encode(&r.project),
            r.commit.as_str()
        );
        let cells = match c {
            Some(c) => Group::ALL
                .iter()
                .map(|g| {
                    let n = c.get(*g);
                    if n > 0 && matches!(g, Group::Failed | Group::Incomplete) {
                        format!(
                            "<td><a class=\"badge {}\" href=\"{}&amp;show={}\">{n}</a></td>",
                            g.key(),
                            escape(&href),
                            g.key()
                        )
                    } else {
                        format!("<td>{n}</td>")
                    }
                })
                .collect::<String>(),
            None => format!("<td colspan=\"{}\">not indexed yet</td>", Group::ALL.len()),
        };
        let _ = write!(
            body,
            "<tr><td><a href=\"{}\">{}</a></td><td><code>{}</code></td>{cells}</tr>",
            escape(&href),
            escape(&r.project),
            escape(r.version.as_deref().unwrap_or(r.commit.as_str())),
        );
    }
    body.push_str("</tbody></table></div>");
    body
}

async fn coverage_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<CoverageParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::ViewCoverage)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let mut c = chrome(&state, &headers, Nav::Coverage, "/coverage");
    c.principal = Some(&principal);
    let mut body = String::from("<h1>Index completeness</h1>");
    if params.commit.is_none()
        && params.project.is_none()
        && let Some(rows) = coverage_overview(&state)
    {
        body.push_str(&coverage_overview_html(&state, &rows));
        return Html(page("Index completeness", &c, &body)).into_response();
    }
    let target = targets(&state, params.project.as_deref(), params.commit.as_deref())
        .ok()
        .and_then(|t| t.into_iter().next());
    let project = target.as_ref().and_then(|t| t.project.clone());
    let commit = target.map(|t| t.commit);
    let Some(commit) = commit else {
        body.push_str(&empty_state(
            icon::COVERAGE,
            "No commit has been indexed yet.",
        ));
        return Html(page("Index completeness", &c, &body)).into_response();
    };
    let Ok(report) = state.store.coverage(&commit) else {
        body.push_str(&empty_state(
            icon::COVERAGE,
            "Index completeness is not available.",
        ));
        return Html(page("Index completeness", &c, &body)).into_response();
    };
    body.push_str(&coverage::project_html(
        project.as_deref(),
        &commit,
        &report,
        params.show.as_deref(),
    ));
    Html(page("Index completeness", &c, &body)).into_response()
}

async fn about_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let principal = match access(&state, &headers, None) {
        Ok(p) => Some(p),
        Err(Denied::Unauthenticated) => None,
        Err(d) => return page_denied(&state, &headers, &d),
    };
    let mut c = chrome(&state, &headers, Nav::About, "/about");
    c.principal = principal.as_ref();
    if principal.is_none() {
        c.nav = Nav::None;
    }
    let a = &state.about;
    let body = format!(
        "<h1>About</h1><div class=\"card pad\"><dl class=\"kv\">\
         <dt>Version</dt><dd>{version}</dd>\
         <dt>Commit</dt><dd><code>{commit}</code></dd>\
         <dt>Source code</dt><dd><a href=\"{link}\" rel=\"noopener\">{link}</a></dd>\
         <dt>Licence</dt><dd>{license} (GNU Affero General Public License v3.0 only); \
         a commercial licence is also available</dd>\
         <dt>JSON</dt><dd><a href=\"/api/v1/about\"><code>/api/v1/about</code></a></dd>\
         <dt>User guide</dt><dd><code>docs/user/</code> in the <a href=\"{link}\" rel=\"noopener\">source \
         code of this version</a>; this server fetches nothing and links to no documentation \
         site of its own</dd>\
         </dl></div>\
         <h2 class=\"section\" id=\"confidence\">Confidence levels</h2>\
         <div class=\"card pad levels\"><p>Every reference carries exactly one level. A level is \
         never upgraded without a semantic reason; treat <i>heuristic</i> and <i>unresolved</i> \
         as leads to verify, not as findings.</p>{levels}</div>\
         <h2 class=\"section\" id=\"frontends\">Frontends</h2>\
         <div class=\"card pad\"><p class=\"muted\">In the order they are offered files: each file \
         goes to the first that accepts it. Every symbol and reference names the frontend and \
         version that produced it.</p>{frontends}</div>",
        version = escape(&a.version),
        commit = escape(&a.commit),
        link = escape(&a.source_link),
        license = escape(&a.license),
        levels = refs::levels(),
        frontends = frontend_table(&state.frontends),
    );
    Html(page("About", &c, &body)).into_response()
}

/// What each frontend of this build covers, for the About page.
fn frontend_role(name: &str) -> &'static str {
    match name {
        lutshark_tcl::NAME => {
            "SDC, QSF, QIP and _hw.tcl, evaluated in the Tcl sandbox: constraints and \
             assignments as Quartus would see them"
        }
        lutshark_qsys::NAME => "Platform Designer systems (.qsys) and IP-XACT components (.ip)",
        lutshark_hdl_vhdl::NAME => {
            "VHDL, analysed with the IEEE 1076-2008 libraries std and ieee: names resolved by \
             VHDL scoping, drivers, readers and port connections told apart"
        }
        lutshark_lexical::NAME => {
            "C/C++ and other Tcl, and HDL whose semantic frontend is not available: \
             declarations and name matches (heuristic links only)"
        }
        lutshark_hdl_verilog::NAME => {
            "Verilog/SystemVerilog, compiled and elaborated by slang: names resolved, drivers, \
             readers and port connections told apart (without slang the lexical index covers \
             them)"
        }
        _ => "",
    }
}

fn frontend_table(frontends: &[std::sync::Arc<dyn lutshark_model::Frontend>]) -> String {
    let mut s = String::from(
        "<table class=\"grid\"><thead><tr><th>Frontend</th><th>Version</th><th>Covers</th></tr>\
         </thead><tbody>",
    );
    for fe in frontends {
        let info = fe.info();
        let _ = write!(
            s,
            "<tr><td><code>{}</code></td><td><code>{}</code></td><td>{}</td></tr>",
            escape(&info.name),
            escape(&info.version),
            escape(frontend_role(&info.name))
        );
    }
    s.push_str("</tbody></table>");
    s
}

fn login_form(state: &AppState, headers: &HeaderMap, error: Option<&str>) -> String {
    let err = error.map_or(String::new(), |e| {
        format!("<div class=\"alert\" role=\"alert\">{}</div>", escape(e))
    });
    let c = chrome(state, headers, Nav::None, "/login");
    page(
        "Log in",
        &c,
        &format!(
            "<div class=\"card login\"><h1>Log in</h1>{err}\
             <form method=\"post\" action=\"/login\">\
             <label class=\"field\">User<input name=\"username\" autocomplete=\"username\" required autofocus></label>\
             <label class=\"field\">Password<input name=\"password\" type=\"password\" \
             autocomplete=\"current-password\" required></label>\
             <button class=\"btn wide\" type=\"submit\">Log in</button></form></div>"
        ),
    )
}

async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state.auth.mode() == AuthMode::None {
        return Redirect::to("/").into_response();
    }
    Html(login_form(&state, &headers, None)).into_response()
}

#[derive(Deserialize)]
struct LoginForm {
    username: String,
    password: String,
}

fn session_cookie(state: &AppState, value: &str, max_age: u64) -> String {
    let secure = if state.auth.config().cookie_secure {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    )
}

async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    extensions: Extensions,
    Form(form): Form<LoginForm>,
) -> Response {
    // Present when served with connect info (always in `lutshark serve`).
    let addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let user = form.username.clone();
    // Argon2 is CPU bound; keep it off the async worker threads.
    let auth = state.auth.clone();
    let result =
        tokio::task::spawn_blocking(move || auth.login(&form.username, &form.password, addr))
            .await
            .unwrap_or_else(|e| Err(AuthError::Crypto(e.to_string())));
    let client = addr.map_or_else(|| "unknown".to_owned(), |a| a.to_string());
    match result {
        Ok(token) => {
            tracing::info!(user = %user, client = %client, "login succeeded");
            let cookie =
                session_cookie(&state, token.as_str(), state.auth.config().session_ttl_secs);
            let mut res = Redirect::to("/").into_response();
            match HeaderValue::from_str(&cookie) {
                Ok(v) => {
                    res.headers_mut().insert(header::SET_COOKIE, v);
                    res
                }
                Err(_) => page_denied(&state, &headers, &Denied::Internal),
            }
        }
        Err(AuthError::LoginDisabled) => Redirect::to("/").into_response(),
        Err(AuthError::TooManyAttempts { retry_after }) => {
            // The user name is not logged on failure: people type
            // passwords into the wrong field.
            tracing::warn!(client = %client, "login refused: too many failed attempts");
            let secs = retry_after.as_secs().max(1);
            let mut res = (
                StatusCode::TOO_MANY_REQUESTS,
                Html(login_form(
                    &state,
                    &headers,
                    Some(&format!(
                        "Too many failed attempts. Try again in {secs} seconds."
                    )),
                )),
            )
                .into_response();
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(secs));
            res
        }
        Err(AuthError::InvalidCredentials) => {
            tracing::warn!(client = %client, "login failed");
            (
                StatusCode::UNAUTHORIZED,
                Html(login_form(
                    &state,
                    &headers,
                    Some("Invalid user name or password."),
                )),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "login error");
            page_denied(&state, &headers, &Denied::Internal)
        }
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers)
        && let Err(e) = state.auth.logout(&token)
    {
        tracing::error!(error = %e, "logout failed");
        return page_denied(&state, &headers, &Denied::Internal);
    }
    let target = match state.auth.mode() {
        AuthMode::None => "/",
        AuthMode::Local => "/login",
    };
    let mut res = Redirect::to(target).into_response();
    if let Ok(v) = HeaderValue::from_str(&session_cookie(&state, "", 0)) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}
