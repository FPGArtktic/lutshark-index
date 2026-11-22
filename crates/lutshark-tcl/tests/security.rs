// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Hostile scripts: forbidden commands, runaway loops, recursion and memory
//! exhaustion must be contained by the sandbox.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use lutshark_model::RepoPath;
use lutshark_tcl::{
    Dialect, Evaluation, SandboxEvaluator, SandboxPolicy, TclError, TclEvaluator, TclScript,
};

fn eval(src: &str, policy: &SandboxPolicy) -> Result<Evaluation, TclError> {
    let script = TclScript {
        path: RepoPath::new("hostile.sdc").unwrap(),
        dialect: Dialect::Sdc,
        source: src.to_owned(),
    };
    SandboxEvaluator.evaluate(&script, policy)
}

fn small_time() -> SandboxPolicy {
    SandboxPolicy {
        time_limit: Duration::from_millis(500),
        ..SandboxPolicy::default()
    }
}

fn small_memory() -> SandboxPolicy {
    SandboxPolicy {
        memory_limit_bytes: 1 << 20,
        ..SandboxPolicy::default()
    }
}

#[test]
fn dangerous_commands_are_recorded_not_executed() {
    let src = "\
exec ls
open /etc/passwd r
socket x 1
source x
file delete x
interp create
puts hi
set f [open /etc/passwd r]
eval {exec rm -rf /}
uplevel 1 {exec ls}
info commands
after 1000
global g
";
    let e = eval(src, &SandboxPolicy::default()).unwrap();
    let names: Vec<(&str, u32)> = e
        .unknown_commands
        .iter()
        .map(|(n, l)| (n.as_str(), l.start.line()))
        .collect();
    assert_eq!(
        names,
        [
            ("exec", 1),
            ("open", 2),
            ("socket", 3),
            ("source", 4),
            ("interp", 6),
            ("puts", 7),
            ("open", 8),
            ("eval", 9),
            ("uplevel", 10),
            ("info", 11),
            ("after", 12),
            ("global", 13),
        ]
    );
    // `file` exists only as `file join`: `file delete` is refused with a
    // Tcl error, nothing is executed.
    assert!(
        e.errors
            .iter()
            .any(|(m, l)| m.contains("file delete is not supported") && l.start.line() == 5),
        "{:?}",
        e.errors
    );
    assert!(e.records.is_empty(), "{:?}", e.records);
    assert_eq!(
        e.errors.len(),
        1,
        "only the refused file delete: {:?}",
        e.errors
    );
}

#[test]
fn forbidden_commands_cannot_be_allowed() {
    let mut p = SandboxPolicy::default();
    p.allowed_commands.insert("exec".into());
    assert!(matches!(eval("set a 1", &p), Err(TclError::Policy(_))));
}

#[test]
fn infinite_loop_times_out() {
    let start = Instant::now();
    assert!(matches!(
        eval("while 1 {}", &small_time()),
        Err(TclError::Timeout)
    ));
    assert!(matches!(
        eval("for {} 1 {} {set x 1}", &small_time()),
        Err(TclError::Timeout)
    ));
    assert!(matches!(
        eval("proc f {} {while 1 {catch {error x}}}\nf", &small_time()),
        Err(TclError::Timeout)
    ));
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn unbounded_recursion_hits_the_depth_limit() {
    let e = eval(
        "proc f {} {f}\nf\nget_ports after",
        &SandboxPolicy::default(),
    )
    .unwrap();
    assert_eq!(e.errors.len(), 1);
    assert!(
        e.errors[0].0.contains("too many nested evaluations"),
        "{:?}",
        e.errors
    );
    // Evaluation continues with the next top-level command.
    assert_eq!(e.records.len(), 1);

    let deep = format!("set x {}1{}", "[set y ".repeat(400), "]".repeat(400));
    let e = eval(&deep, &SandboxPolicy::default()).unwrap();
    assert_eq!(e.errors.len(), 1);

    let deep = format!("expr {{{}1{}}}", "(".repeat(1000), ")".repeat(1000));
    let e = eval(&deep, &SandboxPolicy::default()).unwrap();
    assert_eq!(e.errors.len(), 1);
}

#[test]
fn huge_strings_hit_the_memory_limit() {
    assert!(matches!(
        eval("string repeat x 100000000", &small_memory()),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval(
            "set s {}\nwhile 1 {append s [string repeat x 1000]}",
            &small_memory()
        ),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval(
            "set l {}\nwhile 1 {lappend l [string repeat x 1000]}",
            &small_memory()
        ),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval("set x a\nwhile 1 {set x $x$x}", &small_memory()),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval(
            "for {set i 0} {1} {incr i} {set v$i [string repeat x 1000]}",
            &small_memory()
        ),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval("format %200000000d 1", &small_memory()),
        Err(TclError::MemoryLimit)
    ));
    assert!(matches!(
        eval("lrepeat 100000000 x", &small_memory()),
        Err(TclError::MemoryLimit)
    ));
}

#[test]
fn recorded_output_counts_against_memory() {
    assert!(matches!(
        eval(
            "set p [string repeat x 10000]\nwhile 1 {get_ports $p}",
            &small_memory()
        ),
        Err(TclError::MemoryLimit)
    ));
}

#[test]
fn proc_calls_report_the_call_site() {
    let src =
        "proc constrain {port} {\n    set_false_path -to [get_ports $port]\n}\n\nconstrain led\n";
    let e = eval(src, &SandboxPolicy::default()).unwrap();
    assert_eq!(e.records.len(), 2);
    for r in &e.records {
        assert_eq!(r.location.start.line(), 2);
        assert_eq!(r.via.len(), 1);
        assert_eq!(r.via[0].start.line(), 5);
    }
    assert_eq!(e.records[1].args, ["-to", "[get_ports led]"]);
}
