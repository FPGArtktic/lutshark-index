// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Coverage reports: what happened to every input file.
//!
//! Silent skipping is a bug. Every file handed to a frontend appears in its
//! coverage report exactly once, and every status other than
//! [`CoverageStatus::Indexed`] carries a human-readable reason.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Language, RepoPath};

/// Outcome of indexing one file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum CoverageStatus {
    /// Fully indexed.
    Indexed,
    /// Indexed, but some constructs were not understood.
    Partial {
        /// What was not understood.
        reason: String,
    },
    /// Deliberately not indexed.
    Skipped {
        /// Why it was skipped.
        reason: String,
    },
    /// Indexing was attempted and failed.
    Failed {
        /// What went wrong.
        reason: String,
    },
}

impl CoverageStatus {
    /// The reason, if the status has one.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Indexed => None,
            Self::Partial { reason } | Self::Skipped { reason } | Self::Failed { reason } => {
                Some(reason)
            }
        }
    }
}

/// Coverage of one file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CoverageEntry {
    /// The file.
    pub path: RepoPath,
    /// Its language, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// What happened to it.
    #[serde(flatten)]
    pub status: CoverageStatus,
}

/// Counts per status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageSummary {
    /// Number of fully indexed files.
    pub indexed: usize,
    /// Number of partially indexed files.
    pub partial: usize,
    /// Number of skipped files.
    pub skipped: usize,
    /// Number of failed files.
    pub failed: usize,
}

/// Coverage of one indexing run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageReport {
    /// One entry per input file.
    pub entries: Vec<CoverageEntry>,
}

impl CoverageReport {
    /// Creates an empty report.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the outcome for one file.
    pub fn record(&mut self, path: RepoPath, language: Option<Language>, status: CoverageStatus) {
        self.entries.push(CoverageEntry {
            path,
            language,
            status,
        });
    }

    /// Appends all entries of `other`.
    pub fn merge(&mut self, other: CoverageReport) {
        self.entries.extend(other.entries);
    }

    /// Counts entries per status.
    #[must_use]
    pub fn summary(&self) -> CoverageSummary {
        let mut s = CoverageSummary::default();
        for e in &self.entries {
            match e.status {
                CoverageStatus::Indexed => s.indexed += 1,
                CoverageStatus::Partial { .. } => s.partial += 1,
                CoverageStatus::Skipped { .. } => s.skipped += 1,
                CoverageStatus::Failed { .. } => s.failed += 1,
            }
        }
        s
    }

    /// Paths of `inputs` that have no entry in this report.
    #[must_use]
    pub fn missing<'a>(&self, inputs: impl IntoIterator<Item = &'a RepoPath>) -> Vec<RepoPath> {
        let covered = self.counts();
        inputs
            .into_iter()
            .filter(|p| !covered.contains_key(*p))
            .cloned()
            .collect()
    }

    /// Paths that appear more than once in this report.
    #[must_use]
    pub fn duplicates(&self) -> Vec<RepoPath> {
        self.counts()
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn counts(&self) -> BTreeMap<&RepoPath, usize> {
        let mut m = BTreeMap::new();
        for e in &self.entries {
            *m.entry(&e.path).or_insert(0) += 1;
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RepoPath {
        RepoPath::new(s).unwrap()
    }

    #[test]
    fn summary_counts_each_status() {
        let mut r = CoverageReport::new();
        r.record(p("a.v"), Some(Language::Verilog), CoverageStatus::Indexed);
        r.record(
            p("b.v"),
            Some(Language::Verilog),
            CoverageStatus::Partial { reason: "x".into() },
        );
        r.record(
            p("c.sdc"),
            None,
            CoverageStatus::Skipped { reason: "y".into() },
        );
        r.record(
            p("d.vhd"),
            None,
            CoverageStatus::Failed { reason: "z".into() },
        );
        let s = r.summary();
        assert_eq!((s.indexed, s.partial, s.skipped, s.failed), (1, 1, 1, 1));
    }

    #[test]
    fn detects_missing_and_duplicate_entries() {
        let mut r = CoverageReport::new();
        r.record(p("a.v"), None, CoverageStatus::Indexed);
        r.record(p("a.v"), None, CoverageStatus::Indexed);
        let inputs = [p("a.v"), p("b.v")];
        assert_eq!(r.missing(&inputs), vec![p("b.v")]);
        assert_eq!(r.duplicates(), vec![p("a.v")]);
    }

    #[test]
    fn non_indexed_status_carries_reason_in_json() {
        let e = CoverageEntry {
            path: p("a.v"),
            language: Some(Language::Verilog),
            status: CoverageStatus::Skipped {
                reason: "not implemented".into(),
            },
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["status"], "skipped");
        assert_eq!(v["reason"], "not implemented");
        let back: CoverageEntry = serde_json::from_value(v).unwrap();
        assert_eq!(back, e);
    }
}
