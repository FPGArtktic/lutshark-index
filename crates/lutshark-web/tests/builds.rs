// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Builds without a Quartus project: Makefile file lists and builds
//! declared in the configuration (ADR-0016).

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;

use gix::objs::tree::{Entry, EntryKind as K};
use lutshark_auth::AuthConfig;
use lutshark_build::{Build, BuildFiles};
use lutshark_model::{CommitId, CoverageStatus, ReferenceTarget, SymbolKind};
use lutshark_store::{IndexStore, MemoryStore};
use lutshark_web::catalog::ReposConfig;
use lutshark_web::{AppState, Config};

fn sig() -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "Test".into(),
        email: "test@example.org".into(),
        time: "1700000000 +0000",
    }
}

/// One tree entry to write: path, kind and content (a link's target).
type Item<'a> = (&'a str, K, &'a [u8]);

/// A nested tree from its items.
fn write_tree(repo: &gix::Repository, files: &[Item<'_>]) -> gix::ObjectId {
    let mut here: Vec<Entry> = Vec::new();
    let mut dirs: std::collections::BTreeMap<&str, Vec<Item<'_>>> =
        std::collections::BTreeMap::new();
    for (path, kind, content) in files {
        if let Some((dir, rest)) = path.split_once('/') {
            dirs.entry(dir).or_default().push((rest, *kind, content));
        } else {
            let oid = repo.write_blob(content).unwrap().detach();
            here.push(Entry {
                mode: (*kind).into(),
                filename: (*path).into(),
                oid,
            });
        }
    }
    for (dir, inner) in dirs {
        let oid = write_tree(repo, &inner);
        here.push(Entry {
            mode: K::Tree.into(),
            filename: dir.into(),
            oid,
        });
    }
    here.sort();
    repo.write_object(gix::objs::Tree { entries: here })
        .unwrap()
        .detach()
}

fn repo(root: &std::path::Path, name: &str, files: &[Item<'_>]) -> CommitId {
    let r = gix::init_bare(root.join(format!("{name}.git"))).unwrap();
    let tree = write_tree(&r, files);
    let c = r
        .commit_as(
            sig(),
            sig(),
            "refs/heads/main",
            "c",
            tree,
            Vec::<gix::ObjectId>::new(),
        )
        .unwrap()
        .detach();
    CommitId::new(c.to_hex().to_string()).unwrap()
}

fn index(tag: &str, builds: Vec<Build>) -> (Arc<dyn IndexStore>, CommitId, CommitId) {
    let root: PathBuf =
        std::env::temp_dir().join(format!("lutshark-builds-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let eth = repo(
        &root,
        "eth",
        &[
            ("rtl/mac.v", K::Blob, b"module mac(input a); endmodule\n"),
            (
                "example/b1/fpga/rtl/fpga_core.v",
                K::Blob,
                b"module fpga_core(input x);\n  mac u(.a(x));\nendmodule\n",
            ),
            ("example/b1/fpga/lib/eth", K::Link, b"../../../../"),
            (
                "example/b1/fpga/fpga/Makefile",
                K::Blob,
                b"FPGA_TOP = fpga\nSYN_FILES = rtl/fpga_core.v\nSYN_FILES += lib/eth/rtl/mac.v\n\
                  SYN_FILES += $(shell cat files.txt)\n",
            ),
        ],
    );
    let setups = repo(
        &root,
        "setups",
        &[
            (
                "core/pkg.vhd",
                K::Blob,
                b"package board_pkg is\n  constant LEDS : natural := 8;\nend package;\n",
            ),
            (
                "boards/x/top.vhd",
                K::Blob,
                b"library neorv32;\nuse neorv32.board_pkg.all;\n\
                  entity x_top is port (led : out bit_vector(LEDS - 1 downto 0)); end;\n\
                  architecture a of x_top is begin led <= (others => '0'); end;\n",
            ),
        ],
    );
    let config = Config {
        auth: AuthConfig::default(),
        repos: Some(ReposConfig {
            root,
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds,
        }),
        ..Config::default()
    };
    config.validate().unwrap();
    let store: Arc<dyn IndexStore> = Arc::new(MemoryStore::new());
    let state = AppState::new(&config, store.clone()).unwrap();
    let report = state.scan_repos(config.repos.as_ref().unwrap());
    assert_eq!(report.indexed, 2);
    (store, eth, setups)
}

fn x_build() -> Build {
    Build {
        project: "setups".to_owned(),
        name: "board x".to_owned(),
        top: Some("x_top".to_owned()),
        files: vec![
            BuildFiles {
                library: Some("neorv32".to_owned()),
                paths: vec!["core/*.vhd".to_owned()],
                exclude: Vec::new(),
            },
            BuildFiles {
                library: None,
                paths: vec!["boards/x/top.vhd".to_owned()],
                exclude: Vec::new(),
            },
        ],
        include_dirs: Vec::new(),
        defines: Vec::new(),
    }
}

#[test]
fn a_makefile_file_list_is_read_through_links_and_reported() {
    let (store, eth, _) = index("make", Vec::new());
    let entry = store
        .coverage(&eth)
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.path.as_str() == "example/b1/fpga/fpga/Makefile")
        .unwrap();
    let CoverageStatus::Partial { reason } = &entry.status else {
        panic!("{entry:?}");
    };
    assert!(
        reason.contains("2 Verilog files from SYN_FILES (paths relative to example/b1/fpga)"),
        "{reason}"
    );
    assert!(reason.contains("1 word with make functions"), "{reason}");
}

#[test]
fn a_declared_build_maps_files_into_its_libraries() {
    let leds_used_in_board = |store: &Arc<dyn IndexStore>, c: &CommitId| {
        let ident = store.identifier(c, "LEDS").unwrap();
        let decl = ident
            .definitions
            .iter()
            .find(|s| s.kind == SymbolKind::Parameter)
            .unwrap();
        ident.references.iter().any(|r| {
            r.location.path.as_str() == "boards/x/top.vhd"
                && matches!(&r.target, ReferenceTarget::Symbol { id } if *id == decl.id)
        })
    };
    let (store, _, setups) = index("none", Vec::new());
    assert!(
        !leds_used_in_board(&store, &setups),
        "without the build, library neorv32 is unknown"
    );
    let (store, _, setups) = index("declared", vec![x_build()]);
    assert!(leds_used_in_board(&store, &setups));
}

#[test]
fn bad_build_patterns_are_refused() {
    let mut b = x_build();
    b.files[0].paths = vec!["../outside/*.vhd".to_owned()];
    let config = Config {
        repos: Some(ReposConfig {
            root: std::env::temp_dir(),
            scan_interval_secs: 60,
            max_file_bytes: 1 << 20,
            max_versions: 50,
            builds: vec![b],
        }),
        ..Config::default()
    };
    assert!(config.validate().is_err());
}
