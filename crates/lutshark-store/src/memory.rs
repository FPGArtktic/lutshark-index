// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! In-memory [`IndexStore`] implementation.

use std::collections::BTreeMap;
use std::sync::{RwLock, RwLockReadGuard};

use lutshark_model::{
    CommitId, CoverageReport, FrontendInfo, FrontendOutput, Reference, ReferenceTarget, Symbol,
    SymbolId,
};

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
