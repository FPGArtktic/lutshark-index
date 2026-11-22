// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Core data model of lutshark-index.
//!
//! This crate defines the vocabulary every other crate speaks: source
//! locations, symbols, references between them, the confidence attached to
//! each reference, provenance, per-file coverage and the [`Frontend`] trait
//! that language frontends implement.
//!
//! # Invariants
//!
//! * Every [`Reference`] carries a [`Confidence`]. A reference whose target
//!   could not be resolved is [`Confidence::Unresolved`] and is kept, never
//!   dropped.
//! * Every indexing run produces a [`CoverageReport`] that lists every input
//!   file exactly once ([`FrontendOutput::validate`] checks this).
//! * Every [`Symbol`] and [`Reference`] records its [`Provenance`]: the
//!   frontend, its version and the commit it was derived from.
//!
//! The crate depends on nothing else in the workspace. All types that cross
//! the frontend boundary are serde-serialisable so that an out-of-process
//! frontend can emit the same schema as JSON.

mod confidence;
mod coverage;
mod error;
mod frontend;
mod language;
mod location;
mod merge;
mod project;
mod provenance;
mod reference;
mod symbol;

pub use confidence::Confidence;
pub use coverage::{CoverageEntry, CoverageReport, CoverageStatus, CoverageSummary};
pub use error::ModelError;
pub use frontend::{
    Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, SourceFile,
    ValidationIssue,
};
pub use language::Language;
pub use location::{Location, Position, RepoPath};
pub use merge::MergedReferences;
pub use project::{Define, Project, ProjectOrigin, ProjectSource};
pub use provenance::{CommitId, Provenance};
pub use reference::{Reference, ReferenceKind, ReferenceTarget};
pub use symbol::{Symbol, SymbolId, SymbolKind};
