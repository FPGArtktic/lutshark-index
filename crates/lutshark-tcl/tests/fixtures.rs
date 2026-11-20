// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Evaluates the Quartus fixtures of the repository in the sandbox and
//! checks what is recorded, as Quartus would see it after substitution.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use lutshark_model::RepoPath;
use lutshark_tcl::{
    CommandRecord, Dialect, Evaluation, SandboxEvaluator, SandboxPolicy, TclEvaluator, TclScript,
};

fn fixture(rel: &str, dialect: Dialect) -> Evaluation {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/quartus")
        .join(rel);
    let source = std::fs::read_to_string(&path).unwrap();
    let script = TclScript {
        path: RepoPath::new(format!("tests/fixtures/quartus/{rel}")).unwrap(),
        dialect,
        source,
    };
    SandboxEvaluator
        .evaluate(&script, &SandboxPolicy::default())
        .unwrap()
}

fn of<'e>(e: &'e Evaluation, cmd: &str) -> Vec<&'e CommandRecord> {
    e.records.iter().filter(|r| r.command == cmd).collect()
}

fn counts(e: &Evaluation) -> BTreeMap<&str, usize> {
    let mut m = BTreeMap::new();
    for r in &e.records {
        *m.entry(r.command.as_str()).or_insert(0) += 1;
    }
    m
}

fn line(r: &CommandRecord) -> u32 {
    r.location.start.line()
}

#[test]
fn blinky_sdc() {
    let e = fixture("simple/blinky.sdc", Dialect::Sdc);
    assert!(e.errors.is_empty(), "{:?}", e.errors);

    let clocks = of(&e, "create_clock");
    assert_eq!(clocks.len(), 1);
    assert_eq!(line(clocks[0]), 8);
    assert_eq!(
        clocks[0].args,
        ["-name", "clk_50", "-period", "20.000", "[get_ports clk]"]
    );

    let inputs = of(&e, "set_input_delay");
    assert_eq!(inputs.len(), 6);
    let lines: Vec<u32> = inputs.iter().map(|r| line(r)).collect();
    assert_eq!(lines, [13, 14, 13, 14, 13, 14]);
    let targets: Vec<&str> = inputs
        .iter()
        .map(|r| r.args.last().unwrap().as_str())
        .collect();
    assert_eq!(
        targets,
        [
            "[get_ports rst_n]",
            "[get_ports rst_n]",
            "[get_ports {key[0]}]",
            "[get_ports {key[0]}]",
            "[get_ports {key[1]}]",
            "[get_ports {key[1]}]",
        ]
    );
    assert_eq!(
        inputs[0].args[..5],
        ["-clock", "clk_50", "-max", "3.0", "[get_ports rst_n]"]
    );
    assert_eq!(inputs[1].args[2..4], ["-min", "1.0"]);

    let outputs = of(&e, "set_output_delay");
    assert_eq!(outputs.len(), 10);
    for (i, r) in outputs.iter().enumerate() {
        assert_eq!(line(r), 19);
        assert_eq!(r.args.last().unwrap(), &format!("[get_ports {{led[{i}]}}]"));
    }

    let ports: Vec<(u32, &str)> = of(&e, "get_ports")
        .iter()
        .map(|r| (line(r), r.args[0].as_str()))
        .collect();
    assert_eq!(ports.len(), 18);
    assert_eq!(ports[0], (8, "clk"));
    assert_eq!(ports[1], (13, "rst_n"));
    assert_eq!(ports[3], (13, "key[0]"));
    assert_eq!(ports[6], (14, "key[1]"));
    assert_eq!(ports[7], (19, "led[0]"));
    assert_eq!(ports[16], (19, "led[9]"));
    assert_eq!(ports[17], (23, "key[*]"));

    let fp = of(&e, "set_false_path");
    assert_eq!(fp.len(), 1);
    assert_eq!(
        fp[0].args,
        ["-from", "[get_ports {key[*]}]", "-to", "[all_registers]"]
    );
    // `all_registers` is a recording substitute: nothing is unknown.
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    let regs = of(&e, "all_registers");
    assert_eq!(regs.len(), 1);
    assert_eq!(line(regs[0]), 23);

    assert_eq!(
        counts(&e),
        BTreeMap::from([
            ("all_registers", 1),
            ("create_clock", 1),
            ("derive_clock_uncertainty", 1),
            ("get_ports", 18),
            ("set_false_path", 1),
            ("set_input_delay", 6),
            ("set_output_delay", 10),
        ])
    );
    assert!(e.records.iter().all(|r| r.via.is_empty()));
}

#[test]
fn blinky_qsf() {
    let e = fixture("simple/blinky.qsf", Dialect::Qsf);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    let pins: Vec<(u32, &str, &str)> = of(&e, "set_location_assignment")
        .iter()
        .map(|r| {
            assert_eq!(r.args[1], "-to");
            (line(r), r.args[0].as_str(), r.args[2].as_str())
        })
        .collect();
    assert_eq!(
        pins,
        [
            (18, "PIN_P11", "clk"),
            (22, "PIN_C10", "rst_n"),
            (26, "PIN_B8", "key[0]"),
            (27, "PIN_A7", "key[1]"),
            (32, "PIN_A8", "led[0]"),
            (33, "PIN_A9", "led[1]"),
            (34, "PIN_A10", "led[2]"),
            (35, "PIN_B10", "led[3]"),
            (36, "PIN_D13", "led[4]"),
            (37, "PIN_C13", "led[5]"),
            (38, "PIN_E14", "led[6]"),
            (39, "PIN_D14", "led[7]"),
            (40, "PIN_A11", "led[8]"),
            (41, "PIN_B11", "led[9]"),
        ]
    );
    let io = of(&e, "set_instance_assignment");
    assert_eq!(io.len(), 6);
    assert_eq!(
        io[0].args,
        ["-name", "IO_STANDARD", "3.3-V LVTTL", "-to", "clk"]
    );
    assert_eq!(
        counts(&e),
        BTreeMap::from([
            ("set_global_assignment", 9),
            ("set_instance_assignment", 6),
            ("set_location_assignment", 14),
        ])
    );
}

#[test]
fn nested_top_sdc() {
    let e = fixture("nested_qsys/nested_top.sdc", Dialect::Sdc);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    let out: Vec<(u32, &str)> = of(&e, "set_output_delay")
        .iter()
        .map(|r| (line(r), r.args.last().unwrap().as_str()))
        .collect();
    assert_eq!(
        out,
        [
            (18, "[get_ports {ledr[*]}]"),
            (18, "[get_ports {gpio0[*]}]")
        ]
    );
    assert_eq!(
        of(&e, "set_clock_groups")[0].args,
        [
            "-asynchronous",
            "-group",
            "[get_clocks altera_reserved_tck]"
        ]
    );
    assert_eq!(
        counts(&e),
        BTreeMap::from([
            ("create_clock", 2),
            ("derive_clock_uncertainty", 1),
            ("derive_pll_clocks", 1),
            ("get_clocks", 1),
            ("get_ports", 6),
            ("set_clock_groups", 1),
            ("set_false_path", 2),
            ("set_output_delay", 2),
        ])
    );
}

#[test]
fn de10nano_top_sdc() {
    let e = fixture("hps_soc/de10nano_top.sdc", Dialect::Sdc);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    let fp: Vec<(u32, &str)> = of(&e, "set_false_path")
        .iter()
        .map(|r| (line(r), r.args[1].as_str()))
        .collect();
    assert_eq!(fp[0], (14, "[get_ports {KEY[*]}]"));
    assert_eq!(fp[1], (14, "[get_ports {SW[*]}]"));
    assert_eq!(
        of(&e, "set_false_path")[4].args,
        [
            "-from",
            "[get_ports {HPS_UART_RX HPS_SD_CMD HPS_SD_DATA[*]}]",
            "-to",
            "*"
        ]
    );
    assert_eq!(
        counts(&e),
        BTreeMap::from([
            ("create_clock", 1),
            ("derive_clock_uncertainty", 1),
            ("derive_pll_clocks", 1),
            ("get_ports", 7),
            ("set_false_path", 5),
            ("set_output_delay", 1),
        ])
    );
}

#[test]
fn led_ctrl_hw_tcl() {
    let e = fixture("nested_qsys/ip/led_ctrl/led_ctrl_hw.tcl", Dialect::HwTcl);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    let filesets: Vec<u32> = of(&e, "set_fileset_property")
        .iter()
        .map(|r| line(r))
        .collect();
    assert_eq!(filesets, [19, 23]);
    let ports: Vec<(u32, String)> = of(&e, "add_interface_port")
        .iter()
        .map(|r| (line(r), r.args.join(" ")))
        .collect();
    assert_eq!(ports[0], (35, "clock clk clk Input 1".to_owned()));
    assert_eq!(
        ports[7],
        (60, "leds coe_leds export Output LED_WIDTH".to_owned())
    );
    assert_eq!(
        of(&e, "set_module_property")[2].args,
        ["DISPLAY_NAME", "LED controller (fixture)"]
    );
    assert_eq!(
        counts(&e),
        BTreeMap::from([
            ("add_fileset", 2),
            ("add_fileset_file", 2),
            ("add_interface", 4),
            ("add_interface_port", 8),
            ("add_parameter", 1),
            ("package", 1),
            ("set_fileset_property", 2),
            ("set_interface_property", 11),
            ("set_module_property", 8),
            ("set_parameter_property", 3),
        ])
    );
}
