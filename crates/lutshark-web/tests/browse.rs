// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Repository directory, indexing and the Elixir-style source browser.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use gix::objs::tree::{Entry, EntryKind as K};
use http_body_util::BodyExt;
use lutshark_auth::{AuthConfig, Role};
use lutshark_model::Frontend;
use lutshark_store::{IndexStore, MemoryStore};
use lutshark_web::catalog::ReposConfig;
use lutshark_web::{AppState, Config, router};
use serde_json::Value;
use tower::ServiceExt;

fn sig(time: &'static str) -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "Test".into(),
        email: "test@example.org".into(),
        time,
    }
}

fn tree(repo: &gix::Repository, entries: Vec<(&str, K, gix::ObjectId)>) -> gix::ObjectId {
    let mut entries: Vec<Entry> = entries
        .into_iter()
        .map(|(n, k, oid)| Entry {
            mode: k.into(),
            filename: n.into(),
            oid,
        })
        .collect();
    entries.sort();
    repo.write_object(gix::objs::Tree { entries })
        .unwrap()
        .detach()
}

/// A repository directory with project `demo`: v1.0 has rtl/top.v and
/// top.sdc; latest adds a README and changes top.v.
fn repos(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lutshark-browse-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("not-a-repo")).unwrap();
    let repo = gix::init_bare(root.join("demo.git")).unwrap();
    let v1 = repo
        .write_blob(b"module top(input clk);\n  // <script>alert(1)</script>\nendmodule\n")
        .unwrap()
        .detach();
    let v2 = repo
        .write_blob(b"module top(input clk, output led);\nendmodule\n")
        .unwrap()
        .detach();
    let sdc = repo
        .write_blob(b"create_clock -period 20 [get_ports clk]\n")
        .unwrap()
        .detach();
    let readme = repo
        .write_blob(b"demo\n\n![logo](img/logo.png)\n")
        .unwrap()
        .detach();
    let png = repo
        .write_blob(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        .unwrap()
        .detach();
    let svg = repo
        .write_blob(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>")
        .unwrap()
        .detach();
    let fake = repo
        .write_blob(b"<html><script>alert(1)</script></html>")
        .unwrap()
        .detach();
    let img = tree(
        &repo,
        vec![
            ("fake.png", K::Blob, fake),
            ("logo.png", K::Blob, png),
            ("x.svg", K::Blob, svg),
        ],
    );
    let rtl1 = tree(&repo, vec![("top.v", K::Blob, v1)]);
    let rtl2 = tree(&repo, vec![("top.v", K::Blob, v2)]);
    let t1 = tree(
        &repo,
        vec![("rtl", K::Tree, rtl1), ("top.sdc", K::Blob, sdc)],
    );
    let t2 = tree(
        &repo,
        vec![
            ("img", K::Tree, img),
            ("rtl", K::Tree, rtl2),
            ("top.sdc", K::Blob, sdc),
            ("README.md", K::Blob, readme),
        ],
    );
    let c1 = repo
        .commit_as(
            sig("1700000000 +0000"),
            sig("1700000000 +0000"),
            "refs/heads/main",
            "first",
            t1,
            Vec::<gix::ObjectId>::new(),
        )
        .unwrap()
        .detach();
    repo.commit_as(
        sig("1800000000 +0000"),
        sig("1800000000 +0000"),
        "refs/heads/main",
        "second",
        t2,
        vec![c1],
    )
    .unwrap();
    repo.tag_reference(
        "v1.0",
        c1,
        gix::refs::transaction::PreviousValue::MustNotExist,
    )
    .unwrap();
    root
}

fn app(tag: &str, role: Role) -> (Router, Arc<dyn IndexStore>) {
    let (state, store) = state(tag, role);
    (router(state), store)
}

/// The app with a review store the test can look into.
fn app_with_review(tag: &str, role: Role) -> (Router, Arc<MemoryStore>) {
    let (state, _) = state(tag, role);
    let review = Arc::new(MemoryStore::new());
    (router(state.with_review(review.clone())), review)
}

fn state(tag: &str, role: Role) -> (AppState, Arc<dyn IndexStore>) {
    let root = repos(tag);
    let config = Config {
        auth: AuthConfig {
            anonymous_role: role,
            ..AuthConfig::default()
        },
        repos: Some(ReposConfig {
            root,
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds: Vec::new(),
        }),
        ..Config::default()
    };
    config.validate().unwrap();
    let store: Arc<dyn IndexStore> = Arc::new(MemoryStore::new());
    // The expectations below are those of the lexical index for Verilog;
    // they must not depend on whether slang is installed here.
    let frontends: Vec<Arc<dyn Frontend>> = lutshark_web::default_frontends()
        .into_iter()
        .map(|f| {
            if f.info().name == lutshark_hdl_verilog::NAME {
                Arc::new(lutshark_hdl_verilog::VerilogFrontend::default()) as Arc<dyn Frontend>
            } else {
                f
            }
        })
        .collect();
    let state = AppState::new(&config, store.clone())
        .unwrap()
        .with_frontends(frontends);
    let report = state.scan_repos(config.repos.as_ref().unwrap());
    assert_eq!(report.indexed, 2, "latest and v1.0 are indexed");
    assert_eq!(report.skipped.len(), 1, "not-a-repo is reported");
    (state, store)
}

async fn get(app: &Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let res = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn project_list_shows_projects_and_unindexed_dirs_to_auditors() {
    let (app, _) = app("list", Role::Auditor);
    let (status, _, body) = get(&app, "/projects").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("href=\"/p/demo/latest/source/\""));
    assert!(body.contains("1 tag"));
    assert!(body.contains("latest (main @"));
    // Files per language in latest: top.v and top.sdc (README has none).
    assert!(
        body.contains(
            "<span class=\"langmix\"><span class=\"lang\">verilog <b>1</b></span>\
             <span class=\"lang\">sdc <b>1</b></span></span>"
        ),
        "{body}"
    );
    assert!(body.contains("not-a-repo"));
    let (_, _, home) = get(&app, "/").await;
    assert!(home.contains("/p/demo/latest/source/"));
}

#[tokio::test]
async fn viewers_do_not_see_scan_problems() {
    let (app, _) = app("viewer", Role::Viewer);
    let (_, _, body) = get(&app, "/projects").await;
    assert!(!body.contains("not-a-repo"));
}

#[tokio::test]
async fn browse_directories_files_and_versions() {
    let (app, _) = app("browse", Role::Viewer);
    let (status, headers, _) = get(&app, "/p/demo").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/p/demo/latest/source/");

    let (status, _, root) = get(&app, "/p/demo/latest/source/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(root.contains("href=\"/p/demo/latest/source/rtl\""));
    assert!(root.contains("README"));
    // The README is rendered below the listing.
    assert!(root.contains("<article class=\"markdown\"><p>demo</p>"));
    // Version panel: latest, the branch and the tag, plus recent commits,
    // each linking to the same page in that version.
    assert!(root.contains("href=\"/p/demo/v1.0/source/\""));
    assert!(root.contains("<h3>Branches<span class=\"count\">1</span></h3>"));
    assert!(root.contains("<h3>Recent commits<span class=\"count\">2</span></h3>"));

    let (_, _, old_root) = get(&app, "/p/demo/v1.0/source/").await;
    assert!(!old_root.contains("README"));

    let (status, _, file) = get(&app, "/p/demo/v1.0/source/rtl/top.v").await;
    assert_eq!(status, StatusCode::OK);
    assert!(file.contains("id=\"L3\""));
    assert!(file.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!file.contains("<script>"));
    assert!(file.contains(">verilog<"));
    // A file's panel keeps branches and tags; its own changes replace the
    // project's recent commits.
    assert!(file.contains("<h3>Tags<span class=\"count\">1</span></h3>"));
    assert!(file.contains("<h3>Changes to this file<span class=\"count\">2</span></h3>"));
    assert!(!file.contains("<h3>Recent commits"));
    // Syntax colouring and identifier links.
    assert!(file.contains("<span class=\"kw\">module</span>"));
    assert!(file.contains("href=\"/p/demo/v1.0/ident/clk\""));

    let (_, _, latest) = get(&app, "/p/demo/latest/source/rtl/top.v").await;
    assert!(latest.contains("<span class=\"kw\">output</span>"));
    assert!(latest.contains(">led</a>"));
}

#[tokio::test]
async fn version_switch_keeps_the_path() {
    let (app, _) = app("switch", Role::Viewer);
    let (status, headers, _) = get(&app, "/p/demo/switch?v=v1.0&path=rtl%2Ftop.v").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/p/demo/v1.0/source/rtl/top.v");
    let (_, headers, _) = get(&app, "/p/demo/switch?v=v1.0&path=..%2F..%2Fetc").await;
    assert_eq!(headers[header::LOCATION], "/p/demo/v1.0/source/");
}

#[tokio::test]
async fn unknown_project_version_and_path_are_404() {
    let (app, _) = app("missing", Role::Viewer);
    for uri in [
        "/p/nope/latest/source/",
        "/p/demo/v9.9/source/",
        "/p/demo/latest/source/nope.v",
        "/p/demo/latest/source/rtl/..%2F..%2Fsecret",
    ] {
        let (status, _, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            body.contains("Source code</a>"),
            "{uri}: footer on error pages"
        );
    }
}

#[tokio::test]
async fn every_file_with_a_known_language_is_covered() {
    let (app, store) = app("coverage", Role::Auditor);
    let latest = store.latest_commit().unwrap().unwrap();
    let report = store.coverage(&latest).unwrap();
    let mut entries: Vec<(String, String)> = report
        .entries
        .iter()
        .map(|e| {
            (
                e.path.to_string(),
                e.status.reason().unwrap_or("").to_owned(),
            )
        })
        .collect();
    entries.sort();
    // README has no known language and is not part of the index; top.v
    // gets the lexical index only and says so; top.sdc is evaluated in the
    // Tcl sandbox without unknown commands or errors.
    assert_eq!(entries.len(), 2);
    assert!(entries[0].0 == "rtl/top.v" && entries[0].1.contains("lexical index only"));
    assert!(
        entries[1].0 == "top.sdc" && entries[1].1.is_empty(),
        "{entries:?}"
    );

    let (status, _, body) = get(&app, &format!("/api/v1/coverage?commit={latest}")).await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["summary"]["partial"], 1);
    assert_eq!(v["summary"]["indexed"], 1);
}

#[tokio::test]
async fn identifier_page_lists_definitions_and_references() {
    let (app, _) = app("ident", Role::Viewer);
    let (status, _, body) = get(&app, "/p/demo/latest/ident/clk").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Defined in"));
    assert!(body.contains("rtl/top.v:1"), "port declaration");
    // Declarations name the frontend that found them.
    assert!(body.contains("<span class=\"badge prov\""), "{body}");
    assert!(body.contains("top.sdc"), "mentioned in the SDC");
    // One row per reference, the level as a word, the reason as text.
    assert!(body.contains("<table class=\"reflist\">"), "{body}");
    assert!(body.contains("<span class=\"lvl "));
    assert!(body.contains("<td class=\"why\">"));
    assert!(body.contains("What the confidence levels mean"));
    // The compact view keeps one chip per line.
    let (_, _, compact) = get(&app, "/p/demo/latest/ident/clk?view=compact").await;
    assert!(compact.contains("class=\"ref ") && !compact.contains("class=\"reflist\""));
    // Line links open the file with the identifier marked.
    assert!(
        body.contains("href=\"/p/demo/latest/source/rtl/top.v?mark=clk&amp;at=1#L1\""),
        "{body}"
    );
    let (status, _, file) = get(&app, "/p/demo/latest/source/rtl/top.v?mark=clk").await;
    assert_eq!(status, StatusCode::OK);
    assert!(file.contains("<tr id=\"L1\" class=\"mark-def\">"), "{file}");
    // With a position, that line, its chip and the counter show it; a
    // malformed position is ignored, not an error.
    let (_, _, at) = get(&app, "/p/demo/latest/source/rtl/top.v?mark=clk&at=1").await;
    assert!(
        at.contains("<tr id=\"L1\" class=\"mark-def mark-at\">"),
        "{at}"
    );
    assert!(at.contains("<span class=\"pos\">1 / "), "{at}");
    let (status, _, _) = get(&app, "/p/demo/latest/source/rtl/top.v?mark=clk&at=x").await;
    assert_eq!(status, StatusCode::OK);
    assert!(file.contains("class=\"markbar\""));
    assert!(file.contains("class=\"ruler\""));
    // Without the parameter nothing is marked.
    let (_, _, plain) = get(&app, "/p/demo/latest/source/rtl/top.v").await;
    assert!(!plain.contains("mark-def") && !plain.contains("markbar"));
    // The name is shown as asked for when a declaration has that spelling.
    let (_, _, upper) = get(&app, "/p/demo/latest/ident/CLK").await;
    assert!(
        upper.contains("<span class=\"identname\">clk</span>"),
        "{upper}"
    );
    // Unknown names give an honest empty page, not an error.
    let (status, _, body) = get(&app, "/p/demo/latest/ident/nothing_here").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("No declaration found."));
}

#[tokio::test]
async fn any_commit_can_be_browsed_and_is_indexed_on_demand() {
    let (app, store) = app("commit", Role::Viewer);
    let before = store.commits().unwrap().len();
    let (_, _, root) = get(&app, "/p/demo/latest/source/").await;
    // The first commit is listed under Recent commits by its full id.
    let first = root
        .split("href=\"/p/demo/")
        .filter_map(|s| s.split('/').next())
        .find(|v| v.len() == 40)
        .unwrap()
        .to_owned();
    let (status, _, _) = get(&app, &format!("/p/demo/{first}/source/rtl/top.v")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = get(&app, &format!("/p/demo/{first}/ident/top")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(store.commits().unwrap().len() >= before);
}

#[tokio::test]
async fn compare_versions_lists_changes_and_diffs_files() {
    let (app, _) = app("compare", Role::Viewer);
    let (status, _, body) = get(&app, "/p/demo/compare?from=v1.0&to=latest").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("5 files changed"), "{body}");
    assert!(body.contains("tile change added"));
    assert!(body.contains("README.md"));
    assert!(body.contains("tile change modified"));
    assert!(body.contains("rtl/top.v"));
    assert!(
        !body.contains(">top.sdc<"),
        "unchanged files are not listed"
    );

    let (status, _, file) = get(
        &app,
        "/p/demo/compare/file?from=v1.0&to=latest&path=rtl%2Ftop.v",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(file.contains("class=\"src del\""));
    assert!(file.contains("class=\"src ins\""));
    assert!(file.contains("diff split"));
    assert!(file.contains(">led</a>"), "identifiers stay links");

    let (_, _, unified) = get(
        &app,
        "/p/demo/compare/file?from=v1.0&to=latest&path=rtl%2Ftop.v&layout=unified",
    )
    .await;
    assert!(unified.contains("diff unified"));

    let (status, _, _) = get(&app, "/p/demo/compare?from=nope&to=latest").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn diff_lines_offer_a_comment_on_the_compared_version() {
    let url = "/p/demo/compare/file?from=v1.0&to=latest&path=rtl%2Ftop.v";
    let (auditor, _) = app("diffc", Role::Auditor);
    let (_, _, body) = get(&auditor, url).await;
    assert!(
        body.contains(
            "<a class=\"addc\" href=\"/p/demo/latest/source/rtl/top.v?comment=1#new\" \
             title=\"Comment on line 1 in latest\">+</a>"
        ),
        "{body}"
    );
    let (viewer, _) = app("diffv", Role::Viewer);
    let (_, _, body) = get(&viewer, url).await;
    assert!(!body.contains("class=\"addc\""), "viewers cannot comment");
}

#[tokio::test]
async fn compare_shows_commit_messages_and_authors() {
    let (app, _) = app("commits", Role::Viewer);
    // One commit apart: the commit card with the full message and author.
    let (_, _, body) = get(&app, "/p/demo/compare?from=v1.0&to=latest").await;
    assert!(body.contains("class=\"card commit-card\""), "{body}");
    assert!(body.contains("<pre class=\"commit-msg\">second</pre>"));
    assert!(body.contains("title=\"test@example.org\">Test</div>"));
    assert!(body.contains("parent <a"));
    // The file diff lists only commits that changed the file.
    let (_, _, file) = get(
        &app,
        "/p/demo/compare/file?from=v1.0&to=latest&path=top.sdc",
    )
    .await;
    assert!(
        !file.contains("Commits that changed this file"),
        "top.sdc did not change"
    );
    assert!(
        !file.contains("Constraint changes"),
        "an unchanged file has no constraint changes to list"
    );
}

#[tokio::test]
async fn sdc_is_evaluated_and_linked_to_the_port() {
    let (app, store) = app("tcl", Role::Viewer);
    let (status, _, body) = get(&app, "/p/demo/latest/source/top.sdc?view=evaluated").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Evaluated (Tcl sandbox)"));
    assert!(body.contains("1 command recorded"), "{body}");
    assert!(body.contains("tr class=\"exp cmd\""));
    // Without a QSF naming the top-level entity, the only port `clk` is a
    // heuristic link, and the reference says why.
    let latest = store.latest_commit().unwrap().unwrap();
    let ident = store.identifier(&latest, "clk").unwrap();
    let from_sdc: Vec<_> = ident
        .references
        .iter()
        .filter(|r| r.location.path.as_str() == "top.sdc")
        .collect();
    assert_eq!(from_sdc.len(), 1);
    assert_eq!(
        from_sdc[0].confidence,
        lutshark_model::Confidence::Heuristic
    );
    assert!(
        from_sdc[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("no TOP_LEVEL_ENTITY known")
    );
}

#[tokio::test]
async fn search_covers_the_latest_version_of_every_project() {
    let (app, _) = app("search", Role::Viewer);
    let (status, _, body) = get(&app, "/?q=clk").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("Searching the latest version of 1 project"),
        "{body}"
    );
    // Results are grouped by project and link into it.
    assert!(body.contains("href=\"/p/demo/latest/ident/clk\""), "{body}");
    assert!(body.contains("?mark=clk&amp;at="), "{body}");

    let (status, _, body) = get(&app, "/api/v1/symbols?q=clk").await;
    assert_eq!(status, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["results"][0]["project"], "demo");
    assert_eq!(v["results"][0]["indexed"], true);
    assert_eq!(v["commit"], v["results"][0]["commit"], "one project");
    assert_ne!(v["symbols"].as_array().unwrap().len(), 0);

    let (status, _, _) = get(&app, "/api/v1/symbols?q=clk&project=nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn coverage_without_a_commit_lists_every_project() {
    let (app, _) = app("covall", Role::Auditor);
    let (status, _, body) = get(&app, "/coverage").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Latest version of every project"), "{body}");
    assert!(
        body.contains("href=\"/coverage?project=demo&amp;commit="),
        "{body}"
    );

    let (_, _, body) = get(&app, "/api/v1/coverage").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["projects"][0]["project"], "demo");
    assert!(
        v["projects"][0]["summary"]["indexed"].as_u64().unwrap() > 0,
        "{body}"
    );

    // A project names its latest version; the page says which project.
    let (status, _, body) = get(&app, "/coverage?project=demo").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<a href=\"/p/demo/"), "{body}");
    assert!(body.contains("rtl/top.v"));
}

#[test]
fn sqlite_index_survives_a_restart_and_is_redone_for_another_build() {
    let root = repos("sqlite");
    let db = std::env::temp_dir().join(format!("lutshark-browse-sqlite-{}.db", std::process::id()));
    for f in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{f}", db.display()));
    }
    let config = Config {
        repos: Some(ReposConfig {
            root,
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds: Vec::new(),
        }),
        storage: lutshark_web::StorageConfig {
            path: Some(db.clone()),
        },
        ..Config::default()
    };
    config.validate().unwrap();
    let scan = || {
        let storage = lutshark_web::open_store(&config.storage).unwrap();
        let store = storage.index.clone();
        let state = AppState::with_storage(&config, storage).unwrap();
        (state.scan_repos(config.repos.as_ref().unwrap()), store)
    };
    let (first, _) = scan();
    assert_eq!(first.indexed, 2);
    // A restart finds both commits in the database.
    let (again, store) = scan();
    assert_eq!(again.indexed, 0, "nothing indexed twice");
    let commits = store.commits().unwrap();
    assert_eq!(commits.len(), 2);

    // A commit indexed by another build is indexed again.
    let old = lutshark_model::FrontendInfo {
        name: "indexer".into(),
        version: "0.0.1+0000000".into(),
    };
    store
        .put(lutshark_model::FrontendOutput::empty(
            old.clone(),
            commits[0].clone(),
        ))
        .unwrap();
    drop(store);
    let (redo, store) = scan();
    assert_eq!(redo.indexed, 1);
    let runs = store.frontends(&commits[0]).unwrap();
    assert!(
        runs.iter()
            .any(|r| r.name == "indexer" && r.version != old.version)
    );
    assert!(runs.iter().any(|r| r.name == "tcl"), "{runs:?}");
}

#[tokio::test]
async fn images_are_shown_and_nothing_else_is_served_raw() {
    let (app, _) = app("raw", Role::Viewer);
    let (status, headers, body) = get(&app, "/p/demo/latest/raw/img/logo.png").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert!(
        body.starts_with("\u{fffd}PNG"),
        "bytes are served as they are"
    );
    let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(
        csp.contains("sandbox") && csp.contains("default-src 'none'"),
        "{csp}"
    );

    // SVG is served, but sandboxed: its script cannot run in our origin.
    let (status, headers, _) = get(&app, "/p/demo/latest/raw/img/x.svg").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );

    // A name is not enough, and other files are never served raw.
    for path in ["img/fake.png", "rtl/top.v", "README.md"] {
        let (status, _, _) = get(&app, &format!("/p/demo/latest/raw/{path}")).await;
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{path}");
    }

    // The file view shows the picture, the README shows it inline.
    let (_, headers, page) = get(&app, "/p/demo/latest/source/img/logo.png").await;
    assert!(
        page.contains("<img src=\"/p/demo/latest/raw/img/logo.png\""),
        "{page}"
    );
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("img-src 'self'")
    );
    let (_, _, dir) = get(&app, "/p/demo/latest/source/").await;
    assert!(
        dir.contains("<img src=\"/p/demo/latest/raw/img/logo.png\" alt=\"logo\""),
        "{dir}"
    );
    // The SVG file view previews it and offers the source.
    let (_, _, svg) = get(&app, "/p/demo/latest/source/img/x.svg").await;
    assert!(
        svg.contains("Preview") && svg.contains("<img src="),
        "{svg}"
    );
    let (_, _, src) = get(&app, "/p/demo/latest/source/img/x.svg?view=source").await;
    assert!(
        src.contains("&lt;script&gt;") && !src.contains("<script>"),
        "{src}"
    );
}

/// Posts a form as a page of this server would (`Sec-Fetch-Site:
/// same-origin`), or from another site.
async fn post(
    app: &Router,
    uri: &str,
    form: &[(&str, &str)],
    site: &str,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let body = form
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("sec-fetch-site", site)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The value of hidden input `name` in a page.
fn hidden(page: &str, name: &str) -> String {
    let key = format!("name=\"{name}\" value=\"");
    let start = page.find(&key).unwrap() + key.len();
    page[start..].split('"').next().unwrap().to_owned()
}

#[tokio::test]
async fn review_comments_from_first_comment_to_resolution() {
    let (app, _) = app("review", Role::Auditor);
    let file = "/p/demo/v1.0/source/rtl/top.v";
    let (_, _, page) = get(&app, file).await;
    assert!(
        page.contains("class=\"addc\" href=\"?comment=2#new\""),
        "{page}"
    );
    assert!(page.contains(">Security Evaluation Comments</a>"));
    assert!(page.contains("href=\"/p/demo/report\">Report</a>"));

    // `+` opens the form below the line, anchored to the commit shown.
    let (_, _, draft) = get(&app, &format!("{file}?comment=1-2")).await;
    assert!(draft.contains("id=\"new\""), "{draft}");
    assert!(draft.contains("class=\"cmt-new\""));
    let commit = hidden(&draft, "commit");
    assert_eq!(commit.len(), 40);

    let new = |start: &'static str, end: &'static str, body: &'static str| {
        let commit = commit.clone();
        let app = app.clone();
        async move {
            post(
                &app,
                "/p/demo/comment",
                &[
                    ("commit", &commit),
                    ("path", "rtl/top.v"),
                    ("start", start),
                    ("end", end),
                    ("body", body),
                    ("back", file),
                ],
                "same-origin",
            )
            .await
        }
    };
    let (status, headers, _) = new("1", "1", "Is clk <b>constrained</b>?").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], format!("{file}#T1"));

    // Shown below line 1, escaped, attributed.
    let (_, _, page) = get(&app, file).await;
    assert!(page.contains("id=\"T1\""));
    assert!(page.contains("Is clk &lt;b&gt;constrained&lt;/b&gt;?"));
    assert!(page.contains("<tr id=\"L1\" class=\"cmt\">"), "{page}");
    assert!(page.contains("anonymous (no login)"));

    // The line changed in `latest`: listed as outdated, not moved.
    let (_, _, latest) = get(&app, "/p/demo/latest/source/rtl/top.v").await;
    assert!(latest.contains("Outdated comments"), "{latest}");
    assert!(!latest.contains("class=\"cmt\""));

    // Lines that do not exist, cross-site posts and empty replies are refused.
    let (status, _, msg) = new("7", "9", "x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{msg}");
    let (status, _, _) = post(
        &app,
        "/review/1/reply",
        &[("body", "forged"), ("back", file)],
        "cross-site",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(&app, "/review/1/reply", &[("body", "  ")], "same-origin").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Reply, edit, resolve, delete: each is kept in the history.
    for (uri, form) in [
        ("/review/1/reply", vec![("body", "Yes, in top.sdc.")]),
        (
            "/review/1/comments/1/edit",
            vec![("body", "Is clk constrained?")],
        ),
        ("/review/1/resolve", vec![]),
        ("/review/1/comments/2/delete", vec![]),
    ] {
        let mut form = form;
        form.push(("back", file));
        let (status, headers, body) = post(&app, uri, &form, "same-origin").await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{uri}: {body}");
        assert_eq!(headers[header::LOCATION], format!("{file}#T1"));
    }
    let (_, _, page) = get(&app, file).await;
    assert!(page.contains("Resolved by anonymous (no login)"));
    assert!(page.contains("Comment deleted by"));
    assert!(page.contains("History (2 versions)"));
    assert!(page.contains("<tr id=\"L1\" class=\"cmt-done\">"));

    let (status, _, api) = get(&app, "/api/v1/comments?project=demo").await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&api).unwrap();
    let actions: Vec<&str> = v["threads"][0]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["comment", "comment", "edit", "resolve", "delete"]);
    assert_eq!(v["threads"][0]["anchor"]["commit"], commit.as_str());
    assert_eq!(
        v["threads"][0]["anchor"]["excerpt"],
        "module top(input clk);"
    );

    // The project list: resolved threads under their own tab.
    let (_, _, open) = get(&app, "/p/demo/comments").await;
    assert!(
        open.contains("Open (0)") && open.contains("Resolved (1)"),
        "{open}"
    );
    let (_, _, resolved) = get(&app, "/p/demo/comments?state=resolved").await;
    assert!(resolved.contains("id=\"T1\"") && resolved.contains("rtl/top.v"));
}

#[tokio::test]
async fn unchanged_lines_carry_a_comment_to_other_versions() {
    let (app, _) = app("carry", Role::Auditor);
    let (_, _, draft) = get(&app, "/p/demo/v1.0/source/top.sdc?comment=1").await;
    let commit = hidden(&draft, "commit");
    let (status, _, _) = post(
        &app,
        "/p/demo/comment",
        &[
            ("commit", &commit),
            ("path", "top.sdc"),
            ("start", "1"),
            ("end", "1"),
            ("body", "20 ns: matches the 50 MHz oscillator"),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    // top.sdc is the same in latest: the thread is on line 1 there too,
    // marked as coming from v1.0's commit.
    let (_, _, latest) = get(&app, "/p/demo/latest/source/top.sdc").await;
    assert!(latest.contains("id=\"T1\""), "{latest}");
    assert!(latest.contains(&format!("from {}", &commit[..7])) || latest.contains("badge carried"));
    assert!(!latest.contains("Outdated comments"));
}

#[tokio::test]
async fn only_the_author_edits_or_deletes_a_comment() {
    use lutshark_model::{CommitId, RepoPath};
    use lutshark_store::ReviewStore;
    use lutshark_store::review::Anchor;
    let (app, review) = app_with_review("author", Role::Auditor);
    let anchor = Anchor {
        project: "demo".into(),
        commit: CommitId::new("a".repeat(40)).unwrap(),
        path: RepoPath::new("top.sdc").unwrap(),
        start: 1,
        end: 1,
        excerpt: "create_clock -period 20 [get_ports clk]".into(),
    };
    let t = review
        .open_thread(&anchor, "alice's", Some("alice"), 1)
        .unwrap();
    for action in ["edit", "delete"] {
        let (status, _, body) = post(
            &app,
            &format!("/review/{t}/comments/1/{action}"),
            &[("body", "changed by someone else")],
            "same-origin",
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("Only the author"));
    }
    // Anyone with the permission may reply and resolve.
    let (status, _, _) = post(&app, &format!("/review/{t}/resolve"), &[], "same-origin").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let thread = review.thread(t).unwrap().unwrap();
    assert_eq!(thread.comments()[0].body(), "alice's");
    assert_eq!(thread.events.len(), 2);
}

#[tokio::test]
async fn viewers_neither_see_nor_write_comments() {
    use lutshark_store::ReviewStore;
    let (app, review) = app_with_review("review-viewer", Role::Viewer);
    let (_, _, page) = get(&app, "/p/demo/latest/source/top.sdc?comment=1").await;
    assert!(!page.contains("addc") && !page.contains("id=\"new\""));
    assert!(!page.contains(">Security Evaluation Comments</a>"));
    assert!(!page.contains(">Report</a>"));
    let (status, _, _) = get(&app, "/p/demo/comments").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = get(&app, "/api/v1/comments?project=demo").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(
        &app,
        "/p/demo/comment",
        &[
            ("commit", &"a".repeat(40)),
            ("path", "top.sdc"),
            ("start", "1"),
            ("end", "1"),
            ("body", "x"),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(review.threads("demo", None).unwrap(), []);
}

#[tokio::test]
async fn a_thread_becomes_a_finding_with_cc_components() {
    let (app, _) = app("finding", Role::Auditor);
    let file = "/p/demo/v1.0/source/top.sdc";
    let (_, _, draft) = get(&app, &format!("{file}?comment=1")).await;
    let commit = hidden(&draft, "commit");
    let (status, _, _) = post(
        &app,
        "/p/demo/comment",
        &[
            ("commit", &commit),
            ("path", "top.sdc"),
            ("start", "1"),
            ("end", "1"),
            ("body", "Only one clock: no domain crossing to check."),
            ("back", file),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);

    // The thread offers the form; the form lists every catalogue.
    let (_, _, page) = get(&app, file).await;
    assert!(page.contains("Mark as Common Criteria finding"), "{page}");
    let (status, _, form) = get(
        &app,
        "/review/1/finding?back=%2Fp%2Fdemo%2Fv1.0%2Fsource%2Ftop.sdc",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains("value=\"cc-3.1r5|ADV_ARC.1\""), "{form}");
    assert!(form.contains("value=\"cc-2022|ALC_TDA.1\""));

    let classify = |verdict: &'static str, components: &'static [&'static str]| {
        let app = app.clone();
        async move {
            let mut form = vec![("verdict", verdict), ("back", file)];
            form.extend(components.iter().map(|c| ("c", *c)));
            post(&app, "/review/1/finding", &form, "same-origin").await
        }
    };
    let (status, headers, body) =
        classify("pass", &["cc-3.1r5|ADV_ARC.1", "cc-2022|ALC_TDA.1"]).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    assert_eq!(headers[header::LOCATION], format!("{file}#T1"));

    let (_, _, page) = get(&app, file).await;
    assert!(page.contains("badge verdict v-pass"), "{page}");
    assert!(page.contains("<b>ADV_ARC.1</b> Security architecture description"));

    let (_, _, api) = get(&app, "/api/v1/comments?project=demo").await;
    let v: Value = serde_json::from_str(&api).unwrap();
    let finding = &v["threads"][0]["finding"];
    assert_eq!(finding["verdict"], "pass");
    assert_eq!(finding["components"][0]["catalogue"], "CC 3.1 R5");
    assert_eq!(finding["components"][0]["version"], "3.1 Revision 5");

    // Unknown components and verdicts, and the same classification again,
    // are refused.
    for (verdict, c) in [
        ("pass", "cc-3.1r5|ADV_ARC.2"),
        ("maybe", "cc-3.1r5|ADV_ARC.1"),
        ("pass", "nope|X.1"),
    ] {
        let (status, _, _) = post(
            &app,
            "/review/1/finding",
            &[("verdict", verdict), ("c", c)],
            "same-origin",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{verdict} {c}");
    }
    let (status, _, _) = classify("pass", &["cc-3.1r5|ADV_ARC.1", "cc-2022|ALC_TDA.1"]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The findings tab and its component filter.
    let (_, _, list) = get(&app, "/p/demo/comments?state=findings").await;
    assert!(
        list.contains("CC findings (1)") && list.contains("id=\"T1\""),
        "{list}"
    );
    let (_, _, only) = get(&app, "/p/demo/comments?state=findings&component=ALC_TDA.1").await;
    assert!(only.contains("id=\"T1\""));
    let (_, _, none) = get(&app, "/p/demo/comments?state=findings&component=AVA_VAN.5").await;
    assert!(!none.contains("id=\"T1\""));

    // Clearing keeps the history.
    let (status, _, _) = classify("", &[]).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, _, page) = get(&app, file).await;
    assert!(!page.contains("badge verdict v-pass"));
    assert!(page.contains("Finding history (2 changes)"), "{page}");
    assert!(page.contains("cleared: no longer a finding"));

    let (status, _, cats) = get(&app, "/criteria").await;
    assert_eq!(status, StatusCode::OK);
    assert!(cats.contains("CC:2022") && cats.contains("AVA_VAN.5"));
    let (_, _, api) = get(&app, "/api/v1/criteria").await;
    let v: Value = serde_json::from_str(&api).unwrap();
    assert_eq!(v["catalogues"][0]["key"], "cc-3.1r5");
}

#[tokio::test]
async fn viewers_cannot_classify_or_read_catalogues() {
    let (app, _) = app("finding-viewer", Role::Viewer);
    for uri in ["/criteria", "/review/1/finding", "/api/v1/criteria"] {
        let (status, _, _) = get(&app, uri).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let (status, _, _) = post(
        &app,
        "/review/1/finding",
        &[("verdict", "fail")],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn reports_quote_the_code_and_state_where_it_comes_from() {
    let (app, _) = app("report", Role::Auditor);
    let (_, _, draft) = get(&app, "/p/demo/v1.0/source/top.sdc?comment=1").await;
    let commit = hidden(&draft, "commit");
    for (path, body) in [
        ("top.sdc", "Clock is <b>constrained</b> | ok"),
        ("rtl/top.v", "Port list changes in later versions."),
    ] {
        let (status, _, _) = post(
            &app,
            "/p/demo/comment",
            &[
                ("commit", &commit),
                ("path", path),
                ("start", "1"),
                ("end", "1"),
                ("body", body),
            ],
            "same-origin",
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }
    let (status, _, _) = post(
        &app,
        "/review/1/finding",
        &[("verdict", "pass"), ("c", "cc-3.1r5|ADV_ARC.1")],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);

    // The selection form: findings by default.
    let (status, _, form) = get(&app, "/p/demo/report").await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains("value=\"1\" checked> <b>T1</b>"), "{form}");
    assert!(!form.contains("<b>T2</b>"));

    let (status, headers, md) = get(&app, "/p/demo/report?scope=all&format=md").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/markdown; charset=utf-8"
    );
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"lutshark-report-demo-")
    );
    assert!(md.starts_with("# Evaluation report: demo"), "{md}");
    assert!(md.contains("build commit"));
    assert!(md.contains("This report cites no cross-references."));
    assert!(md.contains(&format!("at commit {commit}")));
    assert!(md.contains("    1 | create_clock -period 20 [get_ports clk]"));
    assert!(
        md.contains("Clock is &lt;b&gt;constrained&lt;/b&gt; \\| ok"),
        "{md}"
    );
    assert!(md.contains("| ADV\\_ARC.1 | Security architecture description |"));
    // Items are ordered by file: rtl/top.v (T2) before top.sdc (T1).
    // top.sdc is the same in latest, rtl/top.v is not.
    let t2 = md.find("## T2: rtl/top.v").unwrap();
    let t1 = md.find("## T1: top.sdc").unwrap();
    assert!(t2 < t1);
    assert!(md[t2..t1].contains("changed or gone in"));
    assert!(md[t1..].contains("unchanged at the same lines in"));

    let (_, _, html) = get(&app, "/p/demo/report?scope=all&sel=1&t=2&format=html").await;
    assert!(html.contains("Evaluation report: demo"));
    assert!(
        html.contains("id=\"R2\"") && !html.contains("id=\"R1\""),
        "{html}"
    );
    assert!(
        html.contains("Source code</a> of this tool build"),
        "AGPL footer"
    );

    // A PDF, typeset in process.
    let (status, headers, pdf) = get(&app, "/p/demo/report?scope=all&format=pdf").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/pdf");
    let disposition = headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(
        disposition.starts_with("attachment; filename=\"lutshark-report-demo-")
            && disposition.ends_with(".pdf\""),
        "{disposition}"
    );
    assert!(pdf.starts_with("%PDF-"));

    // An empty choice never becomes an empty report.
    let (status, headers, form) = get(&app, "/p/demo/report?scope=all&sel=1&format=pdf").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert!(form.contains("No item is ticked."), "{form}");
    // Apply filters starts over with every matching item ticked.
    let (_, _, form) = get(&app, "/p/demo/report?scope=all&sel=1&apply=1").await;
    assert!(
        form.contains("value=\"1\" checked> <b>T1</b>")
            && form.contains("value=\"2\" checked> <b>T2</b>"),
        "{form}"
    );

    let (viewer, _) = crate::app("report-viewer", Role::Viewer);
    let (status, _, _) = get(&viewer, "/p/demo/report?format=md").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A browser on plain HTTP to a non-local address sends no Sec-Fetch-Site,
/// only `Origin`; with `Referrer-Policy: no-referrer` that origin is
/// `null` and every comment was refused. Pages now ask for the real origin
/// (same-origin policy), and a matching origin is accepted.
#[tokio::test]
async fn comments_work_over_plain_http_without_fetch_metadata() {
    let (app, _) = app("plain-http", Role::Auditor);
    let file = "/p/demo/v1.0/source/rtl/top.v";
    let (_, headers, draft) = get(&app, &format!("{file}?comment=1")).await;
    assert_eq!(headers["referrer-policy"], "same-origin");
    let body = format!(
        "commit={}&path=rtl%2Ftop.v&start=1&end=1&body=hello&back={}",
        hidden(&draft, "commit"),
        urlencode(file)
    );
    let send = |origin: &'static str| {
        let app = app.clone();
        let body = body.clone();
        async move {
            app.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/p/demo/comment")
                    .header(header::HOST, "192.168.1.10:8080")
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        }
    };
    assert_eq!(
        send("http://192.168.1.10:8080").await,
        StatusCode::SEE_OTHER
    );
    // `null` also comes from sandboxed frames of other sites: still refused.
    assert_eq!(send("null").await, StatusCode::FORBIDDEN);
    assert_eq!(send("http://evil.example").await, StatusCode::FORBIDDEN);
}

/// A frontend that notes whether the project was already listed while one
/// of its commits was being indexed.
struct Probe {
    catalog: Arc<lutshark_web::catalog::Catalog>,
    listed: Arc<std::sync::atomic::AtomicBool>,
}

impl lutshark_model::Frontend for Probe {
    fn info(&self) -> lutshark_model::FrontendInfo {
        lutshark_model::FrontendInfo {
            name: "probe".into(),
            version: "1".into(),
        }
    }

    fn accepts(&self, _: &lutshark_model::RepoPath) -> bool {
        true
    }

    fn index(
        &self,
        input: &lutshark_model::FrontendInput,
    ) -> Result<lutshark_model::FrontendOutput, lutshark_model::FrontendError> {
        self.listed.store(
            self.catalog.project("demo").is_some(),
            std::sync::atomic::Ordering::SeqCst,
        );
        let mut out = lutshark_model::FrontendOutput::empty(self.info(), input.commit.clone());
        for f in &input.files {
            out.coverage.record(
                f.path.clone(),
                None,
                lutshark_model::CoverageStatus::Skipped {
                    reason: "probe".into(),
                },
            );
        }
        Ok(out)
    }
}

/// After a restart every project answered "not found" until all of them
/// were indexed, minutes for a large repository. Projects are now listed
/// before their commits are indexed.
#[test]
fn projects_are_listed_while_their_commits_are_indexed() {
    let root = repos("listed-early");
    let config = Config {
        repos: Some(ReposConfig {
            root,
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds: Vec::new(),
        }),
        ..Config::default()
    };
    let store: Arc<dyn IndexStore> = Arc::new(MemoryStore::new());
    let mut state = AppState::new(&config, store).unwrap();
    let listed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    state.frontends = Arc::new(vec![Arc::new(Probe {
        catalog: state.catalog.clone(),
        listed: listed.clone(),
    })]);
    let report = state.scan_repos(config.repos.as_ref().unwrap());
    assert_eq!(report.indexed, 2);
    assert!(listed.load(std::sync::atomic::Ordering::SeqCst));
}

/// Without login nobody is attributable; the review pages and every report
/// say so.
#[tokio::test]
async fn review_pages_say_when_nobody_is_attributable() {
    let (app, _) = app("no-login", Role::Auditor);
    let (_, _, draft) = get(&app, "/p/demo/v1.0/source/top.sdc?comment=1").await;
    let (status, _, _) = post(
        &app,
        "/p/demo/comment",
        &[
            ("commit", &hidden(&draft, "commit")),
            ("path", "top.sdc"),
            ("start", "1"),
            ("end", "1"),
            ("body", "Check the clock."),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let notice = "class=\"alert note\" role=\"note\">This server runs without login";
    for page in ["/p/demo/comments", "/p/demo/report", "/review/1/finding"] {
        let (_, _, body) = get(&app, page).await;
        assert!(body.contains(notice), "{page}: {body}");
    }
    let (_, _, file) = get(&app, "/p/demo/v1.0/source/top.sdc").await;
    assert!(file.contains("Without login, comments are not attributable to a person."));
    let (_, _, md) = get(&app, "/p/demo/report?scope=all&format=md").await;
    assert!(
        md.contains("| Attribution | This server runs without login"),
        "{md}"
    );
    let (_, _, html) = get(&app, "/p/demo/report?scope=all&format=html").await;
    assert!(html.contains("<tr><th>Attribution</th>"), "{html}");
}

/// A finding carries the evaluator's rationale into the thread, the form
/// and the reports; the form puts the source-code classes first.
#[tokio::test]
async fn a_finding_records_its_rationale() {
    let (app, _) = app("rationale", Role::Auditor);
    let file = "/p/demo/v1.0/source/top.sdc";
    let (_, _, draft) = get(&app, &format!("{file}?comment=1")).await;
    let (status, _, _) = post(
        &app,
        "/p/demo/comment",
        &[
            ("commit", &hidden(&draft, "commit")),
            ("path", "top.sdc"),
            ("start", "1"),
            ("end", "1"),
            ("body", "Clock constraint."),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, _, form) = get(&app, "/review/1/finding").await;
    assert!(form.contains("<textarea name=\"rationale\""), "{form}");
    assert_eq!(form.matches(">Save finding</button>").count(), 2);
    let adv = form.find("<b>ADV_ARC</b>").unwrap();
    let others = form.find("Other assurance classes").unwrap();
    let alc = form.find("<b>ALC_CMC</b>").unwrap();
    assert!(adv < others && others < alc, "source-code classes first");
    assert!(form.contains(">CC catalogues</span>"), "sidebar link");

    let (status, _, _) = post(
        &app,
        "/review/1/finding",
        &[
            ("verdict", "fail"),
            ("c", "cc-3.1r5|ADV_ARC.1"),
            ("rationale", "JTAG stays open\r\nin production."),
        ],
        "same-origin",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, _, page) = get(&app, file).await;
    assert!(
        page.contains("<b>Rationale</b><div class=\"cbody\">JTAG stays open\nin production.</div>"),
        "{page}"
    );
    let (_, _, form) = get(&app, "/review/1/finding").await;
    assert!(form.contains(">JTAG stays open\nin production.</textarea>"));
    let (_, _, md) = get(&app, "/p/demo/report?format=md").await;
    assert!(
        md.contains("- **Rationale:**\n\n> JTAG stays open\n> in production."),
        "{md}"
    );
}

/// The comment list sorts threads by line, shows the commit as a neutral
/// fact and keeps reply boxes folded.
#[tokio::test]
async fn the_comment_list_is_sorted_and_quiet() {
    let (app, _) = app("list-order", Role::Auditor);
    let file = "/p/demo/v1.0/source/rtl/top.v";
    let (_, _, draft) = get(&app, &format!("{file}?comment=1")).await;
    let commit = hidden(&draft, "commit");
    for line in ["3", "1"] {
        let (status, _, _) = post(
            &app,
            "/p/demo/comment",
            &[
                ("commit", &commit),
                ("path", "rtl/top.v"),
                ("start", line),
                ("end", line),
                ("body", "note"),
            ],
            "same-origin",
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }
    let (_, _, list) = get(&app, "/p/demo/comments").await;
    let t2 = list.find("id=\"T2\"").unwrap();
    let t1 = list.find("id=\"T1\"").unwrap();
    assert!(t2 < t1, "line 1 (T2) before line 3 (T1)");
    assert!(list.contains("class=\"badge commit\""), "{list}");
    assert!(list.contains(
        "<details class=\"replybox\"><summary class=\"btn small\">Reply\u{2026}</summary>"
    ));
}

/// From a project page the search box searches that project's version;
/// file paths match too, in the page and in the API.
#[tokio::test]
async fn search_is_scoped_to_the_project_and_finds_files() {
    let (app, _) = app("search-scope", Role::Viewer);
    let (_, _, file) = get(&app, "/p/demo/v1.0/source/rtl/top.v").await;
    assert!(
        file.contains("<input type=\"hidden\" name=\"project\" value=\"demo\">")
            && file.contains("<input type=\"hidden\" name=\"version\" value=\"v1.0\">"),
        "{file}"
    );
    let (status, _, page) = get(&app, "/?q=top.sdc&project=demo&version=v1.0").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Searched demo"), "{page}");
    assert!(page.contains("Search all projects</a>"));
    assert!(
        page.contains("href=\"/p/demo/v1.0/source/top.sdc\">top.sdc</a>"),
        "{page}"
    );
    let (_, _, api) = get(&app, "/api/v1/symbols?q=TOP.SDC").await;
    let v: Value = serde_json::from_str(&api).unwrap();
    assert_eq!(v["results"][0]["files"][0], "top.sdc", "{api}");
}
