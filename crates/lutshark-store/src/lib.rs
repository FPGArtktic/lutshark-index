// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Storage of the index.
//!
//! The index is a set of *snapshots*, one per git commit. A snapshot holds
//! the [`FrontendOutput`] of every frontend that ran on that commit. Queries
//! always name the commit they refer to, so a link shown to an auditor is
//! never silently answered from a different revision.
//!
//! # Invariants
//!
//! * [`IndexStore::put`] refuses output that fails
//!   [`FrontendOutput::check_consistency`]: nothing inconsistent is stored.
//! * Storing output for a `(commit, frontend)` pair that already exists
//!   replaces it as a whole; outputs are never merged partially.
//! * Unresolved references are stored and returned like any other.
//!
//! [`MemoryStore`] is the only implementation today. A SQLite store with
//! the same trait is planned (see `docs/dev/storage.rst`).

mod memory;

pub use memory::MemoryStore;

use lutshark_model::{
    CommitId, CoverageReport, FrontendOutput, Reference, Symbol, SymbolId, ValidationIssue,
};
use thiserror::Error;

/// Everything known about one identifier in one commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identifier {
    /// Declarations with that name, sorted by location.
    pub definitions: Vec<Symbol>,
    /// References to those declarations, or unresolved references written
    /// with that name, sorted by location.
    pub references: Vec<Reference>,
}

/// Failure of a store operation.
#[derive(Debug, Error)]
pub enum StoreError {
    /// No snapshot exists for the commit.
    #[error("commit {0} is not indexed")]
    UnknownCommit(CommitId),
    /// The output violates model invariants and was not stored.
    #[error("refusing inconsistent frontend output ({} issue(s))", .0.len())]
    Inconsistent(Vec<ValidationIssue>),
    /// The store is unusable because a writer panicked while holding a
    /// lock. Data may be incomplete; restart and re-index.
    #[error("store lock poisoned")]
    Poisoned,
}

/// Storage of index snapshots keyed by commit.
pub trait IndexStore: Send + Sync {
    /// Stores the output of one frontend for `output.commit`, replacing any
    /// earlier output of the same frontend for that commit.
    ///
    /// # Errors
    ///
    /// [`StoreError::Inconsistent`] if the output fails
    /// [`FrontendOutput::check_consistency`].
    fn put(&self, output: FrontendOutput) -> Result<(), StoreError>;

    /// Indexed commits, oldest first (in the order they were first stored).
    ///
    /// # Errors
    ///
    /// Implementation-specific storage errors.
    fn commits(&self) -> Result<Vec<CommitId>, StoreError>;

    /// The most recently indexed commit, if any.
    ///
    /// # Errors
    ///
    /// Implementation-specific storage errors.
    fn latest_commit(&self) -> Result<Option<CommitId>, StoreError> {
        Ok(self.commits()?.pop())
    }

    /// Symbols of `commit` whose name contains `query` (case-insensitive),
    /// sorted by name then id, at most `limit` of them.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn search_symbols(
        &self,
        commit: &CommitId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Symbol>, StoreError>;

    /// The symbol with `id` in `commit`, if any.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn symbol(&self, commit: &CommitId, id: &SymbolId) -> Result<Option<Symbol>, StoreError>;

    /// All references in `commit` whose target is the symbol `id`, from
    /// every frontend, sorted by location.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn references_to(&self, commit: &CommitId, id: &SymbolId)
    -> Result<Vec<Reference>, StoreError>;

    /// Declarations and references for `name` in `commit`. Matching is
    /// case-insensitive (VHDL names are), the spelling is kept.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn identifier(&self, commit: &CommitId, name: &str) -> Result<Identifier, StoreError>;

    /// All unresolved references in `commit`, sorted by location.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn unresolved(&self, commit: &CommitId) -> Result<Vec<Reference>, StoreError>;

    /// The merged coverage report of every frontend for `commit`.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn coverage(&self, commit: &CommitId) -> Result<CoverageReport, StoreError>;
}
