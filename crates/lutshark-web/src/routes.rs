// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Route handlers.

use std::fmt::Write as _;

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use lutshark_auth::{AuthError, AuthMode, Permission};
use lutshark_model::{CommitId, CoverageReport, Symbol};
use lutshark_store::StoreError;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::html::{escape, page};
use crate::{AppState, Denied, SESSION_COOKIE, access, session_token};

/// Maximum number of search results per request.
const MAX_LIMIT: usize = 500;
const DEFAULT_LIMIT: usize = 50;

pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/", get(index_page))
        .route("/login", get(login_page).post(login_submit))
        .route("/logout", post(logout))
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
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; \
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

fn page_denied(state: &AppState, d: &Denied) -> Response {
    match d {
        Denied::Unauthenticated => Redirect::to("/login").into_response(),
        Denied::Forbidden(p) => (
            StatusCode::FORBIDDEN,
            Html(page(
                "Forbidden",
                None,
                &state.about,
                &format!(
                    "<p>Your role lacks the permission <code>{}</code>.</p>",
                    escape(permission_name(*p))
                ),
            )),
        )
            .into_response(),
        Denied::Internal => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(page("Error", None, &state.about, "<p>Internal error.</p>")),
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

async fn index_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Response {
    let principal = match access(&state, &headers, Some(Permission::Browse)) {
        Ok(p) => p,
        Err(d) => return page_denied(&state, &d),
    };
    let mut body = String::new();
    let latest = state.store.latest_commit().ok().flatten();
    match &latest {
        Some(c) => {
            let _ = write!(
                body,
                "<p>Indexed commit: <code>{}</code></p>",
                escape(c.as_str())
            );
        }
        None => body.push_str("<p>No commit has been indexed yet.</p>"),
    }
    if principal.can(Permission::Search) {
        let _ = write!(
            body,
            "<form method=\"get\" action=\"/\"><label>Symbol <input name=\"q\" value=\"{}\"></label> \
             <button type=\"submit\">Search</button></form>",
            escape(&params.q)
        );
        if !params.q.is_empty() {
            body.push_str(&render_results(&state, &params));
        }
    }
    Html(page("Index", Some(&principal), &state.about, &body)).into_response()
}

fn render_results(state: &AppState, params: &SearchParams) -> String {
    let Ok(result) = search(state, params) else {
        return "<p>Search failed.</p>".to_owned();
    };
    if result.symbols.is_empty() {
        return format!(
            "<p>No symbol matches <code>{}</code>.</p>",
            escape(&params.q)
        );
    }
    let mut s = String::from(
        "<table><thead><tr><th>Name</th><th>Kind</th><th>Location</th></tr></thead><tbody>",
    );
    for sym in &result.symbols {
        let _ = write!(
            s,
            "<tr><td><code>{}</code></td><td>{}</td><td><code>{}</code></td></tr>",
            escape(&sym.name),
            escape(&enum_name(&sym.kind)),
            escape(&sym.location.to_string()),
        );
    }
    s.push_str("</tbody></table>");
    s
}

fn login_form(state: &AppState, error: Option<&str>) -> String {
    let err = error.map_or(String::new(), |e| {
        format!("<p role=\"alert\"><strong>{}</strong></p>", escape(e))
    });
    page(
        "Log in",
        None,
        &state.about,
        &format!(
            "{err}<form method=\"post\" action=\"/login\">\
             <p><label>User <input name=\"username\" autocomplete=\"username\" required></label></p>\
             <p><label>Password <input name=\"password\" type=\"password\" \
             autocomplete=\"current-password\" required></label></p>\
             <p><button type=\"submit\">Log in</button></p></form>"
        ),
    )
}

async fn login_page(State(state): State<AppState>) -> Response {
    if state.auth.mode() == AuthMode::None {
        return Redirect::to("/").into_response();
    }
    Html(login_form(&state, None)).into_response()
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

async fn login_submit(State(state): State<AppState>, Form(form): Form<LoginForm>) -> Response {
    // Argon2 is CPU bound; keep it off the async worker threads.
    let auth = state.auth.clone();
    let result = tokio::task::spawn_blocking(move || auth.login(&form.username, &form.password))
        .await
        .unwrap_or_else(|e| Err(AuthError::Crypto(e.to_string())));
    match result {
        Ok(token) => {
            tracing::info!("login succeeded");
            let cookie =
                session_cookie(&state, token.as_str(), state.auth.config().session_ttl_secs);
            let mut res = Redirect::to("/").into_response();
            match HeaderValue::from_str(&cookie) {
                Ok(v) => {
                    res.headers_mut().insert(header::SET_COOKIE, v);
                    res
                }
                Err(_) => page_denied(&state, &Denied::Internal),
            }
        }
        Err(AuthError::LoginDisabled) => Redirect::to("/").into_response(),
        Err(AuthError::InvalidCredentials) => {
            tracing::warn!("login failed");
            (
                StatusCode::UNAUTHORIZED,
                Html(login_form(&state, Some("Invalid user name or password."))),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "login error");
            page_denied(&state, &Denied::Internal)
        }
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers)
        && let Err(e) = state.auth.logout(&token)
    {
        tracing::error!(error = %e, "logout failed");
        return page_denied(&state, &Denied::Internal);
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
