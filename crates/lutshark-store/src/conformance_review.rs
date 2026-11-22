// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! One test suite for every [`ReviewStore`] implementation.

use lutshark_model::RepoPath;

use crate::conformance::{TempDir, commit, output};
use crate::review::{Action, Anchor, ComponentRef, EventId, ReviewStore, ThreadId, Verdict};
use crate::{IndexStore, MemoryStore, SqliteStore, StoreError};

/// A store under test; `store` is dropped before its directory.
struct Fixture {
    store: Box<dyn ReviewStore>,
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

fn anchor(project: &str, path: &str, start: u32) -> Anchor {
    Anchor {
        project: project.into(),
        commit: commit(1),
        path: RepoPath::new(path).unwrap(),
        start,
        end: start + 1,
        excerpt: "assign a = b;\nassign c = d;".into(),
    }
}

fn comment(body: &str) -> Action {
    Action::Comment { body: body.into() }
}

fn a_thread_keeps_its_whole_history(f: &Fixture) {
    let s = &f.store;
    let t = s
        .open_thread(&anchor("p", "rtl/top.v", 3), "first", Some("ann"), 100)
        .unwrap();
    let reply = s.append(t, &comment("reply"), None, 110).unwrap();
    s.append(
        t,
        &Action::Edit {
            comment: reply,
            body: "reply, fixed".into(),
        },
        None,
        120,
    )
    .unwrap();
    s.append(t, &Action::Resolve, Some("bob"), 130).unwrap();
    s.append(t, &Action::Reopen, Some("ann"), 140).unwrap();
    s.append(t, &Action::Delete { comment: reply }, None, 150)
        .unwrap();

    let got = s.thread(t).unwrap().unwrap();
    assert_eq!(got.anchor, anchor("p", "rtl/top.v", 3));
    let names: Vec<&str> = got.events.iter().map(|e| e.action.name()).collect();
    assert_eq!(
        names,
        ["comment", "comment", "edit", "resolve", "reopen", "delete"]
    );
    assert!(got.events.windows(2).all(|w| w[0].id < w[1].id));
    let comments = got.comments();
    assert_eq!(comments[0].author.as_deref(), Some("ann"));
    assert_eq!(comments[1].author, None);
    assert_eq!(comments[1].revisions.len(), 2);
    assert!(comments[1].deleted.is_some());
    assert_eq!(got.resolution(), None);
    assert_eq!(s.thread(ThreadId(999)).unwrap(), None);
}

fn invalid_actions_are_refused_and_not_stored(f: &Fixture) {
    let s = &f.store;
    let t = s
        .open_thread(&anchor("p", "a.v", 1), "x", Some("ann"), 1)
        .unwrap();
    let before = s.thread(t).unwrap();
    for a in [
        comment(" "),
        Action::Reopen,
        Action::Delete {
            comment: EventId(12345),
        },
    ] {
        assert!(
            matches!(s.append(t, &a, None, 2), Err(StoreError::Rejected(_))),
            "{a:?}"
        );
    }
    assert_eq!(s.thread(t).unwrap(), before);
    assert!(matches!(
        s.append(ThreadId(77), &Action::Resolve, None, 2),
        Err(StoreError::NoSuchThread(ThreadId(77)))
    ));
    let mut bad = anchor("p", "a.v", 4);
    bad.end = 2;
    assert!(matches!(
        s.open_thread(&bad, "x", None, 3),
        Err(StoreError::Rejected(_))
    ));
    assert!(matches!(
        s.open_thread(&anchor("p", "a.v", 4), "", None, 3),
        Err(StoreError::Rejected(_))
    ));
    assert_eq!(s.threads("p", None).unwrap().len(), 1);
}

fn threads_are_selected_by_project_and_file(f: &Fixture) {
    let store = &f.store;
    let s = store;
    let first = s.open_thread(&anchor("p", "a.v", 1), "1", None, 1).unwrap();
    let second = s.open_thread(&anchor("p", "b.v", 1), "2", None, 2).unwrap();
    let third = s.open_thread(&anchor("p", "a.v", 9), "3", None, 3).unwrap();
    s.open_thread(&anchor("q", "a.v", 1), "4", None, 4).unwrap();
    let ids = |path: Option<&str>| -> Vec<ThreadId> {
        let file = path.map(|p| RepoPath::new(p).unwrap());
        store
            .threads("p", file.as_ref())
            .unwrap()
            .iter()
            .map(|t| t.id)
            .collect()
    };
    assert_eq!(ids(None), [first, second, third]);
    assert_eq!(ids(Some("a.v")), [first, third]);
    assert_eq!(ids(Some("none.v")), Vec::<ThreadId>::new());
}

fn component(id: &str) -> ComponentRef {
    ComponentRef {
        catalogue: "CC 3.1 R5".into(),
        version: "3.1 Revision 5".into(),
        id: id.into(),
        title: "Security architecture description".into(),
    }
}

fn a_thread_becomes_a_finding_and_back(f: &Fixture) {
    let s = &f.store;
    let t = s
        .open_thread(&anchor("p", "a.v", 1), "debug port open", Some("ann"), 1)
        .unwrap();
    let tag = Action::Classify {
        verdict: Some(Verdict::Fail),
        components: vec![component("ADV_ARC.1"), component("ADV_IMP.1")],
        rationale: "JTAG stays enabled in the production bitstream.".into(),
    };
    s.append(t, &tag, Some("ann"), 2).unwrap();
    assert!(matches!(
        s.append(t, &tag, Some("ann"), 3),
        Err(StoreError::Rejected(_))
    ));
    let got = s.thread(t).unwrap().unwrap();
    let finding = got.finding().unwrap();
    assert_eq!(finding.verdict, Some(Verdict::Fail));
    assert_eq!(finding.components[1].id, "ADV_IMP.1");
    assert_eq!(
        finding.rationale,
        "JTAG stays enabled in the production bitstream."
    );
    // A new rationale alone is a new classification.
    s.append(
        t,
        &Action::Classify {
            verdict: Some(Verdict::Fail),
            components: vec![component("ADV_ARC.1"), component("ADV_IMP.1")],
            rationale: "JTAG and the debug UART stay enabled.".into(),
        },
        Some("ann"),
        3,
    )
    .unwrap();
    assert_eq!(
        s.thread(t).unwrap().unwrap().finding().unwrap().rationale,
        "JTAG and the debug UART stay enabled."
    );
    s.append(
        t,
        &Action::Classify {
            verdict: None,
            components: vec![],
            rationale: String::new(),
        },
        Some("bob"),
        4,
    )
    .unwrap();
    let got = s.thread(t).unwrap().unwrap();
    assert_eq!(got.finding(), None);
    assert_eq!(
        got.events.len(),
        4,
        "the history keeps every classification"
    );
}

macro_rules! suite {
    ($store:ident) => {
        mod $store {
            #[test]
            fn a_thread_keeps_its_whole_history() {
                super::a_thread_keeps_its_whole_history(&super::$store());
            }
            #[test]
            fn invalid_actions_are_refused_and_not_stored() {
                super::invalid_actions_are_refused_and_not_stored(&super::$store());
            }
            #[test]
            fn a_thread_becomes_a_finding_and_back() {
                super::a_thread_becomes_a_finding_and_back(&super::$store());
            }
            #[test]
            fn threads_are_selected_by_project_and_file() {
                super::threads_are_selected_by_project_and_file(&super::$store());
            }
        }
    };
}

suite!(memory);
suite!(sqlite);

#[test]
fn both_stores_answer_identically() {
    let (m, q) = (memory(), sqlite());
    for f in [&m, &q] {
        a_thread_keeps_its_whole_history(f);
        a_thread_becomes_a_finding_and_back(f);
    }
    assert_eq!(
        m.store.threads("p", None).unwrap(),
        q.store.threads("p", None).unwrap()
    );
}

#[test]
fn sqlite_keeps_review_data_across_reopening_and_forgetting() {
    let dir = TempDir::new();
    let t = {
        let s = SqliteStore::open(&dir.db()).unwrap();
        s.put(output("fe", &commit(1))).unwrap();
        let t = s
            .open_thread(&anchor("p", "a.v", 1), "keep me", Some("ann"), 5)
            .unwrap();
        // Forgetting the index of the commit leaves the comment alone.
        s.forget(&commit(1)).unwrap();
        t
    };
    let s = SqliteStore::open(&dir.db()).unwrap();
    let got = s.thread(t).unwrap().unwrap();
    assert_eq!(got.comments()[0].body(), "keep me");
}

#[test]
fn sqlite_refuses_to_change_or_delete_review_rows() {
    let dir = TempDir::new();
    {
        let s = SqliteStore::open(&dir.db()).unwrap();
        s.open_thread(&anchor("p", "a.v", 1), "original", Some("ann"), 5)
            .unwrap();
    }
    let conn = rusqlite::Connection::open(dir.db()).unwrap();
    for sql in [
        "UPDATE review_event SET body = 'forged'",
        "DELETE FROM review_event",
        "UPDATE review_thread SET line_start = 2",
        "DELETE FROM review_thread",
    ] {
        let err = conn.execute(sql, []).unwrap_err().to_string();
        assert!(err.contains("append-only"), "{sql}: {err}");
    }
}

#[test]
fn sqlite_migrates_a_version_1_database() {
    let dir = TempDir::new();
    {
        let conn = rusqlite::Connection::open(dir.db()).unwrap();
        conn.execute_batch(include_str!("sqlite/0001_index.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
    }
    let s = SqliteStore::open(&dir.db()).unwrap();
    assert_eq!(s.schema_version().unwrap(), crate::SCHEMA_VERSION);
    s.open_thread(&anchor("p", "a.v", 1), "x", None, 1).unwrap();
}

#[test]
fn sqlite_migrates_version_2_review_data_to_findings() {
    let dir = TempDir::new();
    {
        let conn = rusqlite::Connection::open(dir.db()).unwrap();
        conn.execute_batch(include_str!("sqlite/0001_index.sql"))
            .unwrap();
        conn.execute_batch(include_str!("sqlite/0002_review.sql"))
            .unwrap();
        conn.execute_batch(
            "INSERT INTO review_thread VALUES (1, 'p', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'a.v', 1, 1, 'x');
             INSERT INTO review_event VALUES (1, 1, 10, 'ann', 'comment', NULL, 'first');
             INSERT INTO review_event VALUES (2, 1, 20, NULL, 'edit', 1, 'second');
             INSERT INTO review_event VALUES (3, 1, 30, 'bob', 'resolve', NULL, NULL);",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    let s = SqliteStore::open(&dir.db()).unwrap();
    assert_eq!(s.schema_version().unwrap(), crate::SCHEMA_VERSION);
    let t = s.thread(ThreadId(1)).unwrap().unwrap();
    assert_eq!(t.comments()[0].body(), "second");
    assert!(t.resolution().is_some());
    // New events continue after the old ids; the history stays append-only.
    let id = s
        .append(
            ThreadId(1),
            &Action::Classify {
                verdict: Some(Verdict::Pass),
                components: vec![component("ADV_ARC.1")],
                rationale: String::new(),
            },
            Some("ann"),
            40,
        )
        .unwrap();
    assert_eq!(id, EventId(4));
    drop(s);
    let conn = rusqlite::Connection::open(dir.db()).unwrap();
    let err = conn
        .execute("DELETE FROM review_event", [])
        .unwrap_err()
        .to_string();
    assert!(err.contains("append-only"), "{err}");
}
