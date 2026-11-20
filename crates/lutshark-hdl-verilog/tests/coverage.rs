// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The stub frontend must report every input file, never skip silently.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use lutshark_hdl_verilog::{NOT_IMPLEMENTED, VerilogFrontend};
use lutshark_model::{CommitId, CoverageStatus, Frontend, FrontendInput, RepoPath, SourceFile};

fn input(paths: &[&str]) -> FrontendInput {
    FrontendInput {
        commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        files: paths
            .iter()
            .map(|p| SourceFile {
                path: RepoPath::new(*p).unwrap(),
                content: b"-- fixture\n".to_vec(),
            })
            .collect(),
    }
}

#[test]
fn coverage_report_is_complete() {
    let fe = VerilogFrontend::new();
    let input = input(&["rtl/top.v", "rtl/inc/defs.vh", "rtl/pkg.sv"]);
    let out = fe.index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    assert_eq!(out.coverage.entries.len(), input.files.len());
    for e in &out.coverage.entries {
        assert_eq!(
            e.status,
            CoverageStatus::Skipped {
                reason: NOT_IMPLEMENTED.to_owned()
            }
        );
    }
    assert_eq!(out.symbols, vec![]);
    assert_eq!(out.references, vec![]);
}

#[test]
fn empty_input_gives_empty_report() {
    let input = input(&[]);
    let out = VerilogFrontend::new().index(&input).unwrap();
    assert_eq!(out.coverage.entries, vec![]);
    assert_eq!(out.commit, input.commit);
}

#[test]
fn accepts_only_its_languages() {
    let fe = VerilogFrontend::new();
    for p in ["rtl/top.v", "rtl/inc/defs.vh", "rtl/pkg.sv"] {
        assert!(fe.accepts(&RepoPath::new(p).unwrap()), "{p}");
    }
    for p in ["rtl/core.vhd", "top.sdc", "soc.qsys"] {
        assert!(!fe.accepts(&RepoPath::new(p).unwrap()), "{p}");
    }
}
