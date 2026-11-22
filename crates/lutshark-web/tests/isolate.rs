// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The VHDL frontend run in its helper process (`lutshark frontend`).

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;

use lutshark_model::{
    CommitId, CoverageStatus, Frontend, FrontendInput, RepoPath, SourceFile, SymbolKind,
};
use lutshark_web::isolate::IsolatedFrontend;

fn input(files: &[(&str, &[u8])]) -> FrontendInput {
    FrontendInput {
        projects: Vec::new(),
        commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        files: files
            .iter()
            .map(|(p, c)| SourceFile {
                path: RepoPath::new(*p).unwrap(),
                content: c.to_vec(),
            })
            .collect(),
    }
}

fn isolated() -> IsolatedFrontend {
    IsolatedFrontend::new(
        Arc::new(lutshark_hdl_vhdl::VhdlFrontend::new()),
        Path::new(env!("CARGO_BIN_EXE_lutshark")).to_path_buf(),
    )
}

#[test]
fn the_helper_gives_the_same_result_as_in_process() {
    let input = input(&[(
        "rtl/a.vhd",
        b"entity a is port (x : in bit; y : out bit); end;\n\
          architecture r of a is begin y <= x; end;\n",
    )]);
    let here = lutshark_hdl_vhdl::VhdlFrontend::new()
        .index(&input)
        .unwrap();
    let there = isolated().index(&input).unwrap();
    assert_eq!(there, here);
    assert!(
        there
            .symbols
            .iter()
            .any(|s| s.kind == SymbolKind::Port && s.name == "y")
    );
}

#[test]
fn a_memory_bomb_kills_only_the_helper() {
    // A sized bit-string literal of two billion bits: vhdl_lang allocates
    // them. In process this would take the server's memory.
    let input = input(&[
        (
            "rtl/bomb.vhd",
            b"entity e is end;\narchitecture a of e is\n\
              constant c : bit_vector := 4000000000X\"0\";\nbegin end;\n",
        ),
        ("rtl/ok.vhd", b"entity ok is end;\n"),
    ]);
    let out = isolated().index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    for e in &out.coverage.entries {
        let CoverageStatus::Failed { reason } = &e.status else {
            panic!("{e:?}")
        };
        assert!(reason.contains("limits"), "{reason}");
    }
}

#[test]
fn encrypted_files_are_skipped_not_analysed() {
    let mut garbage = vec![0x8b_u8, 0x13, 0x9c, 0x2f, 0x06, 0x00, 0x06, 0x00];
    garbage.extend((0..4000_u32).map(|i| u8::try_from(i * 7919 % 251).unwrap()));
    let input = input(&[
        ("ip/enc.vhd", &garbage),
        ("rtl/ok.vhd", b"entity ok is end;\n"),
    ]);
    let out = isolated().index(&input).unwrap();
    let CoverageStatus::Skipped { reason } = &out.coverage.entries[0].status else {
        panic!("{:?}", out.coverage.entries[0].status)
    };
    assert!(reason.contains("encrypted"), "{reason}");
    assert_eq!(out.coverage.entries[1].status, CoverageStatus::Indexed);
}

#[test]
fn verilog_runs_through_the_helper_with_slang() {
    let fe = lutshark_hdl_verilog::VerilogFrontend::new();
    assert!(fe.available(), "slang not found: set LUTSHARK_SLANG");
    let input = input(&[(
        "rtl/top.v",
        b"module sub(input a, output y); assign y = a; endmodule\n\
          module top(input x, output z); sub u (.a(x), .y(z)); endmodule\n",
    )]);
    let here = fe.index(&input).unwrap();
    let there = IsolatedFrontend::new(
        Arc::new(fe),
        Path::new(env!("CARGO_BIN_EXE_lutshark")).to_path_buf(),
    )
    .index(&input)
    .unwrap();
    assert_eq!(there, here);
    assert!(
        there
            .references
            .iter()
            .any(|r| r.detail.as_deref() == Some("driven by output port y of u"))
    );
}
