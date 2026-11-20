// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! In-memory [`IndexStore`] implementation.

use std::collections::BTreeMap;
use std::sync::{RwLock, RwLockReadGuard};

use lutshark_model::{
    CommitId, CoverageReport, FrontendOutput, Reference, ReferenceTarget, Symbol, SymbolId,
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

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{
        Confidence, CoverageStatus, FrontendInfo, Language, Location, Position, ReferenceKind,
        RepoPath, SymbolKind,
    };

    fn commit(n: u8) -> CommitId {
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

    fn output(fe: &str, c: &CommitId) -> FrontendOutput {
        let fe = info(fe);
        let mut o = FrontendOutput::empty(fe.clone(), c.clone());
        o.symbols.push(sym(&fe, c, "p:clk", "clk"));
        o.symbols.push(sym(&fe, c, "p:clk_en", "CLK_EN"));
        o.symbols.push(sym(&fe, c, "p:rst", "rst"));
        o.references.push(Reference {
            kind: ReferenceKind::Constraint,
            location: loc("top.sdc", 9),
            target: ReferenceTarget::Symbol {
                id: SymbolId::new("p:clk").unwrap(),
            },
            confidence: Confidence::Exact,
            detail: Some("create_clock".into()),
            provenance: fe.provenance(c),
        });
        o.references.push(Reference {
            kind: ReferenceKind::Constraint,
            location: loc("top.sdc", 3),
            target: ReferenceTarget::Symbol {
                id: SymbolId::new("p:clk").unwrap(),
            },
            confidence: Confidence::Exact,
            detail: Some("set_location_assignment".into()),
            provenance: fe.provenance(c),
        });
        o.references.push(Reference {
            kind: ReferenceKind::Constraint,
            location: loc("top.sdc", 5),
            target: ReferenceTarget::Unresolved { name: "*q*".into() },
            confidence: Confidence::Unresolved,
            detail: None,
            provenance: fe.provenance(c),
        });
        o.coverage.record(
            RepoPath::new("rtl/top.v").unwrap(),
            Some(Language::Verilog),
            CoverageStatus::Indexed,
        );
        o
    }

    #[test]
    fn unknown_commit_is_an_error() {
        let s = MemoryStore::new();
        assert!(matches!(
            s.search_symbols(&commit(1), "", 10),
            Err(StoreError::UnknownCommit(_))
        ));
        assert_eq!(s.latest_commit().unwrap(), None);
    }

    #[test]
    fn search_is_case_insensitive_sorted_and_limited() {
        let s = MemoryStore::new();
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
    }

    #[test]
    fn references_are_sorted_by_location() {
        let s = MemoryStore::new();
        let c = commit(1);
        s.put(output("fe", &c)).unwrap();
        let refs = s
            .references_to(&c, &SymbolId::new("p:clk").unwrap())
            .unwrap();
        let lines: Vec<_> = refs.iter().map(|r| r.location.start.line()).collect();
        assert_eq!(lines, [3, 9]);
        assert_eq!(s.unresolved(&c).unwrap().len(), 1);
    }

    #[test]
    fn snapshots_are_separated_by_commit_and_replaced_per_frontend() {
        let s = MemoryStore::new();
        let (c1, c2) = (commit(1), commit(2));
        s.put(output("a", &c1)).unwrap();
        s.put(output("b", &c1)).unwrap();
        s.put(output("a", &c2)).unwrap();
        s.put(output("a", &c1)).unwrap();
        assert_eq!(s.commits().unwrap(), [c1.clone(), c2.clone()]);
        assert_eq!(s.latest_commit().unwrap(), Some(c2.clone()));
        assert_eq!(s.coverage(&c1).unwrap().entries.len(), 2);
        assert_eq!(s.coverage(&c2).unwrap().entries.len(), 1);
    }

    #[test]
    fn identifier_lookup_is_case_insensitive() {
        let s = MemoryStore::new();
        let c = commit(1);
        s.put(output("fe", &c)).unwrap();
        let clk = s.identifier(&c, "CLK").unwrap();
        assert_eq!(clk.definitions.len(), 1);
        assert_eq!(clk.references.len(), 2);
        let q = s.identifier(&c, "*q*").unwrap();
        assert_eq!(q.definitions.len(), 0);
        assert_eq!(q.references.len(), 1, "unresolved by name");
    }

    #[test]
    fn inconsistent_output_is_refused() {
        let s = MemoryStore::new();
        let c = commit(1);
        let mut o = output("fe", &c);
        o.references[2].confidence = Confidence::Heuristic;
        assert!(matches!(s.put(o), Err(StoreError::Inconsistent(_))));
        assert_eq!(s.commits().unwrap(), []);
    }
}
