// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Script-level tests of the interpreter.

use std::time::Duration;

use super::*;
use crate::{SandboxEvaluator, TclEvaluator};

fn script(src: &str, dialect: Dialect) -> TclScript {
    TclScript {
        path: RepoPath::new("t.tcl").unwrap(),
        dialect,
        source: src.into(),
    }
}

/// Evaluates `src` and returns the result of its last command.
fn ev(src: &str) -> Result<String, String> {
    let s = script(src, Dialect::Sdc);
    let policy = SandboxPolicy::default();
    let mut it = Interp::new(&s, &policy).unwrap();
    match it.eval_code(src, Some(0)) {
        Ok(v) => Ok(v),
        Err(Exc::Error { msg, .. }) => Err(msg),
        Err(e) => Err(format!("{e:?}")),
    }
}

fn ok(src: &str) -> String {
    match ev(src) {
        Ok(v) => v,
        Err(e) => panic!("{src:?} failed: {e}"),
    }
}

fn run(src: &str) -> Evaluation {
    run_with(src, Dialect::Sdc, &SandboxPolicy::default()).unwrap()
}

fn run_with(src: &str, d: Dialect, p: &SandboxPolicy) -> Result<Evaluation, TclError> {
    SandboxEvaluator.evaluate(&script(src, d), p)
}

fn line(l: &Location) -> u32 {
    l.start.line()
}

#[test]
fn variables_and_substitution() {
    assert_eq!(ok("set a 5; set b \"x$a y\""), "x5 y");
    assert_eq!(ok("set a 5; set b {x$a}"), "x$a");
    assert_eq!(ok("set a(k) 3; set i k; set a($i)"), "3");
    assert_eq!(ok("set {a b} 1; set c ${a b}"), "1");
    assert_eq!(ok("set x [set y 4][set y]"), "44");
    assert_eq!(ok("set x a\\tb\\x41\\u00e9\\101"), "a\tbAéA");
    assert_eq!(ok("set x \"a\\\n    b\""), "a b");
    assert_eq!(ok("set x \\$a\\[b\\]"), "$a[b]");
    assert_eq!(ok("set ::g 1; set g"), "1");
    assert_eq!(ok("list {*}{a b} {*}[list c d] e"), "a b c d e");
    assert_eq!(ok("set l {1 2}; list x {*}$l"), "x 1 2");
    assert_eq!(
        ev("set nope").unwrap_err(),
        "can't read \"nope\": no such variable"
    );
    assert!(ev("set a(1) x; set a").is_err());
}

#[test]
fn expressions() {
    for (e, want) in [
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("7 / 2", "3"),
        ("-7 / 2", "-4"),
        ("-7 % 2", "1"),
        ("7.0 / 2", "3.5"),
        ("2 ** 10", "1024"),
        ("2 ** 0.5 > 1.41", "1"),
        ("1 << 4 | 1", "17"),
        ("0xff & ~0x0f", "240"),
        ("5 ^ 3", "6"),
        ("1 < 2 && 2 < 3", "1"),
        ("0 || 0", "0"),
        ("!0", "1"),
        ("1 ? \"a\" : \"b\"", "a"),
        ("\"abc\" eq {abc}", "1"),
        ("\"abc\" ne {abd}", "1"),
        ("\"b\" in {a b c}", "1"),
        ("\"z\" ni {a b c}", "1"),
        ("10 == 10.0", "1"),
        ("\"10\" == \"1e1\"", "1"),
        ("\"a\" < \"b\"", "1"),
        ("abs(-3) + int(2.7) + round(2.5)", "8"),
        ("double(3)", "3.0"),
        ("floor(2.5) + ceil(2.1)", "5.0"),
        ("sqrt(16)", "4.0"),
        ("pow(2, 3)", "8.0"),
        ("min(3, 1, 2) + max(3, 9)", "10"),
        ("wide(5)", "5"),
        ("20.000 * 1", "20.0"),
        ("1e20", "1e+20"),
        ("true && yes", "1"),
    ] {
        assert_eq!(ok(&format!("expr {{{e}}}")), want, "{e}");
    }
    assert_eq!(ok("set p 20.000; expr {$p}"), "20.000");
    assert_eq!(ok("set i 3; expr {$i * [set i]}"), "9");
    assert_eq!(ok("expr 1 + 2"), "3");
    assert_eq!(ok("set n 0; expr {0 && [incr n]}; set n"), "0");
    assert_eq!(ok("set n 0; expr {1 || [incr n]}; set n"), "0");
    assert_eq!(ev("expr {1 / 0}").unwrap_err(), "divide by zero");
    assert_eq!(ev("expr {1 % 0}").unwrap_err(), "divide by zero");
    assert!(ev("expr {1 +}").is_err());
    assert!(ev("expr {\"a\" + 1}").is_err());
    assert!(ev("expr {9223372036854775807 + 1}").is_err());
}

#[test]
fn control_flow() {
    assert_eq!(
        ok("set s 0; for {set i 0} {$i < 5} {incr i} {incr s $i}; set s"),
        "10"
    );
    assert_eq!(
        ok("set s {}; foreach x {a b c} {append s $x}; set s"),
        "abc"
    );
    assert_eq!(
        ok("set s {}; foreach {a b} {1 2 3 4} c {x y} {lappend s $a$b$c}; set s"),
        "12x 34y"
    );
    assert_eq!(
        ok("set s {}; foreach x {1 2 3} y {a} {lappend s $x$y}; set s"),
        "1a 2 3"
    );
    assert_eq!(
        ok("set i 0; while 1 {incr i; if {$i > 3} break}; set i"),
        "4"
    );
    assert_eq!(
        ok("set s {}; foreach x {1 2 3 4} {if {$x % 2} continue; lappend s $x}; set s"),
        "2 4"
    );
    assert_eq!(
        ok("if {0} {set r a} elseif {1} {set r b} else {set r c}"),
        "b"
    );
    assert_eq!(ok("if 0 then {set r a} else {set r c}"), "c");
    assert_eq!(ok("if 0 {set r a} {set r d}"), "d");
    assert_eq!(ok("if 0 {set r a}"), "");
    assert_eq!(
        ok("switch -- b {a {set r 1} b {set r 2} default {set r 3}}"),
        "2"
    );
    assert_eq!(ok("switch x {a {set r 1} default {set r 3}}"), "3");
    assert_eq!(
        ok("switch -glob foo {f* - g* {set r ok} default {set r no}}"),
        "ok"
    );
    assert_eq!(ok("switch b a {set r 1} b {set r 2}"), "2");
    assert_eq!(ok("switch -exact -nocase B {b {set r 1}}"), "1");
}

#[test]
fn procs_and_scopes() {
    assert_eq!(
        ok("proc f {a {b 2} args} {list $a $b $args}; f 1"),
        "1 2 {}"
    );
    assert_eq!(
        ok("proc f {a {b 2} args} {list $a $b $args}; f 1 3 4 5"),
        "1 3 {4 5}"
    );
    assert!(
        ev("proc f {a} {}; f")
            .unwrap_err()
            .starts_with("wrong # args")
    );
    assert!(
        ev("proc f {a} {}; f 1 2")
            .unwrap_err()
            .starts_with("wrong # args")
    );
    assert_eq!(ok("proc f {} {return 7; set x 8}; f"), "7");
    assert_eq!(ok("proc f {} {set x 1}; set x 0; f; set x"), "0");
    assert_eq!(ok("proc f {v} {upvar $v l; set l 5}; f y; set y"), "5");
    assert_eq!(
        ok("proc f {} {upvar #0 g l; incr l}; set g 1; f; set g"),
        "2"
    );
    assert_eq!(ok("set g 1; proc f {} {variable g; set g}; f"), "1");
    assert_eq!(ok("proc f {} {set ::h 9}; f; set h"), "9");
    assert_eq!(
        ok("proc fact n {expr {$n < 2 ? 1 : $n * [fact [expr {$n - 1}]]}}; fact 10"),
        "3628800"
    );
    assert_eq!(
        ok("proc f {} {return -code break}; foreach x {1 2} {f; set r no}; set x"),
        "1"
    );
    assert_eq!(
        ev("proc f {} {return -code error boom}; f").unwrap_err(),
        "boom"
    );
}

#[test]
fn catch_error_and_return() {
    assert_eq!(ok("catch {error oops} m"), "1");
    assert_eq!(ok("catch {error oops} m; set m"), "oops");
    assert_eq!(ok("catch {set x 1} m; set m"), "1");
    assert_eq!(ok("catch {break}"), "3");
    assert_eq!(ok("catch {continue}"), "4");
    assert_eq!(ok("catch {return x}"), "2");
    assert_eq!(ok("catch {nosuch_cmd_xyz}"), "0");
    assert_eq!(ok("catch {expr {1/0}} m o; dict get $o -code"), "1");
    assert_eq!(
        ok("catch {regexp a b} m; set m"),
        "regexp is not supported in the sandbox"
    );
}

#[test]
fn list_commands() {
    assert_eq!(ok("list a {b c} {} \\{"), "a {b c} {} \\{");
    assert_eq!(ok("llength {a {b c} d}"), "3");
    assert_eq!(ok("lindex {a {b c} d} 1"), "b c");
    assert_eq!(ok("lindex {a {b c} d} 1 0"), "b");
    assert_eq!(ok("lindex {a b c} end"), "c");
    assert_eq!(ok("lindex {a b c} 5"), "");
    assert_eq!(ok("lrange {a b c d} 1 end-1"), "b c");
    assert_eq!(ok("linsert {a b} 1 x y"), "a x y b");
    assert_eq!(ok("linsert {a b} end x"), "a b x");
    assert_eq!(ok("lreplace {a b c} 1 1 X Y"), "a X Y c");
    assert_eq!(ok("lreplace {a b c} 0 0"), "b c");
    assert_eq!(ok("lrepeat 3 a b"), "a b a b a b");
    assert_eq!(ok("lreverse {1 2 3}"), "3 2 1");
    assert_eq!(ok("lsearch {a b c} b"), "1");
    assert_eq!(ok("lsearch -exact {a b* c} b*"), "1");
    assert_eq!(ok("lsearch -all {ab b ac} a*"), "0 2");
    assert_eq!(ok("lsearch -all -inline {ab b ac} a*"), "ab ac");
    assert_eq!(ok("lsearch {a b} z"), "-1");
    assert_eq!(ok("set l {a {b c}}; lset l 1 0 X; set l"), "a {X c}");
    assert_eq!(ok("set l {a b}; lset l end+1 c; set l"), "a b c");
    assert_eq!(ok("lsort {b a C}"), "C a b");
    assert_eq!(ok("lsort -integer -decreasing {3 10 2}"), "10 3 2");
    assert_eq!(ok("lsort -real {2.5 1e1 -1}"), "-1 2.5 1e1");
    assert_eq!(ok("lsort -dictionary {x10 x9 a}"), "a x9 x10");
    assert_eq!(ok("lsort -unique {b a b}"), "a b");
    assert_eq!(ok("lsort -index 1 {{a 2} {b 1}}"), "{b 1} {a 2}");
    assert_eq!(ok("lassign {1 2 3} x y; list $x $y"), "1 2");
    assert_eq!(ok("lassign {1 2 3} x"), "2 3");
    assert_eq!(ok("set l {}; lappend l a {b c}; set l"), "a {b c}");
    assert_eq!(ok("concat {a b} { c } {}"), "a b c");
    assert_eq!(ok("join {a b c} ,"), "a,b,c");
    assert_eq!(ok("split a,b,,c ,"), "a b {} c");
    assert_eq!(ok("split abc {}"), "a b c");
    assert!(ev("llength {a {b}").is_err());
}

#[test]
fn dict_and_array() {
    assert_eq!(ok("dict get [dict create a 1 b 2] b"), "2");
    assert_eq!(ok("set d {}; dict set d x y 1; dict get $d x y"), "1");
    assert_eq!(ok("dict exists {a {b 1}} a b"), "1");
    assert_eq!(ok("dict exists {a 1} z"), "0");
    assert_eq!(ok("dict keys {a 1 b 2}"), "a b");
    assert_eq!(ok("dict values {a 1 b 2}"), "1 2");
    assert_eq!(ok("dict size {a 1 b 2 a 3}"), "2");
    assert_eq!(
        ok("set s {}; dict for {k v} {a 1 b 2} {append s $k$v}; set s"),
        "a1b2"
    );
    assert_eq!(ok("set d {a 1}; dict incr d a 4; dict get $d a"), "5");
    assert_eq!(ok("dict merge {a 1} {b 2 a 3}"), "a 3 b 2");
    assert!(ev("dict get {a 1} b").is_err());
    assert_eq!(ok("array set a {x 1 y 2}; array size a"), "2");
    assert_eq!(ok("array set a {x 1 y 2}; lsort [array names a]"), "x y");
    assert_eq!(ok("array set a {x 1}; array get a"), "x 1");
    assert_eq!(ok("set a(1) 1; array exists a"), "1");
    assert_eq!(ok("set a 1; array exists a"), "0");
    assert_eq!(
        ok("array set a {x 1 y 2}; array unset a x; array names a"),
        "y"
    );
    assert_eq!(ok("set a(1) 1; unset a(1); array size a"), "0");
    assert_eq!(ok("set v 1; unset v; catch {set v}"), "1");
    assert_eq!(ok("unset -nocomplain nope"), "");
}

#[test]
fn string_commands() {
    assert_eq!(ok("string length héllo"), "5");
    assert_eq!(ok("string index abc end"), "c");
    assert_eq!(ok("string range abcdef 1 end-1"), "bcde");
    assert_eq!(ok("string equal -nocase AB ab"), "1");
    assert_eq!(ok("string compare a b"), "-1");
    assert_eq!(ok("string match {led\\[*\\]} {led[3]}"), "1");
    assert_eq!(ok("string match -nocase A* abc"), "1");
    assert_eq!(ok("string tolower ABC"), "abc");
    assert_eq!(ok("string toupper abc 1 1"), "aBc");
    assert_eq!(ok("string totitle hELLO"), "Hello");
    assert_eq!(ok("string trim {  a b  }"), "a b");
    assert_eq!(ok("string trimleft xxaxx x"), "axx");
    assert_eq!(ok("string trimright xxaxx x"), "xxa");
    assert_eq!(ok("string first b abcb"), "1");
    assert_eq!(ok("string first b abcb 2"), "3");
    assert_eq!(ok("string last b abcb"), "3");
    assert_eq!(ok("string map {a 1 bc 2} abcbc"), "122");
    assert_eq!(ok("string repeat ab 3"), "ababab");
    assert_eq!(ok("string replace abcd 1 2 X"), "aXd");
    assert_eq!(ok("string is integer 0x1f"), "1");
    assert_eq!(ok("string is int abc"), "0");
    assert_eq!(ok("string is double 1.5"), "1");
    assert_eq!(ok("string is integer {}"), "1");
    assert_eq!(ok("string is integer -strict {}"), "0");
    assert_eq!(ok("string cat a b c"), "abc");
    assert_eq!(ok("string reverse abc"), "cba");
}

#[test]
fn format_and_scan() {
    for (f, want) in [
        ("format %d 42", "42"),
        ("format %5d 42", "   42"),
        ("format %-5d| 42", "42   |"),
        ("format %05d -42", "-0042"),
        ("format %+d 5", "+5"),
        ("format %x 255", "ff"),
        ("format %#X 255", "0XFF"),
        ("format %o 8", "10"),
        ("format %c 65", "A"),
        ("format %s-%s a b", "a-b"),
        ("format %.2s abc", "ab"),
        ("format %%", "%"),
        ("format %.3f 20", "20.000"),
        ("format %e 1234.5", "1.234500e+03"),
        ("format %g 0.0001", "0.0001"),
        ("format %8.2f 3.14159", "    3.14"),
        ("format %*d 4 7", "   7"),
        ("format {led[%d]} 3", "led[3]"),
        ("format %i 7", "7"),
        ("format %ld 4294967296", "4294967296"),
    ] {
        assert_eq!(ok(f), want, "{f}");
    }
    assert!(ev("format %d").is_err());
    assert!(ev("format %d abc").is_err());
    assert_eq!(ok("scan {12 abc} {%d %s}"), "12 abc");
    assert_eq!(ok("scan {12 abc} {%d %s} n s; list $n $s"), "12 abc");
    assert_eq!(ok("scan ff %x"), "255");
    assert_eq!(ok("scan 2.5 %f"), "2.5");
    assert_eq!(ok("scan A %c"), "65");
    assert_eq!(ok("scan {} %d n"), "-1");
    assert_eq!(ok("scan {key7} {key%d}"), "7");
}

#[test]
fn subst_command() {
    assert_eq!(ok("set a 1; subst {x$a [set a] \\t}"), "x1 1 \t");
    assert_eq!(ok("set a 1; subst -novariables {x$a}"), "x$a");
    assert_eq!(ok("set a 1; subst -nocommands {[set a]}"), "[set a]");
}

#[test]
fn substitute_commands_are_recorded() {
    let e = run("set p 20.0\ncreate_clock -period $p [get_ports clk]\n");
    assert_eq!(e.records.len(), 2);
    assert_eq!(e.records[0].command, "get_ports");
    assert_eq!(e.records[0].args, vec!["clk"]);
    assert_eq!(e.records[1].command, "create_clock");
    assert_eq!(
        e.records[1].args,
        vec!["-period", "20.0", "[get_ports clk]"]
    );
    assert_eq!(line(&e.records[1].location), 2);
    assert_eq!(e.records[1].location.start.column(), 1);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);

    let e = run("set_false_path -from [get_ports {key[*]}]");
    assert_eq!(e.records[1].args, vec!["-from", "[get_ports {key[*]}]"]);
}

#[test]
fn bus_indices_stay_literal_as_in_quartus() {
    assert_eq!(ok("set p key[0]"), "key[0]");
    assert_eq!(ok("set p led[*]"), "led[*]");
    assert_eq!(ok("set p d[7:0]"), "d[7:0]");
    assert_eq!(ok("set i 3; set p \"led[$i]\""), "led[3]");
    let e = run("set_false_path -to [get_ports led[1]]");
    assert_eq!(e.records[0].args, vec!["led[1]"]);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
}

#[test]
fn dialect_filters_substitutes() {
    let e = run_with(
        "set_location_assignment PIN_A1 -to clk\ncreate_clock -period 1 x\n",
        Dialect::Qsf,
        &SandboxPolicy::default(),
    )
    .unwrap();
    assert_eq!(e.records.len(), 1);
    assert_eq!(e.records[0].command, "set_location_assignment");
    assert_eq!(e.unknown_commands.len(), 1);
    assert_eq!(e.unknown_commands[0].0, "create_clock");
    assert_eq!(line(&e.unknown_commands[0].1), 2);
}

#[test]
fn locations_inside_bodies() {
    let src = "\
foreach p {a b} {
    set_false_path \\
        -to [get_ports $p]
}
proc cut {n} {
  set_false_path -to $n
}
if {1} {
    cut x
}
set body {set_false_path -to dyn}
foreach _ {1} $body
switch y {
    y {
        set_false_path -to sw
    }
}
";
    let e = run(src);
    let sfp: Vec<&CommandRecord> = e
        .records
        .iter()
        .filter(|r| r.command == "set_false_path")
        .collect();
    assert_eq!(sfp.len(), 5);
    assert_eq!(line(&sfp[0].location), 2);
    assert_eq!(sfp[0].location.start.column(), 5);
    assert_eq!(line(&sfp[1].location), 2);
    let gp: Vec<u32> = e
        .records
        .iter()
        .filter(|r| r.command == "get_ports")
        .map(|r| line(&r.location))
        .collect();
    assert_eq!(gp, vec![3, 3]);
    // Proc body: own line, call site in `via`.
    assert_eq!(line(&sfp[2].location), 6);
    assert_eq!(sfp[2].via.len(), 1);
    assert_eq!(line(&sfp[2].via[0]), 9);
    assert!(sfp[0].via.is_empty(), "{:?}", sfp[0].via);
    // Dynamically built body: line of the command that ran it.
    assert_eq!(sfp[3].args, vec!["-to", "dyn"]);
    assert_eq!(line(&sfp[3].location), 12);
    // Single-list switch: body element keeps its line.
    assert_eq!(line(&sfp[4].location), 15);
}

#[test]
fn nested_proc_calls_report_full_via() {
    let e = run("proc a {} {\n  b\n}\nproc b {} {\n  get_ports x\n}\na\n");
    assert_eq!(e.records.len(), 1);
    let r = &e.records[0];
    assert_eq!(line(&r.location), 5);
    assert_eq!(r.via.iter().map(line).collect::<Vec<_>>(), vec![7, 2]);
}

#[test]
fn errors_do_not_stop_the_script() {
    let e = run(
        "get_ports a\nexpr {1/0}\nset x [llength \"a {b\"]\nget_ports b\nerror boom\nget_ports c\n",
    );
    let names: Vec<&str> = e
        .records
        .iter()
        .flat_map(|r| r.args.iter())
        .map(String::as_str)
        .collect();
    assert_eq!(names, vec!["a", "b", "c"]);
    assert_eq!(e.errors.len(), 3);
    assert_eq!(e.errors[0].0, "divide by zero");
    assert_eq!(line(&e.errors[0].1), 2);
    assert_eq!(line(&e.errors[1].1), 3);
    assert_eq!(e.errors[2].0, "boom");
    assert_eq!(line(&e.errors[2].1), 5);
}

#[test]
fn error_location_is_innermost_command() {
    let e = run("proc f {} {\n  expr {1/0}\n}\nf\n");
    assert_eq!(e.errors.len(), 1);
    assert_eq!(line(&e.errors[0].1), 2);
}

#[test]
fn syntax_error_is_reported() {
    let e = run("get_ports a\nset x {unclosed\nget_ports b\n");
    assert_eq!(e.records.len(), 1);
    assert_eq!(e.errors.len(), 1);
    assert_eq!(e.errors[0].0, "missing close-brace");
    assert_eq!(line(&e.errors[0].1), 2);
}

#[test]
fn top_level_return_stops_evaluation() {
    let e = run("get_ports a\nreturn\nget_ports b\n");
    assert_eq!(e.records.len(), 1);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
}

#[test]
fn restricted_allow_list_removes_commands() {
    let mut p = SandboxPolicy::default();
    p.allowed_commands.remove("proc");
    p.allowed_commands.remove("get_ports");
    let e = run_with("proc f {} {}\nget_ports x\nset a 1\n", Dialect::Sdc, &p).unwrap();
    let unknown: Vec<&str> = e.unknown_commands.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(unknown, vec!["proc", "get_ports"]);
    assert!(e.records.is_empty(), "{:?}", e.records);
}

#[test]
fn step_budget_scales_with_time_limit() {
    let p = SandboxPolicy {
        time_limit: Duration::from_millis(50),
        ..SandboxPolicy::default()
    };
    let s = script("", Dialect::Sdc);
    let it = Interp::new(&s, &p).unwrap();
    assert_eq!(it.max_steps, 10_000);
    let default = SandboxPolicy::default();
    let it = Interp::new(&s, &default).unwrap();
    assert_eq!(it.max_steps, 2_000_000);
}

#[test]
fn memory_is_released_on_unset_and_proc_return() {
    let s = script("", Dialect::Sdc);
    let p = SandboxPolicy::default();
    let mut it = Interp::new(&s, &p).unwrap();
    it.eval_code("set a [string repeat x 1000]", Some(0))
        .unwrap();
    assert!(it.mem >= 1000);
    it.eval_code("unset a", Some(0)).unwrap();
    assert_eq!(it.mem, 0);
    it.eval_code(
        "proc f {} {set big [string repeat y 5000]; return}; f",
        Some(0),
    )
    .unwrap();
    assert!(it.mem < 1000, "{}", it.mem);
}

#[test]
fn file_join_joins_strings_like_tcl() {
    assert_eq!(ok("file join a b/c d.v"), "a/b/c/d.v");
    assert_eq!(ok("file join a /b c"), "/b/c");
    assert_eq!(ok("file join a// b/"), "a/b");
    assert_eq!(ok("file join .. rtl top.v"), "../rtl/top.v");
}

#[test]
fn every_other_file_subcommand_is_refused() {
    for sub in [
        "exists x",
        "readable x",
        "delete x",
        "mkdir x",
        "copy a b",
        "normalize x",
        "dirname x",
    ] {
        let err = ev(&format!("file {sub}")).unwrap_err();
        assert!(err.contains("only file join"), "file {sub}: {err}");
    }
    assert!(ev("file").is_err());
    assert!(ev("file join").is_err());
}

#[test]
fn a_qip_sees_its_directory_as_qip_path() {
    let s = TclScript {
        path: RepoPath::new("ip/pll/pll.qip").unwrap(),
        dialect: Dialect::Qip,
        source: "set_global_assignment -library pll -name VERILOG_FILE \
                 [file join $::quartus(qip_path) \"pll.v\"]\n"
            .into(),
    };
    let e = SandboxEvaluator
        .evaluate(&s, &SandboxPolicy::default())
        .unwrap();
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(e.unknown_commands.is_empty(), "{:?}", e.unknown_commands);
    assert_eq!(e.records[0].args.last().unwrap(), "/ip/pll/pll.v");
}
