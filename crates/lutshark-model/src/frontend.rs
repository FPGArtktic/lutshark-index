// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The frontend boundary.
//!
//! A frontend turns source files of one family of languages into symbols,
//! references and a coverage report. Frontends do no I/O of their own: the
//! caller reads the files (from a git object store, never from a writable
//! checkout) and passes their contents in a [`FrontendInput`].
//!
//! [`FrontendOutput`] is serde-serialisable so that a frontend running in a
//! separate process can emit exactly the same schema as JSON. No
//! backend-specific type may appear in it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    CommitId, CoverageReport, CoverageStatus, Language, Provenance, Reference, RepoPath, Symbol,
};

/// Name and version of a frontend.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrontendInfo {
    /// Stable name, for example `hdl-verilog`.
    pub name: String,
    /// Version of the frontend, including its backend if it has one.
    pub version: String,
}

impl FrontendInfo {
    /// Builds the provenance record for facts derived from `commit`.
    #[must_use]
    pub fn provenance(&self, commit: &CommitId) -> Provenance {
        Provenance {
            frontend: self.name.clone(),
            frontend_version: self.version.clone(),
            commit: commit.clone(),
        }
    }
}

/// One file handed to a frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    /// Repository-relative path.
    pub path: RepoPath,
    /// Raw bytes as stored in git. Not necessarily valid UTF-8.
    pub content: Vec<u8>,
}

impl SourceFile {
    /// Language guessed from the file name.
    #[must_use]
    pub fn language(&self) -> Option<Language> {
        Language::from_path(&self.path)
    }
}

/// Everything a frontend needs for one indexing run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontendInput {
    /// Commit the files were read from.
    pub commit: CommitId,
    /// Files to index. Each must appear in the coverage report.
    pub files: Vec<SourceFile>,
    /// Build projects of the commit (from its project files), so that HDL
    /// frontends can compile each project on its own; may name files that
    /// are not in [`Self::files`]. Empty if the commit has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<crate::Project>,
}

impl FrontendInput {
    /// An input without project information.
    #[must_use]
    pub fn new(commit: CommitId, files: Vec<SourceFile>) -> Self {
        Self {
            commit,
            files,
            projects: Vec::new(),
        }
    }
}

/// Result of one indexing run of one frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontendOutput {
    /// Frontend that produced this output.
    pub frontend: FrontendInfo,
    /// Commit the output refers to.
    pub commit: CommitId,
    /// Declarations found.
    pub symbols: Vec<Symbol>,
    /// Uses found, including unresolved ones.
    pub references: Vec<Reference>,
    /// Outcome for every input file.
    pub coverage: CoverageReport,
}

/// A violation of a model invariant found by [`FrontendOutput::validate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "issue")]
pub enum ValidationIssue {
    /// An input file has no coverage entry.
    MissingCoverage {
        /// The uncovered file.
        path: RepoPath,
    },
    /// A file has more than one coverage entry.
    DuplicateCoverage {
        /// The file.
        path: RepoPath,
    },
    /// The coverage report lists a file that was not part of the input.
    UnexpectedCoverage {
        /// The file.
        path: RepoPath,
    },
    /// Two symbols share an id.
    DuplicateSymbolId {
        /// The id.
        id: String,
    },
    /// A reference's target and confidence disagree.
    InconsistentReference {
        /// Index into [`FrontendOutput::references`].
        index: usize,
    },
    /// A symbol or reference records a different commit or frontend than
    /// the output it belongs to.
    ProvenanceMismatch {
        /// Human-readable location of the offending item.
        item: String,
    },
}

impl FrontendOutput {
    /// Creates an empty output for `commit`.
    #[must_use]
    pub fn empty(frontend: FrontendInfo, commit: CommitId) -> Self {
        Self {
            frontend,
            commit,
            symbols: Vec::new(),
            references: Vec::new(),
            coverage: CoverageReport::new(),
        }
    }

    /// Creates an output that reports every input file as skipped with
    /// `reason`. Used by frontends that do not (yet) handle a language, so
    /// that nothing is skipped silently.
    #[must_use]
    pub fn skip_all(frontend: FrontendInfo, input: &FrontendInput, reason: &str) -> Self {
        let mut out = Self::empty(frontend, input.commit.clone());
        for f in &input.files {
            out.coverage.record(
                f.path.clone(),
                f.language(),
                CoverageStatus::Skipped {
                    reason: reason.to_owned(),
                },
            );
        }
        out
    }

    /// Checks the model invariants against the input this output was
    /// produced from. An empty result means the output is acceptable.
    #[must_use]
    pub fn validate(&self, input: &FrontendInput) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        let paths: Vec<&RepoPath> = input.files.iter().map(|f| &f.path).collect();
        let expected: BTreeSet<&RepoPath> = paths.iter().copied().collect();

        for path in self.coverage.missing(paths.iter().copied()) {
            issues.push(ValidationIssue::MissingCoverage { path });
        }
        for e in &self.coverage.entries {
            if !expected.contains(&e.path) {
                issues.push(ValidationIssue::UnexpectedCoverage {
                    path: e.path.clone(),
                });
            }
        }
        issues.extend(self.check_consistency());
        issues
    }

    /// Checks the invariants that do not depend on the input: coverage
    /// entries are unique, symbol ids are unique, references agree with
    /// their confidence, and all provenance matches this output. Used by
    /// consumers (for example the store) that no longer have the input.
    #[must_use]
    pub fn check_consistency(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        for path in self.coverage.duplicates() {
            issues.push(ValidationIssue::DuplicateCoverage { path });
        }

        let mut ids = BTreeSet::new();
        for s in &self.symbols {
            if !ids.insert(&s.id) {
                issues.push(ValidationIssue::DuplicateSymbolId {
                    id: s.id.to_string(),
                });
            }
            if !self.owns(&s.provenance) {
                issues.push(ValidationIssue::ProvenanceMismatch {
                    item: format!("symbol {}", s.id),
                });
            }
        }

        for (index, r) in self.references.iter().enumerate() {
            if !r.is_consistent() {
                issues.push(ValidationIssue::InconsistentReference { index });
            }
            if !self.owns(&r.provenance) {
                issues.push(ValidationIssue::ProvenanceMismatch {
                    item: format!("reference #{index}"),
                });
            }
        }
        issues
    }

    fn owns(&self, p: &Provenance) -> bool {
        p.commit == self.commit
            && p.frontend == self.frontend.name
            && p.frontend_version == self.frontend.version
    }
}

/// Failure of a whole indexing run.
///
/// Problems with individual files are not errors: they are reported in the
/// coverage report as [`CoverageStatus::Failed`] or
/// [`CoverageStatus::Partial`].
#[derive(Debug, Error)]
pub enum FrontendError {
    /// The frontend's backend (for example a helper process) is not
    /// available or misbehaved.
    #[error("frontend backend unavailable: {0}")]
    Backend(String),
    /// The frontend produced output that violates model invariants.
    #[error("frontend output violates {} model invariant(s)", .0.len())]
    InvalidOutput(Vec<ValidationIssue>),
}

/// A language frontend.
///
/// Implementations must be deterministic for a given input and must report
/// every input file in the coverage report.
pub trait Frontend: Send + Sync {
    /// Name and version of this frontend.
    fn info(&self) -> FrontendInfo;

    /// Whether this frontend wants to see `path`.
    fn accepts(&self, path: &RepoPath) -> bool;

    /// Indexes `input`.
    ///
    /// # Errors
    ///
    /// Returns [`FrontendError`] only if the run as a whole cannot proceed;
    /// per-file problems belong in the coverage report.
    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Confidence, Location, Position, ReferenceKind, ReferenceTarget, SymbolId, SymbolKind,
    };

    fn commit() -> CommitId {
        CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap()
    }

    fn info() -> FrontendInfo {
        FrontendInfo {
            name: "test".into(),
            version: "1.0".into(),
        }
    }

    fn loc(path: &str, line: u32) -> Location {
        Location::new(
            RepoPath::new(path).unwrap(),
            Position::new(line, 1).unwrap(),
        )
    }

    fn input(paths: &[&str]) -> FrontendInput {
        FrontendInput {
            projects: Vec::new(),
            commit: commit(),
            files: paths
                .iter()
                .map(|p| SourceFile {
                    path: RepoPath::new(*p).unwrap(),
                    content: Vec::new(),
                })
                .collect(),
        }
    }

    fn sample() -> (FrontendInput, FrontendOutput) {
        let input = input(&["rtl/top.v", "top.sdc"]);
        let prov = info().provenance(&commit());
        let mut out = FrontendOutput::empty(info(), commit());
        out.symbols.push(Symbol {
            id: SymbolId::new("verilog:port:top.clk").unwrap(),
            name: "clk".into(),
            kind: SymbolKind::Port,
            language: Language::Verilog,
            location: loc("rtl/top.v", 3),
            parent: Some(SymbolId::new("verilog:module:top").unwrap()),
            provenance: prov.clone(),
        });
        out.references.push(Reference {
            kind: ReferenceKind::Constraint,
            location: loc("top.sdc", 1),
            target: ReferenceTarget::Symbol {
                id: SymbolId::new("verilog:port:top.clk").unwrap(),
            },
            confidence: Confidence::Exact,
            detail: Some("create_clock".into()),
            provenance: prov.clone(),
        });
        out.references.push(Reference {
            kind: ReferenceKind::Constraint,
            location: loc("top.sdc", 2),
            target: ReferenceTarget::Unresolved {
                name: "*rx_sync*".into(),
            },
            confidence: Confidence::Unresolved,
            detail: Some("set_false_path".into()),
            provenance: prov,
        });
        out.coverage.record(
            RepoPath::new("rtl/top.v").unwrap(),
            Some(Language::Verilog),
            CoverageStatus::Indexed,
        );
        out.coverage.record(
            RepoPath::new("top.sdc").unwrap(),
            Some(Language::Sdc),
            CoverageStatus::Partial {
                reason: "wildcard pattern not resolved".into(),
            },
        );
        (input, out)
    }

    #[test]
    fn json_round_trip_preserves_output() {
        let (_, out) = sample();
        let json = serde_json::to_string_pretty(&out).unwrap();
        let back: FrontendOutput = serde_json::from_str(&json).unwrap();
        assert_eq!(back, out);
    }

    #[test]
    fn json_schema_uses_stable_names() {
        let (_, out) = sample();
        let v = serde_json::to_value(&out).unwrap();
        assert_eq!(v["references"][0]["confidence"], "exact");
        assert_eq!(v["references"][1]["target"]["type"], "unresolved");
        assert_eq!(v["references"][1]["target"]["name"], "*rx_sync*");
        assert_eq!(v["coverage"]["entries"][1]["status"], "partial");
        assert_eq!(v["symbols"][0]["location"]["start"]["line"], 3);
    }

    #[test]
    fn valid_output_has_no_issues() {
        let (input, out) = sample();
        assert_eq!(out.validate(&input), vec![]);
    }

    #[test]
    fn validate_reports_missing_and_unexpected_coverage() {
        let (_, out) = sample();
        let other = input(&["rtl/top.v", "rtl/other.v"]);
        let issues = out.validate(&other);
        assert!(issues.contains(&ValidationIssue::MissingCoverage {
            path: RepoPath::new("rtl/other.v").unwrap()
        }));
        assert!(issues.contains(&ValidationIssue::UnexpectedCoverage {
            path: RepoPath::new("top.sdc").unwrap()
        }));
    }

    #[test]
    fn validate_rejects_unresolved_target_with_high_confidence() {
        let (input, mut out) = sample();
        out.references[1].confidence = Confidence::Heuristic;
        assert_eq!(
            out.validate(&input),
            vec![ValidationIssue::InconsistentReference { index: 1 }]
        );
    }

    #[test]
    fn validate_rejects_resolved_target_marked_unresolved() {
        let (input, mut out) = sample();
        out.references[0].confidence = Confidence::Unresolved;
        assert_eq!(
            out.validate(&input),
            vec![ValidationIssue::InconsistentReference { index: 0 }]
        );
    }

    #[test]
    fn validate_rejects_foreign_provenance_and_duplicate_ids() {
        let (input, mut out) = sample();
        let mut dup = out.symbols[0].clone();
        dup.provenance.frontend = "other".into();
        out.symbols.push(dup);
        let issues = out.validate(&input);
        assert!(issues.contains(&ValidationIssue::DuplicateSymbolId {
            id: "verilog:port:top.clk".into()
        }));
        assert!(
            issues
                .iter()
                .any(|i| matches!(i, ValidationIssue::ProvenanceMismatch { .. }))
        );
    }

    #[test]
    fn skip_all_covers_every_input_file() {
        let input = input(&["a.v", "b.sdc", "c.txt"]);
        let out = FrontendOutput::skip_all(info(), &input, "not implemented");
        assert_eq!(out.validate(&input), vec![]);
        assert_eq!(out.coverage.summary().skipped, 3);
        assert!(
            out.coverage
                .entries
                .iter()
                .all(|e| e.status.reason() == Some("not implemented"))
        );
    }
}
