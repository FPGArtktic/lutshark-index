// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Git submodules mounted from other projects (ADR-0015).

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use gix::objs::tree::{Entry, EntryKind as K};
use http_body_util::BodyExt;
use lutshark_auth::{AuthConfig, Role};
use lutshark_model::{ReferenceTarget, SymbolKind};
use lutshark_store::{IndexStore, MemoryStore};
use lutshark_web::catalog::ReposConfig;
use lutshark_web::{AppState, Config, router};
use tower::ServiceExt;

fn sig() -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "Test".into(),
        email: "test@example.org".into(),
        time: "1700000000 +0000",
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

fn commit(repo: &gix::Repository, tree: gix::ObjectId) -> gix::ObjectId {
    repo.commit_as(
        sig(),
        sig(),
        "refs/heads/main",
        "c",
        tree,
        Vec::<gix::ObjectId>::new(),
    )
    .unwrap()
    .detach()
}

/// `lib`: a VHDL entity; `board`: a top that instantiates it, with `lib`
/// as submodule `ext/lib` and a submodule `ext/gone` whose commit no
/// project has.
fn repos(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lutshark-sub-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let lib = gix::init_bare(root.join("lib.git")).unwrap();
    let core = lib
        .write_blob(
            b"entity core is port (x : in bit); end;\narchitecture a of core is begin end;\n",
        )
        .unwrap()
        .detach();
    let lib_commit = commit(&lib, tree(&lib, vec![("core.vhd", K::Blob, core)]));

    let board = gix::init_bare(root.join("board.git")).unwrap();
    let top = board
        .write_blob(
            b"entity top is port (b : in bit); end;\narchitecture a of top is\nbegin\n  \
              u : entity work.core port map (x => b);\nend;\n",
        )
        .unwrap()
        .detach();
    let modules = board
        .write_blob(
            b"[submodule \"lib\"]\n\tpath = ext/lib\n\turl = https://example.org/lib.git\n\
              [submodule \"gone\"]\n\tpath = ext/gone\n\turl = https://example.org/gone.git\n",
        )
        .unwrap()
        .detach();
    let gone = gix::ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
    let ext = tree(
        &board,
        vec![("lib", K::Commit, lib_commit), ("gone", K::Commit, gone)],
    );
    let rtl = tree(&board, vec![("top.vhd", K::Blob, top)]);
    let t = tree(
        &board,
        vec![
            (".gitmodules", K::Blob, modules),
            ("ext", K::Tree, ext),
            ("rtl", K::Tree, rtl),
        ],
    );
    commit(&board, t);
    root
}

fn app(tag: &str) -> (Router, Arc<dyn IndexStore>) {
    let config = Config {
        auth: AuthConfig {
            anonymous_role: Role::Auditor,
            ..AuthConfig::default()
        },
        repos: Some(ReposConfig {
            root: repos(tag),
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds: Vec::new(),
        }),
        ..Config::default()
    };
    config.validate().unwrap();
    let store: Arc<dyn IndexStore> = Arc::new(MemoryStore::new());
    let state = AppState::new(&config, store.clone()).unwrap();
    let report = state.scan_repos(config.repos.as_ref().unwrap());
    assert_eq!(report.indexed, 2);
    (router(state), store)
}

async fn get(app: &Router, uri: &str) -> (StatusCode, String) {
    let res = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn a_submodule_a_project_has_is_indexed_and_browsable() {
    let (app, store) = app("found");
    let (_, root) = get(&app, "/p/board/latest/source/").await;
    let commit = root
        .split("Commit <code>")
        .nth(1)
        .and_then(|s| s.split('<').next())
        .unwrap()
        .to_owned();
    let commit = lutshark_model::CommitId::new(commit).unwrap();

    // The instance in the board links to the entity in the submodule.
    let ident = store.identifier(&commit, "core").unwrap();
    let decl = ident
        .definitions
        .iter()
        .find(|s| s.kind == SymbolKind::Entity)
        .unwrap();
    assert_eq!(decl.location.path.as_str(), "ext/lib/core.vhd");
    assert!(ident.references.iter().any(|r| {
        r.location.path.as_str() == "rtl/top.vhd"
            && matches!(&r.target, ReferenceTarget::Symbol { id } if *id == decl.id)
    }));

    // Browsing goes through the mount, and says where the files come from.
    let (status, file) = get(&app, "/p/board/latest/source/ext/lib/core.vhd").await;
    assert_eq!(status, StatusCode::OK);
    assert!(file.contains("entity"), "{file}");
    let (_, dir) = get(&app, "/p/board/latest/source/ext/lib").await;
    assert!(
        dir.contains("Git submodule: these files come from project"),
        "{dir}"
    );
    assert!(dir.contains("href=\"/p/lib/"), "{dir}");
    let (_, ext) = get(&app, "/p/board/latest/source/ext").await;
    assert!(
        ext.contains("href=\"/p/board/latest/source/ext/lib\""),
        "{ext}"
    );
}

#[tokio::test]
async fn a_submodule_no_project_has_is_reported() {
    let (app, store) = app("gone");
    let (status, page) = get(&app, "/p/board/latest/source/ext/gone").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        page.contains("git submodule https://example.org/gone.git"),
        "{page}"
    );
    assert!(page.contains("1111111111"), "{page}");
    let commits = store.commits().unwrap();
    let mut found = false;
    for c in commits {
        for e in store.coverage(&c).unwrap().entries {
            if e.path.as_str() == "ext/gone" {
                let reason = e.status.reason().unwrap_or("").to_owned();
                assert!(reason.contains("no project"), "{reason}");
                found = true;
            }
        }
    }
    assert!(found, "the missing submodule is in the coverage report");
}
