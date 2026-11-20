// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! One test suite for every [`IndexStore`] implementation: both stores
//! must answer every query identically.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use lutshark_model::{
    CommitId, Confidence, CoverageStatus, FrontendInfo, FrontendOutput, Language, Location,
    Position, Reference, ReferenceKind, ReferenceTarget, RepoPath, Symbol, SymbolId, SymbolKind,
};

use crate::{IndexStore, MemoryStore, SqliteStore, StoreError};

/// A directory under the system temporary directory, removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lutshark-store-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(crate) fn db(&self) -> PathBuf {
        self.0.join("index.sqlite3")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A store under test; `store` is dropped before its directory.
pub(crate) struct Fixture {
    pub(crate) store: Box<dyn IndexStore>,
    _dir: Option<TempDir>,
}

fn memory() -> Fixture {
    Fixture {
        store: Box::new(MemoryStore::new()),
        _dir: None,
    }
}

fn sqlite() -> Fixture {
    let dir = TempDir::new();
    Fixture {
        store: Box::new(SqliteStore::open(&dir.db()).unwrap()),
        _dir: Some(dir),
    }
}

pub(crate) fn commit(n: u8) -> CommitId {
    CommitId::new(format!("{n:040x}")).unwrap()
}

fn info(name: &str) -> FrontendInfo {
    FrontendInfo {
        name: name.into(),
        version: "1".into(),
    }
}

fn loc(path: &str, line: u32) -> Location {
    Location::new(
        RepoPath::new(path).unwrap(),
        Position::new(line, 1).unwrap(),
    )
}

fn sym(fe: &FrontendInfo, c: &CommitId, id: &str, name: &str) -> Symbol {
    Symbol {
        id: SymbolId::new(id).unwrap(),
        name: name.into(),
        kind: SymbolKind::Port,
        language: Language::Verilog,
        location: loc("rtl/top.v", 1),
        parent: None,
        provenance: fe.provenance(c),
    }
}

fn reference(fe: &FrontendInfo, c: &CommitId, line: u32, target: ReferenceTarget) -> Reference {
    let confidence = match target {
        ReferenceTarget::Symbol { .. } => Confidence::Exact,
        ReferenceTarget::Unresolved { .. } => Confidence::Unresolved,
    };
    Reference {
        kind: ReferenceKind::Constraint,
        location: loc("top.sdc", line),
        target,
        confidence,
        detail: Some(format!("line {line}")),
        provenance: fe.provenance(c),
    }
}

pub(crate) fn output(fe: &str, c: &CommitId) -> FrontendOutput {
    let fe = info(fe);
    let mut o = FrontendOutput::empty(fe.clone(), c.clone());
    o.symbols.push(sym(&fe, c, "p:clk", "clk"));
    o.symbols.push(sym(&fe, c, "p:clk_en", "CLK_EN"));
    o.symbols.push(sym(&fe, c, "p:rst", "rst"));
    o.symbols.push(sym(&fe, c, "v:ext", "\\Ext_Name"));
    // A span with an end position survives the round trip.
    let mut spanned = sym(&fe, c, "m:top", "top");
    spanned.kind = SymbolKind::Module;
    spanned.location.end = Some(Position::new(40, 10).unwrap());
    o.symbols.push(spanned);
    let clk = || ReferenceTarget::Symbol {
        id: SymbolId::new("p:clk").unwrap(),
    };
    o.references.push(reference(&fe, c, 9, clk()));
    o.references.push(reference(&fe, c, 3, clk()));
    o.references.push(reference(
        &fe,
        c,
        5,
        ReferenceTarget::Unresolved { name: "*q*".into() },
    ));
    o.references.push(reference(
        &fe,
        c,
        7,
        ReferenceTarget::Unresolved {
            name: "EXT_name".into(),
        },
    ));
    o.coverage.record(
        RepoPath::new("rtl/top.v").unwrap(),
        Some(Language::Verilog),
        CoverageStatus::Indexed,
    );
    o.coverage.record(
        RepoPath::new("top.sdc").unwrap(),
        Some(Language::Sdc),
        CoverageStatus::Partial {
            reason: "unknown command `foo`".into(),
        },
    );
    o
}

fn unknown_commit_is_an_error(f: &Fixture) {
    let s = &f.store;
    assert!(matches!(
        s.search_symbols(&commit(1), "", 10),
        Err(StoreError::UnknownCommit(_))
    ));
    assert!(matches!(
        s.frontends(&commit(1)),
        Err(StoreError::UnknownCommit(_))
    ));
    assert_eq!(s.latest_commit().unwrap(), None);
    s.forget(&commit(1)).unwrap();
}

fn search_is_case_insensitive_sorted_and_limited(f: &Fixture) {
    let s = &f.store;
    let c = commit(1);
    s.put(output("fe", &c)).unwrap();
    let names: Vec<_> = s
        .search_symbols(&c, "clk", 10)
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["CLK_EN", "clk"]);
    assert_eq!(s.search_symbols(&c, "", 2).unwrap().len(), 2);
    // Characters with a meaning in SQL patterns are plain text.
    assert_eq!(s.search_symbols(&c, "%", 10).unwrap(), []);
    assert_eq!(s.search_symbols(&c, "_", 10).unwrap().len(), 2);
}

fn references_are_sorted_by_location(f: &Fixture) {
    let s = &f.store;
    let c = commit(1);
    s.put(output("fe", &c)).unwrap();
    let refs = s
        .references_to(&c, &SymbolId::new("p:clk").unwrap())
        .unwrap();
    let lines: Vec<_> = refs.iter().map(|r| r.location.start.line()).collect();
    assert_eq!(lines, [3, 9]);
    assert_eq!(s.unresolved(&c).unwrap().len(), 2);
    let clk = s.symbol(&c, &SymbolId::new("p:clk").unwrap()).unwrap();
    assert_eq!(clk.map(|s| s.name).as_deref(), Some("clk"));
    assert_eq!(
        s.symbol(&c, &SymbolId::new("p:none").unwrap()).unwrap(),
        None
    );
}

fn snapshots_are_separated_by_commit_and_replaced_per_frontend(f: &Fixture) {
    let s = &f.store;
    let (c1, c2) = (commit(1), commit(2));
    s.put(output("a", &c1)).unwrap();
    s.put(output("b", &c1)).unwrap();
    s.put(output("a", &c2)).unwrap();
    s.put(output("a", &c1)).unwrap();
    assert_eq!(s.commits().unwrap(), [c1.clone(), c2.clone()]);
    assert_eq!(s.latest_commit().unwrap(), Some(c2.clone()));
    assert_eq!(s.coverage(&c1).unwrap().entries.len(), 4);
    assert_eq!(s.coverage(&c2).unwrap().entries.len(), 2);
    let names: Vec<_> = s
        .frontends(&c1)
        .unwrap()
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["a", "b"]);
}

fn identifier_lookup_is_case_insensitive(f: &Fixture) {
    let s = &f.store;
    let c = commit(1);
    s.put(output("fe", &c)).unwrap();
    let clk = s.identifier(&c, "CLK").unwrap();
    assert_eq!(clk.definitions.len(), 1);
    assert_eq!(clk.references.len(), 2);
    let q = s.identifier(&c, "*q*").unwrap();
    assert_eq!(q.definitions.len(), 0);
    assert_eq!(q.references.len(), 1, "unresolved by name");
    // VHDL extended identifiers: the leading backslash does not count.
    let ext = s.identifier(&c, "ext_name").unwrap();
    assert_eq!(ext.definitions.len(), 1);
    assert_eq!(ext.references.len(), 1);
}

fn inconsistent_output_is_refused(f: &Fixture) {
    let s = &f.store;
    let c = commit(1);
    let mut o = output("fe", &c);
    o.references[2].confidence = Confidence::Heuristic;
    assert!(matches!(s.put(o), Err(StoreError::Inconsistent(_))));
    assert_eq!(s.commits().unwrap(), []);
}

fn forget_removes_a_commit_completely(f: &Fixture) {
    let s = &f.store;
    let (c1, c2) = (commit(1), commit(2));
    s.put(output("a", &c1)).unwrap();
    s.put(output("a", &c2)).unwrap();
    s.forget(&c1).unwrap();
    assert_eq!(s.commits().unwrap(), std::slice::from_ref(&c2));
    assert!(matches!(s.coverage(&c1), Err(StoreError::UnknownCommit(_))));
    // Stored again, it counts as new.
    s.put(output("a", &c1)).unwrap();
    assert_eq!(s.commits().unwrap(), [c2, c1]);
}

macro_rules! suite {
    ($store:ident) => {
        mod $store {
            #[test]
            fn unknown_commit_is_an_error() {
                super::unknown_commit_is_an_error(&super::$store());
            }
            #[test]
            fn search_is_case_insensitive_sorted_and_limited() {
                super::search_is_case_insensitive_sorted_and_limited(&super::$store());
            }
            #[test]
            fn references_are_sorted_by_location() {
                super::references_are_sorted_by_location(&super::$store());
            }
            #[test]
            fn snapshots_are_separated_by_commit_and_replaced_per_frontend() {
                super::snapshots_are_separated_by_commit_and_replaced_per_frontend(
                    &super::$store(),
                );
            }
            #[test]
            fn identifier_lookup_is_case_insensitive() {
                super::identifier_lookup_is_case_insensitive(&super::$store());
            }
            #[test]
            fn inconsistent_output_is_refused() {
                super::inconsistent_output_is_refused(&super::$store());
            }
            #[test]
            fn forget_removes_a_commit_completely() {
                super::forget_removes_a_commit_completely(&super::$store());
            }
        }
    };
}

suite!(memory);
suite!(sqlite);

#[test]
fn both_stores_answer_identically() {
    let (m, q) = (memory(), sqlite());
    let (c1, c2) = (commit(1), commit(2));
    for f in [&m, &q] {
        f.store.put(output("b", &c1)).unwrap();
        f.store.put(output("a", &c1)).unwrap();
        f.store.put(output("a", &c2)).unwrap();
    }
    let (m, q) = (&m.store, &q.store);
    assert_eq!(m.commits().unwrap(), q.commits().unwrap());
    assert_eq!(m.frontends(&c1).unwrap(), q.frontends(&c1).unwrap());
    for needle in ["", "clk", "EXT", "x"] {
        assert_eq!(
            m.search_symbols(&c1, needle, 100).unwrap(),
            q.search_symbols(&c1, needle, 100).unwrap(),
            "{needle}"
        );
    }
    for name in ["clk", "ext_name", "*q*", "nothing"] {
        assert_eq!(
            m.identifier(&c1, name).unwrap(),
            q.identifier(&c1, name).unwrap(),
            "{name}"
        );
    }
    let id = SymbolId::new("p:clk").unwrap();
    assert_eq!(
        m.references_to(&c1, &id).unwrap(),
        q.references_to(&c1, &id).unwrap()
    );
    assert_eq!(m.symbol(&c1, &id).unwrap(), q.symbol(&c1, &id).unwrap());
    assert_eq!(m.unresolved(&c1).unwrap(), q.unresolved(&c1).unwrap());
    assert_eq!(m.coverage(&c1).unwrap(), q.coverage(&c1).unwrap());
}

#[test]
fn sqlite_keeps_the_index_across_reopening() {
    let dir = TempDir::new();
    let c = commit(7);
    {
        let s = SqliteStore::open(&dir.db()).unwrap();
        s.put(output("fe", &c)).unwrap();
    }
    let s = SqliteStore::open(&dir.db()).unwrap();
    assert_eq!(s.commits().unwrap(), std::slice::from_ref(&c));
    assert_eq!(s.identifier(&c, "clk").unwrap().references.len(), 2);
    assert_eq!(s.schema_version().unwrap(), crate::SCHEMA_VERSION);
}

#[test]
fn sqlite_refuses_a_newer_schema_and_leaves_it_alone() {
    let dir = TempDir::new();
    drop(SqliteStore::open(&dir.db()).unwrap());
    {
        let conn = rusqlite::Connection::open(dir.db()).unwrap();
        conn.pragma_update(None, "user_version", crate::SCHEMA_VERSION + 1)
            .unwrap();
    }
    let err = SqliteStore::open(&dir.db()).unwrap_err();
    assert!(
        matches!(err, StoreError::SchemaTooNew { found, supported }
            if found == crate::SCHEMA_VERSION + 1 && supported == crate::SCHEMA_VERSION),
        "{err}"
    );
    let conn = rusqlite::Connection::open(dir.db()).unwrap();
    let v: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(v, crate::SCHEMA_VERSION + 1);
}

#[test]
fn sqlite_rejects_a_file_that_is_not_a_database() {
    let dir = TempDir::new();
    std::fs::write(dir.db(), b"not a database, just text that is long enough").unwrap();
    assert!(matches!(
        SqliteStore::open(&dir.db()),
        Err(StoreError::Database(_))
    ));
}

#[cfg(unix)]
#[test]
fn sqlite_creates_the_file_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    drop(SqliteStore::open(&dir.db()).unwrap());
    let mode = std::fs::metadata(dir.db()).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}
