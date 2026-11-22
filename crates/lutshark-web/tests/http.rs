// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! HTTP-level tests of the router in both authentication modes.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use lutshark_auth::{AuthConfig, AuthMode, Role, UserConfig, hash_password};
use lutshark_model::{
    CommitId, CoverageStatus, FrontendInfo, FrontendOutput, Language, Location, Position, RepoPath,
    Symbol, SymbolId, SymbolKind,
};
use lutshark_store::{IndexStore, MemoryStore};
use lutshark_web::{AppState, Config, router};
use serde_json::Value;
use tower::ServiceExt;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn seeded_store() -> Arc<dyn IndexStore> {
    let store = MemoryStore::new();
    let commit = CommitId::new(COMMIT).unwrap();
    let fe = FrontendInfo {
        name: "test".into(),
        version: "1".into(),
    };
    let mut out = FrontendOutput::empty(fe.clone(), commit.clone());
    for (name, line) in [("clk_50", 3), ("<script>x", 4)] {
        out.symbols.push(Symbol {
            id: SymbolId::new(format!("p:{name}")).unwrap(),
            name: name.into(),
            kind: SymbolKind::Port,
            language: Language::Verilog,
            location: Location::new(
                RepoPath::new("rtl/top.v").unwrap(),
                Position::new(line, 1).unwrap(),
            ),
            parent: None,
            provenance: fe.provenance(&commit),
        });
    }
    out.coverage.record(
        RepoPath::new("rtl/top.v").unwrap(),
        Some(Language::Verilog),
        CoverageStatus::Indexed,
    );
    store.put(out).unwrap();
    Arc::new(store)
}

fn app(auth: AuthConfig) -> Router {
    let config = Config {
        auth,
        ..Config::default()
    };
    config.validate().unwrap();
    router(AppState::new(&config, seeded_store()).unwrap())
}

fn local_app() -> Router {
    app(AuthConfig {
        mode: AuthMode::Local,
        users: vec![
            UserConfig {
                name: "alice".into(),
                password_hash: hash_password("alice-pw").unwrap(),
                role: Role::Auditor,
            },
            UserConfig {
                name: "victor".into(),
                password_hash: hash_password("victor-pw").unwrap(),
                role: Role::Viewer,
            },
        ],
        ..AuthConfig::default()
    })
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn get_with_cookie(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn login(user: &str, password: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("username={user}&password={password}")))
        .unwrap()
}

async fn session_cookie(app: &Router, user: &str, password: &str) -> String {
    let (status, headers, _) = send(app, login(user, password)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let set = headers[header::SET_COOKIE].to_str().unwrap().to_owned();
    set.split(';').next().unwrap().to_owned()
}

fn json(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}

// ----- mode none ----------------------------------------------------------

#[tokio::test]
async fn healthz_is_open() {
    let (status, _, body) = send(&app(AuthConfig::default()), get("/healthz")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");
}

#[tokio::test]
async fn about_reports_version_commit_and_source() {
    let (status, _, body) = send(&app(AuthConfig::default()), get("/api/v1/about")).await;
    assert_eq!(status, StatusCode::OK);
    let v = json(&body);
    assert_eq!(v["license"], "AGPL-3.0-only");
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert!(v["source_url"].as_str().unwrap().starts_with("https://"));
    assert!(v["commit"].is_string());
}

#[tokio::test]
async fn every_page_has_source_link_and_security_headers() {
    let app = app(AuthConfig::default());
    let (status, headers, body) = send(&app, get("/")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<footer>"));
    assert!(body.contains("Source code</a>"));
    assert!(body.contains("GNU Affero General Public License"));
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
}

#[tokio::test]
async fn anonymous_viewer_can_search() {
    let app = app(AuthConfig::default());
    let (status, _, body) = send(&app, get("/api/v1/whoami")).await;
    assert_eq!(status, StatusCode::OK);
    let v = json(&body);
    assert_eq!(v["role"], "viewer");
    assert_eq!(v["user"], Value::Null);
    assert_eq!(v["auth_mode"], "none");

    let (status, _, body) = send(&app, get("/api/v1/symbols?q=CLK")).await;
    assert_eq!(status, StatusCode::OK);
    let v = json(&body);
    assert_eq!(v["commit"], COMMIT);
    assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
    assert_eq!(v["symbols"][0]["name"], "clk_50");
}

#[tokio::test]
async fn anonymous_viewer_is_forbidden_from_coverage() {
    let (status, _, body) = send(&app(AuthConfig::default()), get("/api/v1/coverage")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        json(&body)["error"]
            .as_str()
            .unwrap()
            .contains("view_coverage")
    );
}

#[tokio::test]
async fn anonymous_auditor_gets_coverage() {
    let app = app(AuthConfig {
        anonymous_role: Role::Auditor,
        ..AuthConfig::default()
    });
    let (status, _, body) = send(&app, get("/api/v1/coverage")).await;
    assert_eq!(status, StatusCode::OK);
    let v = json(&body);
    assert_eq!(v["summary"]["indexed"], 1);
}

#[tokio::test]
async fn bad_or_unknown_commit_is_reported() {
    let app = app(AuthConfig::default());
    let (status, _, _) = send(&app, get("/api/v1/symbols?q=x&commit=abc")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let other = "f".repeat(40);
    let (status, _, _) = send(&app, get(&format!("/api/v1/symbols?commit={other}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn html_output_is_escaped() {
    let app = app(AuthConfig::default());
    let (status, _, body) = send(&app, get("/?q=%3Cscript%3E")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("<script"));
    assert!(body.contains("&lt;script&gt;x"));
}

#[tokio::test]
async fn login_is_disabled_in_mode_none() {
    let app = app(AuthConfig::default());
    let (status, headers, _) = send(&app, get("/login")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/");
}

// ----- mode local ---------------------------------------------------------

#[tokio::test]
async fn local_mode_requires_login() {
    let app = local_app();
    let (status, _, _) = send(&app, get("/api/v1/whoami")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, headers, _) = send(&app, get("/")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/login");
    let (status, _, body) = send(&app, get("/login")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("type=\"password\""));
    assert!(body.contains("Source code</a>"));
    let (status, _, _) = send(
        &app,
        get_with_cookie("/api/v1/whoami", "lutshark_session=forged"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_password_is_rejected_without_cookie() {
    let app = local_app();
    let (status, headers, body) = send(&app, login("alice", "nope")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(body.contains("Invalid user name or password."));
}

#[tokio::test]
async fn session_cookie_has_security_attributes() {
    let app = local_app();
    let (_, headers, _) = send(&app, login("alice", "alice-pw")).await;
    let set = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("lutshark_session="));
    assert!(set.contains("HttpOnly"));
    assert!(set.contains("SameSite=Strict"));
    assert!(set.contains("Secure"));
    assert!(set.contains("Path=/"));
}

#[tokio::test]
async fn logged_in_auditor_sees_coverage_until_logout() {
    let app = local_app();
    let cookie = session_cookie(&app, "alice", "alice-pw").await;

    let (status, _, body) = send(&app, get_with_cookie("/api/v1/whoami", &cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json(&body)["user"], "alice");
    assert_eq!(json(&body)["role"], "auditor");

    let (status, _, _) = send(&app, get_with_cookie("/api/v1/coverage", &cookie)).await;
    assert_eq!(status, StatusCode::OK);

    let logout = Request::builder()
        .method("POST")
        .uri("/logout")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let (status, headers, _) = send(&app, logout).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(
        headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    let (status, _, _) = send(&app, get_with_cookie("/api/v1/whoami", &cookie)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn logged_in_viewer_is_forbidden_from_coverage() {
    let app = local_app();
    let cookie = session_cookie(&app, "victor", "victor-pw").await;
    let (status, _, _) = send(&app, get_with_cookie("/api/v1/symbols?q=clk", &cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&app, get_with_cookie("/api/v1/coverage", &cookie)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ----- UI -----------------------------------------------------------------

fn post_form(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn csp_forbids_scripts_and_inline_styles() {
    let (_, headers, _) = send(&app(AuthConfig::default()), get("/")).await;
    let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(!csp.contains("unsafe-inline"));
    assert!(!csp.contains("script-src"));
}

#[tokio::test]
async fn stylesheet_is_served() {
    let (status, headers, body) = send(&app(AuthConfig::default()), get("/static/style.css")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/css")
    );
    assert!(body.contains("prefers-color-scheme"));
}

#[tokio::test]
async fn theme_toggle_sets_cookie_and_returns() {
    let app = app(AuthConfig::default());
    let (status, headers, _) =
        send(&app, post_form("/theme", "theme=dark&back=%2F%3Fq%3Dclk")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/?q=clk");
    let set = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("lutshark_theme=dark"));

    let (_, _, body) = send(&app, get_with_cookie("/", "lutshark_theme=dark")).await;
    assert!(body.contains("<html lang=\"en\" data-theme=\"dark\">"));
    let (_, _, body) = send(&app, get_with_cookie("/", "lutshark_theme=<x>")).await;
    assert!(body.contains("<html lang=\"en\">"));
}

#[tokio::test]
async fn theme_toggle_is_not_an_open_redirect() {
    let app = app(AuthConfig::default());
    for back in [
        "%2F%2Fevil.example",
        "https%3A%2F%2Fevil.example",
        "%2F%5Cevil",
    ] {
        let (_, headers, _) = send(
            &app,
            post_form("/theme", &format!("theme=light&back={back}")),
        )
        .await;
        assert_eq!(headers[header::LOCATION], "/", "{back}");
    }
}

#[tokio::test]
async fn coverage_page_respects_permissions() {
    let (status, _, _) = send(&app(AuthConfig::default()), get("/coverage")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let auditor = app(AuthConfig {
        anonymous_role: Role::Auditor,
        ..AuthConfig::default()
    });
    let (status, _, body) = send(&auditor, get("/coverage")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("rtl/top.v"));
    assert!(body.contains("badge indexed"));
    assert!(body.contains("Source code</a>"));
}

#[tokio::test]
async fn sidebar_hides_entries_without_permission() {
    let (_, _, body) = send(&app(AuthConfig::default()), get("/")).await;
    assert!(body.contains("href=\"/about\""));
    assert!(!body.contains("href=\"/coverage\""));
}

#[tokio::test]
async fn about_page_is_public_and_links_source() {
    let (status, _, body) = send(&local_app(), get("/about")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("/tree/") || body.contains("github.com"));
    assert!(body.contains("AGPL-3.0-only"));
    // What the levels mean and which frontends produced the index.
    assert!(body.contains("id=\"confidence\""));
    assert!(body.contains("<span class=\"lvl heuristic\">"), "{body}");
    assert!(body.contains("<td><code>tcl</code></td>"), "{body}");
    assert!(body.contains("evaluated in the Tcl sandbox"));
    assert!(body.contains("<td><code>hdl-verilog</code></td>"));
}

#[tokio::test]
async fn repeated_failures_get_429_with_retry_after() {
    let app = local_app();
    for _ in 0..5 {
        let (status, _, _) = send(&app, login("victor", "wrong")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    // Locked: even the right password is refused without being checked.
    let (status, headers, body) = send(&app, login("victor", "victor-pw")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(
        headers[header::RETRY_AFTER]
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert!(body.contains("Too many failed attempts"));
    assert!(!headers.contains_key(header::SET_COOKIE));
    // Other users are not affected (no client address in oneshot tests).
    session_cookie(&app, "alice", "alice-pw").await;
}
