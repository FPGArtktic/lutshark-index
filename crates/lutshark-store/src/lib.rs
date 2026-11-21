// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Storage of the index and of review data.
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
//! Two implementations behave identically (one conformance test suite
//! runs against both): [`MemoryStore`] keeps everything in memory,
//! [`SqliteStore`] keeps it in one SQLite database file that survives
//! restarts and upgrades (see `docs/dev/storage.rst`).
//!
//! Both also implement [`ReviewStore`], the review comments of an
//! evaluation team ([`review`]). Unlike the index, review data cannot be
//! rebuilt from the repositories, and it is never changed or deleted, only
//! appended to.

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod conformance_review;
mod memory;
pub mod review;
mod sqlite;

pub use memory::MemoryStore;
pub use review::ReviewStore;
pub use sqlite::{SCHEMA_VERSION, SqliteStore};

use lutshark_model::{
    CommitId, CoverageReport, FrontendInfo, FrontendOutput, Reference, Symbol, SymbolId,
    ValidationIssue,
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
    /// The database failed (I/O, corruption, a constraint, an unreadable
    /// stored value).
    #[error("database error: {0}")]
    Database(String),
    /// A review action or anchor breaks a rule of [`review`] and was not
    /// stored.
    #[error("rejected: {0}")]
    Rejected(String),
    /// No review thread has this id.
    #[error("no review thread {0}")]
    NoSuchThread(review::ThreadId),
    /// The database was written by a newer lutshark. It is left untouched;
    /// run that version, or restore a backup.
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew {
        /// Version found in the file.
        found: u32,
        /// Highest version this build knows.
        supported: u32,
    },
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

    /// Name and version of every frontend whose output is stored for
    /// `commit`, sorted by name.
    ///
    /// # Errors
    ///
    /// [`StoreError::UnknownCommit`] if `commit` is not indexed.
    fn frontends(&self, commit: &CommitId) -> Result<Vec<FrontendInfo>, StoreError>;

    /// Removes everything stored for `commit`, so that it can be indexed
    /// again from scratch. Forgetting an unknown commit does nothing.
    ///
    /// # Errors
    ///
    /// Implementation-specific storage errors.
    fn forget(&self, commit: &CommitId) -> Result<(), StoreError>;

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
