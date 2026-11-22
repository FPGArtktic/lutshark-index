// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The Verilog frontend with slang, on `tests/fixtures/verilog` and the
//! Quartus fixture `simple`. Needs the slang binary (`LUTSHARK_SLANG`,
//! `/usr/local/bin/slang` or `PATH`); CI installs it.

#![cfg(feature = "slang")]
// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used, clippy::panic)]

use lutshark_hdl_verilog::VerilogFrontend;
use lutshark_model::{
    CommitId, Confidence, CoverageStatus, Frontend, FrontendInput, FrontendOutput, Reference,
    ReferenceKind, ReferenceTarget, RepoPath, SourceFile, Symbol, SymbolKind,
};

fn read(path: &str) -> Vec<u8> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");
    std::fs::read(format!("{root}{path}")).unwrap()
}

fn index(files: &[(&str, Vec<u8>)]) -> FrontendOutput {
    let fe = VerilogFrontend::new();
    assert!(fe.available(), "slang not found: set LUTSHARK_SLANG");
    let input = FrontendInput {
        projects: Vec::new(),
        commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        files: files
            .iter()
            .map(|(p, c)| SourceFile {
                path: RepoPath::new(*p).unwrap(),
                content: c.clone(),
            })
            .collect(),
    };
    let out = fe.index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    out
}

fn fixture() -> FrontendOutput {
    index(&[
        ("rtl/top.v", read("verilog/top.v")),
        ("inc/widths.vh", read("verilog/widths.vh")),
    ])
}

fn symbol<'a>(out: &'a FrontendOutput, name: &str, kind: SymbolKind) -> &'a Symbol {
    out.symbols
        .iter()
        .find(|s| s.name == name && s.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} {name}: {:#?}", out.symbols))
}

fn refs<'a>(out: &'a FrontendOutput, s: &Symbol, kind: ReferenceKind) -> Vec<&'a Reference> {
    out.references
        .iter()
        .filter(|r| {
            r.kind == kind && matches!(&r.target, ReferenceTarget::Symbol { id } if *id == s.id)
        })
        .collect()
}

fn lines(r: &[&Reference]) -> Vec<u32> {
    let mut v: Vec<u32> = r.iter().map(|r| r.location.start.line()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[test]
fn declarations_come_once_with_their_module() {
    let out = fixture();
    let counter = symbol(&out, "counter", SymbolKind::Module);
    let q = symbol(&out, "q", SymbolKind::Port);
    assert_eq!(q.parent.as_ref(), Some(&counter.id));
    assert_eq!(q.location.start.line(), 13);
    symbol(&out, "WIDTH", SymbolKind::Parameter);
    symbol(&out, "count", SymbolKind::Net);
    symbol(&out, "state", SymbolKind::Variable);
    symbol(&out, "u_cnt", SymbolKind::Instance);
    // A top-level module is no instance of itself.
    assert!(
        !out.symbols
            .iter()
            .any(|s| s.kind == SymbolKind::Instance && s.name == "top")
    );
    // An ANSI port is one symbol, not a port and a net.
    assert!(
        !out.symbols
            .iter()
            .any(|s| s.name == "q" && s.kind != SymbolKind::Port)
    );
    for e in &out.coverage.entries {
        assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
    }
}

#[test]
fn drivers_readers_and_port_connections_are_told_apart() {
    let out = fixture();
    let count = symbol(&out, "count", SymbolKind::Net);
    let driven = refs(&out, count, ReferenceKind::Drive);
    assert_eq!(lines(&driven), [28]);
    assert_eq!(
        driven[0].detail.as_deref(),
        Some("driven by output port q of u_cnt")
    );
    assert_eq!(lines(&refs(&out, count, ReferenceKind::Read)), [37]);
    let led = symbol(&out, "led", SymbolKind::Port);
    assert_eq!(lines(&refs(&out, led, ReferenceKind::Drive)), [37]);
    let key = symbol(&out, "key", SymbolKind::Port);
    let read = refs(&out, key, ReferenceKind::Read);
    assert!(
        read.iter()
            .any(|r| r.detail.as_deref() == Some("read by input port en of u_cnt")),
        "{read:#?}"
    );
    let state = symbol(&out, "state", SymbolKind::Variable);
    assert_eq!(lines(&refs(&out, state, ReferenceKind::Drive)), [35]);
    assert_eq!(lines(&refs(&out, state, ReferenceKind::Read)), [35]);
    let sda = symbol(&out, "sda", SymbolKind::Port);
    let pc = refs(&out, sda, ReferenceKind::PortConnection);
    assert_eq!(
        pc[0].detail.as_deref(),
        Some("connected to inout port io of u_pad")
    );
}

#[test]
fn instances_link_to_modules_and_vendor_ip_stays_unresolved() {
    let out = fixture();
    let counter = symbol(&out, "counter", SymbolKind::Module);
    assert_eq!(
        lines(&refs(&out, counter, ReferenceKind::Instantiation)),
        [28]
    );
    let ram = out
        .references
        .iter()
        .find(|r| matches!(&r.target, ReferenceTarget::Unresolved { name } if name == "altsyncram"))
        .unwrap();
    assert_eq!(ram.kind, ReferenceKind::Instantiation);
    assert_eq!(ram.confidence, Confidence::Unresolved);
}

#[test]
fn the_quartus_fixture_elaborates_with_its_include() {
    let dir = "quartus/simple/";
    let out = index(&[
        ("blinky_top.v", read(&format!("{dir}blinky_top.v"))),
        ("blink_div.v", read(&format!("{dir}blink_div.v"))),
        ("defs.vh", read(&format!("{dir}defs.vh"))),
    ]);
    let div = symbol(&out, "blink_div", SymbolKind::Module);
    // Two instances of the same module, each linked once.
    assert_eq!(refs(&out, div, ReferenceKind::Instantiation).len(), 2);
    for e in &out.coverage.entries {
        assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
    }
}

#[test]
fn errors_make_a_file_partial() {
    let out = index(&[(
        "bad.v",
        b"module bad; wire w; assign = w; endmodule\n".to_vec(),
    )]);
    assert!(
        matches!(&out.coverage.entries[0].status, CoverageStatus::Partial { reason } if reason.contains("line 1")),
        "{:?}",
        out.coverage.entries[0].status
    );
}

#[test]
fn a_module_defined_twice_is_not_presented_as_resolved() {
    // Two board projects in one repository, each with its own fpga_core:
    // slang keeps one definition, so the binding is not a fact.
    let out = index(&[
        (
            "example/a/fpga.v",
            b"module fpga_core(input c, output q); assign q = c; endmodule\n\
              module fpga(input clk, output led); fpga_core core (.c(clk), .q(led)); endmodule\n"
                .to_vec(),
        ),
        (
            "example/b/fpga_core.v",
            b"module fpga_core(input c, output q); assign q = ~c; endmodule\n".to_vec(),
        ),
    ]);
    let inst = out
        .references
        .iter()
        .find(|r| r.kind == ReferenceKind::Instantiation)
        .unwrap();
    assert_eq!(inst.confidence, Confidence::Unresolved);
    assert!(
        inst.detail
            .as_deref()
            .unwrap()
            .contains("defined more than once"),
        "{inst:?}"
    );
    let led = symbol(&out, "led", SymbolKind::Port);
    let pc = refs(&out, led, ReferenceKind::PortConnection);
    assert!(
        pc[0].detail.as_deref().unwrap().contains("not determined"),
        "{pc:?}"
    );
    assert_eq!(refs(&out, led, ReferenceKind::Drive).len(), 0);
}
