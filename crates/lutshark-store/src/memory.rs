// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! In-memory [`IndexStore`] and [`ReviewStore`] implementation.

use std::collections::BTreeMap;
use std::sync::{RwLock, RwLockReadGuard};

use lutshark_model::{
    CommitId, CoverageReport, FrontendInfo, FrontendOutput, Reference, ReferenceTarget, Symbol,
    SymbolId,
};

use crate::review::{self, Action, Anchor, Event, EventId, ReviewStore, Thread, ThreadId};
use crate::{Identifier, IndexStore, StoreError};

#[derive(Debug, Default)]
struct Inner {
    /// Commits in the order they were first stored.
    order: Vec<CommitId>,
    /// Commit -> frontend name -> output.
    snapshots: BTreeMap<CommitId, BTreeMap<String, FrontendOutput>>,
}

/// A store that keeps everything in memory. Contents are lost on restart.
#[derive(Debug, Default)]
pub struct MemoryStore {
    inner: RwLock<Inner>,
    /// Review threads in the order they were opened, and the number of
    /// events stored so far (event ids are `1..=count`).
    review: RwLock<(Vec<Thread>, i64)>,
}

impl MemoryStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> Result<RwLockReadGuard<'_, Inner>, StoreError> {
        self.inner.read().map_err(|_| StoreError::Poisoned)
    }

    fn with_snapshot<T>(
        &self,
        commit: &CommitId,
        f: impl FnOnce(&BTreeMap<String, FrontendOutput>) -> T,
    ) -> Result<T, StoreError> {
        let inner = self.read()?;
        let snap = inner
            .snapshots
            .get(commit)
            .ok_or_else(|| StoreError::UnknownCommit(commit.clone()))?;
        Ok(f(snap))
    }
}

fn sorted_refs<'a>(it: impl Iterator<Item = &'a Reference>) -> Vec<Reference> {
    let mut v: Vec<Reference> = it.cloned().collect();
    v.sort_by(|a, b| a.location.cmp(&b.location));
    v
}

impl IndexStore for MemoryStore {
    fn put(&self, output: FrontendOutput) -> Result<(), StoreError> {
        let issues = output.check_consistency();
        if !issues.is_empty() {
            return Err(StoreError::Inconsistent(issues));
        }
        let mut inner = self.inner.write().map_err(|_| StoreError::Poisoned)?;
        let commit = output.commit.clone();
        if !inner.snapshots.contains_key(&commit) {
            inner.order.push(commit.clone());
        }
        inner
            .snapshots
            .entry(commit)
            .or_default()
            .insert(output.frontend.name.clone(), output);
        Ok(())
    }

    fn commits(&self) -> Result<Vec<CommitId>, StoreError> {
        Ok(self.read()?.order.clone())
    }

    fn frontends(&self, commit: &CommitId) -> Result<Vec<FrontendInfo>, StoreError> {
        self.with_snapshot(commit, |snap| {
            snap.values().map(|o| o.frontend.clone()).collect()
        })
    }

    fn forget(&self, commit: &CommitId) -> Result<(), StoreError> {
        let mut inner = self.inner.write().map_err(|_| StoreError::Poisoned)?;
        inner.snapshots.remove(commit);
        inner.order.retain(|c| c != commit);
        Ok(())
    }

    fn search_symbols(
        &self,
        commit: &CommitId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Symbol>, StoreError> {
        let needle = query.to_lowercase();
        self.with_snapshot(commit, |snap| {
            let mut hits: Vec<Symbol> = snap
                .values()
                .flat_map(|o| &o.symbols)
                .filter(|s| s.name.to_lowercase().contains(&needle))
                .cloned()
                .collect();
            hits.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            hits.truncate(limit);
            hits
        })
    }

    fn symbol(&self, commit: &CommitId, id: &SymbolId) -> Result<Option<Symbol>, StoreError> {
        self.with_snapshot(commit, |snap| {
            snap.values()
                .flat_map(|o| &o.symbols)
                .find(|s| &s.id == id)
                .cloned()
        })
    }

    fn references_to(
        &self,
        commit: &CommitId,
        id: &SymbolId,
    ) -> Result<Vec<Reference>, StoreError> {
        self.with_snapshot(commit, |snap| {
            sorted_refs(
                snap.values()
                    .flat_map(|o| &o.references)
                    .filter(|r| matches!(&r.target, ReferenceTarget::Symbol { id: t } if t == id)),
            )
        })
    }

    fn identifier(&self, commit: &CommitId, name: &str) -> Result<Identifier, StoreError> {
        let key = name.trim_start_matches('\\').to_ascii_lowercase();
        let same = |n: &str| n.trim_start_matches('\\').eq_ignore_ascii_case(&key);
        self.with_snapshot(commit, |snap| {
            let mut definitions: Vec<Symbol> = snap
                .values()
                .flat_map(|o| &o.symbols)
                .filter(|s| same(&s.name))
                .cloned()
                .collect();
            definitions.sort_by(|a, b| a.location.cmp(&b.location));
            let ids: std::collections::BTreeSet<&SymbolId> =
                definitions.iter().map(|s| &s.id).collect();
            let references =
                sorted_refs(snap.values().flat_map(|o| &o.references).filter(
                    |r| match &r.target {
                        ReferenceTarget::Symbol { id } => ids.contains(id),
                        ReferenceTarget::Unresolved { name } => same(name),
                    },
                ));
            Identifier {
                definitions,
                references,
            }
        })
    }

    fn unresolved(&self, commit: &CommitId) -> Result<Vec<Reference>, StoreError> {
        self.with_snapshot(commit, |snap| {
            sorted_refs(
                snap.values()
                    .flat_map(|o| &o.references)
                    .filter(|r| matches!(r.target, ReferenceTarget::Unresolved { .. })),
            )
        })
    }

    fn coverage(&self, commit: &CommitId) -> Result<CoverageReport, StoreError> {
        self.with_snapshot(commit, |snap| {
            let mut report = CoverageReport::new();
            for o in snap.values() {
                report.merge(o.coverage.clone());
            }
            report
        })
    }
}

impl ReviewStore for MemoryStore {
    fn open_thread(
        &self,
        anchor: &Anchor,
        body: &str,
        actor: Option<&str>,
        at: i64,
    ) -> Result<ThreadId, StoreError> {
        review::check_anchor(anchor)?;
        let mut guard = self.review.write().map_err(|_| StoreError::Poisoned)?;
        let (threads, events) = &mut *guard;
        let id = ThreadId(i64::try_from(threads.len()).unwrap_or(i64::MAX) + 1);
        let mut thread = Thread {
            id,
            anchor: anchor.clone(),
            events: Vec::new(),
        };
        let action = Action::Comment {
            body: body.to_owned(),
        };
        review::check_action(&thread, &action)?;
        *events += 1;
        thread.events.push(Event {
            id: EventId(*events),
            at,
            actor: actor.map(str::to_owned),
            action,
        });
        threads.push(thread);
        Ok(id)
    }

    fn append(
        &self,
        thread: ThreadId,
        action: &Action,
        actor: Option<&str>,
        at: i64,
    ) -> Result<EventId, StoreError> {
        let mut guard = self.review.write().map_err(|_| StoreError::Poisoned)?;
        let (threads, events) = &mut *guard;
        let t = threads
            .iter_mut()
            .find(|t| t.id == thread)
            .ok_or(StoreError::NoSuchThread(thread))?;
        review::check_action(t, action)?;
        *events += 1;
        let id = EventId(*events);
        t.events.push(Event {
            id,
            at,
            actor: actor.map(str::to_owned),
            action: action.clone(),
        });
        Ok(id)
    }

    fn thread(&self, id: ThreadId) -> Result<Option<Thread>, StoreError> {
        let guard = self.review.read().map_err(|_| StoreError::Poisoned)?;
        Ok(guard.0.iter().find(|t| t.id == id).cloned())
    }

    fn threads(
        &self,
        project: &str,
        path: Option<&lutshark_model::RepoPath>,
    ) -> Result<Vec<Thread>, StoreError> {
        let guard = self.review.read().map_err(|_| StoreError::Poisoned)?;
        Ok(guard
            .0
            .iter()
            .filter(|t| t.anchor.project == project && path.is_none_or(|p| &t.anchor.path == p))
            .cloned()
            .collect())
    }
}
