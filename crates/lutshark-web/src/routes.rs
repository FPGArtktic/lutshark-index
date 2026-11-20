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
mod diff;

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
        .route(
            "/p/{project}/{version}/ident/{name}",
            get(browse::ident_page),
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
        .layer(middleware::map_response(security_headers))
        .with_state(state)
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self'; form-action 'self'; \
             frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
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

/// Resolves the `commit` query parameter, defaulting to the latest
/// indexed commit. `Ok(None)` means nothing is indexed yet.
fn resolve_commit(state: &AppState, commit: Option<&str>) -> Result<Option<CommitId>, Fail> {
    match commit {
        Some(c) => CommitId::new(c)
            .map(Some)
            .map_err(|e| Fail::BadRequest(e.to_string())),
        None => state.store.latest_commit().map_err(|e| store_error(&e)),
    }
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
    limit: Option<usize>,
}

#[derive(Serialize)]
struct SearchResult {
    commit: Option<CommitId>,
    symbols: Vec<Symbol>,
}

fn search(state: &AppState, params: &SearchParams) -> Result<SearchResult, Fail> {
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let Some(commit) = resolve_commit(state, params.commit.as_deref())? else {
        return Ok(SearchResult {
            commit: None,
            symbols: Vec::new(),
        });
    };
    let symbols = state
        .store
        .search_symbols(&commit, &params.q, limit)
        .map_err(|e| store_error(&e))?;
    Ok(SearchResult {
        commit: Some(commit),
        symbols,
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
    let commit = match resolve_commit(&state, params.commit.as_deref()) {
        Ok(c) => c,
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

    let mut body = String::from("<h1>Symbols</h1>");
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
    if result.symbols.is_empty() {
        return empty_state(
            icon::SEARCH,
            &format!("No symbol matches \"{}\".", params.q),
        );
    }
    let mut s = String::from("<ul class=\"card list\">");
    for sym in &result.symbols {
        let kind = enum_name(&sym.kind);
        let _ = write!(
            s,
            "<li><span class=\"tile\">{ico}</span>\
             <span><span class=\"name\">{name}</span><br><span class=\"loc\">{loc}</span></span>\
             <span class=\"meta\"><span class=\"badge\">{kind}</span>\
             <span class=\"badge\">{lang}</span></span></li>",
            ico = svg(symbol_icon(&kind)),
            name = escape(&sym.name),
            loc = escape(&sym.location.to_string()),
            kind = escape(&kind),
            lang = escape(&enum_name(&sym.language)),
        );
    }
    s.push_str("</ul>");
    s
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
    let mut body = String::from("<h1>Coverage</h1>");
    let commit = resolve_commit(&state, params.commit.as_deref())
        .ok()
        .flatten();
    let Some(commit) = commit else {
        body.push_str(&empty_state(
            icon::COVERAGE,
            "No commit has been indexed yet.",
        ));
        return Html(page("Coverage", &c, &body)).into_response();
    };
    let Ok(report) = state.store.coverage(&commit) else {
        body.push_str(&empty_state(icon::COVERAGE, "Coverage is not available."));
        return Html(page("Coverage", &c, &body)).into_response();
    };
    let sum = report.summary();
    let _ = write!(
        body,
        "<p class=\"subtitle\">Commit <code>{}</code>: what happened to every file</p>\
         <div class=\"stats\">\
         <div class=\"card stat indexed\"><b>{}</b><span>indexed</span></div>\
         <div class=\"card stat partial\"><b>{}</b><span>partial</span></div>\
         <div class=\"card stat skipped\"><b>{}</b><span>skipped</span></div>\
         <div class=\"card stat failed\"><b>{}</b><span>failed</span></div></div>",
        escape(commit.as_str()),
        sum.indexed,
        sum.partial,
        sum.skipped,
        sum.failed
    );
    body.push_str(
        "<div class=\"card\"><table class=\"grid\"><thead><tr><th>File</th><th>Language</th>\
         <th>Status</th><th>Reason</th></tr></thead><tbody>",
    );
    for e in &report.entries {
        let status = enum_name(&e.status);
        let status = if status.is_empty() {
            serde_json::to_value(&e.status)
                .ok()
                .and_then(|v| v.get("status").and_then(|s| s.as_str().map(str::to_owned)))
                .unwrap_or_default()
        } else {
            status
        };
        let _ = write!(
            body,
            "<tr><td><code>{}</code></td><td>{}</td><td><span class=\"badge {cls}\">{cls}</span></td><td>{}</td></tr>",
            escape(e.path.as_str()),
            escape(&e.language.map(|l| enum_name(&l)).unwrap_or_default()),
            escape(e.status.reason().unwrap_or("")),
            cls = escape(&status),
        );
    }
    body.push_str("</tbody></table></div>");
    Html(page("Coverage", &c, &body)).into_response()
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
         </dl></div>",
        version = escape(&a.version),
        commit = escape(&a.commit),
        link = escape(&a.source_link),
        license = escape(&a.license),
    );
    Html(page("About", &c, &body)).into_response()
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
