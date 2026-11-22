// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Core commands: dispatch, control flow, variables and procedures.
//!
//! [`call`] is only reached for names in both [`crate::CORE_SAFE_COMMANDS`]
//! and the policy's allow-list; it never implements anything outside the
//! safe core. List, dictionary, string and format commands live in sibling
//! modules.
//!
//! # Invariants
//!
//! * Every loop iteration counts as a step, so empty loop bodies still hit
//!   the step and time budget.
//! * Bodies are evaluated through [`Interp::eval_value`], so commands in
//!   literal bodies keep their own file locations.

use super::list::{format_list, parse_int, parse_list};
use super::parser::{Parser, SubstFlags};
use super::{Exc, Interp, Proc, R, Value, VarView, fail, format, lists, strings, wrong_args};

/// Runs the core command `name` with the full argument vector.
pub(crate) fn call(it: &mut Interp<'_>, name: &str, argv: &[Value]) -> R {
    let a = argv.get(1..).unwrap_or_default();
    match name {
        "set" => set(it, a),
        "unset" => unset(it, a),
        "append" => append(it, a),
        "incr" => incr(it, a),
        "array" => array(it, a),
        "upvar" => upvar(it, a),
        "variable" => variable(it, a),
        "if" => if_cmd(it, a),
        "while" => while_cmd(it, a),
        "for" => for_cmd(it, a),
        "foreach" => foreach(it, a),
        "break" if a.is_empty() => Err(Exc::Break),
        "break" => wrong_args("break"),
        "continue" if a.is_empty() => Err(Exc::Continue),
        "continue" => wrong_args("continue"),
        "catch" => catch(it, a),
        "error" => error(a),
        "return" => return_cmd(a),
        "proc" => proc_cmd(it, a),
        "switch" => switch(it, a),
        "expr" => expr_cmd(it, a),
        "subst" => subst(it, a),
        "string" => strings::string(it, a),
        "format" => format::format_cmd(it, a),
        "scan" => format::scan_cmd(it, a),
        "dict" => lists::dict(it, a),
        "regexp" | "regsub" => fail(format!("{name} is not supported in the sandbox")),
        "file" => file(a),
        _ => lists::call(it, name, a),
    }
}

/// `file join name ?name ...?`, the only `file` subcommand: joins path
/// strings as Tcl does (a component starting with `/` starts over, empty
/// components and repeated or trailing slashes vanish). It reads nothing
/// from the file system; every other subcommand is refused.
fn file(a: &[Value]) -> R {
    match a.split_first() {
        Some((sub, names)) if sub.text == "join" && !names.is_empty() => {
            let mut parts: Vec<&str> = Vec::new();
            let mut absolute = false;
            for n in names {
                if n.text.starts_with('/') {
                    parts.clear();
                    absolute = true;
                }
                parts.extend(n.text.split('/').filter(|p| !p.is_empty()));
            }
            let joined = parts.join("/");
            Ok(if absolute {
                format!("/{joined}")
            } else {
                joined
            })
        }
        Some((sub, _)) if sub.text == "join" => wrong_args("file join name ?name ...?"),
        Some((sub, _)) => fail(format!(
            "file {} is not supported in the sandbox (only file join)",
            sub.text
        )),
        None => wrong_args("file subcommand ?arg ...?"),
    }
}

/// Parses an integer argument.
pub(crate) fn int_arg(s: &str) -> R<i64> {
    parse_int(s).map_or_else(|| fail(format!("expected integer but got \"{s}\"")), Ok)
}

/// Splits a value as a list, as a Tcl error on malformed input.
pub(crate) fn list_arg(s: &str) -> R<Vec<String>> {
    parse_list(s).or_else(fail)
}

/// Runs a loop body; returns `Ok(false)` on `break`.
fn body(it: &mut Interp<'_>, b: &Value) -> R<bool> {
    match it.eval_value(b) {
        Ok(_) | Err(Exc::Continue) => Ok(true),
        Err(Exc::Break) => Ok(false),
        Err(e) => Err(e),
    }
}

fn set(it: &mut Interp<'_>, a: &[Value]) -> R {
    match a {
        [n] => it.get_var(&n.text),
        [n, v] => it.set_var(&n.text, v.text.clone()),
        _ => wrong_args("set varName ?newValue?"),
    }
}

fn unset(it: &mut Interp<'_>, a: &[Value]) -> R {
    let mut i = 0;
    let mut nocomplain = false;
    while let Some(v) = a.get(i) {
        match v.text.as_str() {
            "-nocomplain" => nocomplain = true,
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
        i += 1;
    }
    for n in a.get(i..).unwrap_or_default() {
        if !it.unset_var(&n.text)? && !nocomplain {
            return fail(format!("can't unset \"{}\": no such variable", n.text));
        }
    }
    Ok(String::new())
}

fn append(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((n, rest)) = a.split_first() else {
        return wrong_args("append varName ?value ...?");
    };
    if rest.is_empty() && it.var_exists(&n.text) {
        return it.get_var(&n.text);
    }
    let add: usize = rest.iter().map(|v| v.text.len()).sum();
    it.check_len(add)?;
    it.modify_var(&n.text, |s| {
        for v in rest {
            s.push_str(&v.text);
        }
    })
}

fn incr(it: &mut Interp<'_>, a: &[Value]) -> R {
    let (n, amount) = match a {
        [n] => (n, 1),
        [n, by] => (n, int_arg(&by.text)?),
        _ => return wrong_args("incr varName ?increment?"),
    };
    let cur = if it.var_exists(&n.text) {
        int_arg(&it.get_var(&n.text)?)?
    } else {
        0
    };
    let Some(v) = cur.checked_add(amount) else {
        return fail("integer overflow (big integers are not supported in the sandbox)");
    };
    it.set_var(&n.text, v.to_string())
}

fn array(it: &mut Interp<'_>, a: &[Value]) -> R {
    let usage = "array option arrayName ?arg ...?";
    let (Some(sub), Some(name)) = (a.first(), a.get(1)) else {
        return wrong_args(usage);
    };
    let name = name.text.as_str();
    let rest = a.get(2..).unwrap_or_default();
    let elems = || -> R<Option<Vec<(String, String)>>> {
        Ok(match it.view_var(name)? {
            Some(VarView::Array(v)) => Some(v),
            _ => None,
        })
    };
    let pattern = rest.last().map(|v| v.text.as_str());
    let matches = |k: &str| pattern.is_none_or(|p| super::list::glob_match(p, k, false));
    match sub.text.as_str() {
        "exists" => Ok(u8::from(elems()?.is_some()).to_string()),
        "size" => Ok(elems()?.map_or(0, |v| v.len()).to_string()),
        "names" => {
            let keys: Vec<String> = elems()?
                .unwrap_or_default()
                .into_iter()
                .map(|(k, _)| k)
                .filter(|k| match (rest.first().map(|v| v.text.as_str()), pattern) {
                    (Some("-exact"), Some(p)) => k == p,
                    _ => matches(k),
                })
                .collect();
            Ok(format_list(&keys))
        }
        "get" => {
            let mut out = Vec::new();
            for (k, v) in elems()?.unwrap_or_default() {
                if matches(&k) {
                    out.push(k);
                    out.push(v);
                }
            }
            Ok(format_list(&out))
        }
        "set" => {
            let [l] = rest else {
                return wrong_args("array set arrayName list");
            };
            let items = list_arg(&l.text)?;
            if items.len() % 2 != 0 {
                return fail("list must have an even number of elements");
            }
            it.ensure_array(name)?;
            for kv in items.chunks(2) {
                if let [k, v] = kv {
                    it.set_var(&format!("{name}({k})"), v.clone())?;
                }
            }
            Ok(String::new())
        }
        "unset" => {
            if pattern.is_none() {
                it.unset_var(name)?;
            } else {
                let keys: Vec<String> = elems()?
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(k, _)| k)
                    .filter(|k| matches(k))
                    .collect();
                for k in keys {
                    it.unset_var(&format!("{name}({k})"))?;
                }
            }
            Ok(String::new())
        }
        other => fail(format!(
            "unknown or ambiguous subcommand \"{other}\": must be exists, get, names, set, size, or unset"
        )),
    }
}

fn upvar(it: &mut Interp<'_>, a: &[Value]) -> R {
    let usage = "upvar ?level? otherVar localVar ?otherVar localVar ...?";
    let (level, pairs) = if a.len() % 2 == 1 {
        match a.split_first() {
            Some((l, rest)) => (l.text.as_str(), rest),
            None => return wrong_args(usage),
        }
    } else {
        ("1", a)
    };
    if pairs.is_empty() {
        return wrong_args(usage);
    }
    let Some(frame) = it.frame_level(level) else {
        return fail(format!("bad level \"{level}\""));
    };
    for p in pairs.chunks(2) {
        if let [other, local] = p {
            it.link_var(&local.text, frame, &other.text)?;
        }
    }
    Ok(String::new())
}

fn variable(it: &mut Interp<'_>, a: &[Value]) -> R {
    if a.is_empty() {
        return wrong_args("variable ?name value...? name ?value?");
    }
    for p in a.chunks(2) {
        let name = p[0].text.trim_start_matches(':');
        if it.in_proc() && !it.has_local_link(name) {
            it.link_var(name, 0, name)?;
        }
        if let Some(v) = p.get(1) {
            it.set_var(name, v.text.clone())?;
        }
    }
    Ok(String::new())
}

fn if_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let mut i = 0;
    loop {
        let Some(cond) = a.get(i) else {
            return wrong_args(
                "if expr1 ?then? body1 elseif expr2 ?then? body2 elseif ... ?else? ?bodyN?",
            );
        };
        i += 1;
        if a.get(i).is_some_and(|v| v.text == "then") {
            i += 1;
        }
        let Some(then) = a.get(i) else {
            return fail(format!(
                "wrong # args: no script following \"{}\" argument",
                cond.text
            ));
        };
        i += 1;
        if it.expr_bool(cond)? {
            return it.eval_value(then);
        }
        match a.get(i).map(|v| v.text.as_str()) {
            None => return Ok(String::new()),
            Some("elseif") => i += 1,
            Some(word) => {
                if word == "else" {
                    i += 1;
                }
                let Some(els) = a.get(i) else {
                    return fail("wrong # args: no script following \"else\" argument");
                };
                if a.len() > i + 1 {
                    return fail(
                        "wrong # args: extra words after \"else\" clause in \"if\" command",
                    );
                }
                return it.eval_value(els);
            }
        }
    }
}

fn while_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let [test, b] = a else {
        return wrong_args("while test command");
    };
    loop {
        it.step()?;
        if !it.expr_bool(test)? || !body(it, b)? {
            return Ok(String::new());
        }
    }
}

fn for_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let [start, test, next, b] = a else {
        return wrong_args("for start test next command");
    };
    it.eval_value(start)?;
    loop {
        it.step()?;
        if !it.expr_bool(test)? || !body(it, b)? {
            return Ok(String::new());
        }
        match it.eval_value(next) {
            Ok(_) => {}
            Err(Exc::Break) => return Ok(String::new()),
            Err(e) => return Err(e),
        }
    }
}

fn foreach(it: &mut Interp<'_>, a: &[Value]) -> R {
    if a.len() < 3 || a.len().is_multiple_of(2) {
        return wrong_args("foreach varList list ?varList list ...? command");
    }
    let Some((b, specs)) = a.split_last() else {
        return wrong_args("foreach varList list ?varList list ...? command");
    };
    let mut groups = Vec::new();
    for p in specs.chunks(2) {
        if let [vars, items] = p {
            let vars = list_arg(&vars.text)?;
            if vars.is_empty() {
                return fail("foreach varlist is empty");
            }
            groups.push((vars, list_arg(&items.text)?));
        }
    }
    let rounds = groups
        .iter()
        .map(|(v, l)| l.len().div_ceil(v.len()))
        .max()
        .unwrap_or(0);
    for n in 0..rounds {
        it.step()?;
        for (vars, items) in &groups {
            for (j, var) in vars.iter().enumerate() {
                let v = items.get(n * vars.len() + j).cloned().unwrap_or_default();
                it.set_var(var, v)?;
            }
        }
        if !body(it, b)? {
            break;
        }
    }
    Ok(String::new())
}

fn catch(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some(script) = a.first().filter(|_| a.len() <= 3) else {
        return wrong_args("catch script ?resultVarName? ?optionsVarName?");
    };
    let (code, value) = match it.eval_value(script) {
        Ok(v) => (0, v),
        Err(Exc::Error { msg, .. }) => (1, msg),
        Err(Exc::Return { value, .. }) => (2, value),
        Err(Exc::Break) => (3, String::new()),
        Err(Exc::Continue) => (4, String::new()),
        Err(e @ Exc::Limit(_)) => return Err(e),
    };
    if let Some(v) = a.get(2) {
        let mut opts = vec![
            "-code".to_owned(),
            code.to_string(),
            "-level".to_owned(),
            "0".to_owned(),
        ];
        if code == 1 {
            opts.push("-errorinfo".to_owned());
            opts.push(value.clone());
        }
        it.set_var(&v.text, format_list(&opts))?;
    }
    if let Some(v) = a.get(1) {
        it.set_var(&v.text, value)?;
    }
    Ok(code.to_string())
}

fn error(a: &[Value]) -> R {
    match a.first() {
        Some(m) if a.len() <= 3 => fail(m.text.clone()),
        _ => wrong_args("error message ?errorInfo? ?errorCode?"),
    }
}

fn completion_code(s: &str) -> R<i64> {
    match s {
        "ok" => Ok(0),
        "error" => Ok(1),
        "return" => Ok(2),
        "break" => Ok(3),
        "continue" => Ok(4),
        _ => parse_int(s).map_or_else(
            || {
                fail(format!(
                    "bad completion code \"{s}\": must be ok, error, return, break, continue, or an integer"
                ))
            },
            Ok,
        ),
    }
}

fn return_cmd(a: &[Value]) -> R {
    let (opts, value) = if a.len() % 2 == 1 {
        match a.split_last() {
            Some((v, o)) => (o, v.text.clone()),
            None => (a, String::new()),
        }
    } else {
        (a, String::new())
    };
    let mut code = 0;
    let mut level = 1;
    for p in opts.chunks(2) {
        if let [k, v] = p {
            match k.text.as_str() {
                "-code" => code = completion_code(&v.text)?,
                "-level" => level = int_arg(&v.text)?,
                _ => {}
            }
        }
    }
    if level == 0 {
        return match code {
            0 => Ok(value),
            1 => fail(value),
            3 => Err(Exc::Break),
            4 => Err(Exc::Continue),
            _ => Err(Exc::Return { code: 0, value }),
        };
    }
    Err(Exc::Return { code, value })
}

fn proc_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let [name, params, b] = a else {
        return wrong_args("proc name args body");
    };
    let mut out = Vec::new();
    for p in list_arg(&params.text)? {
        let fields = list_arg(&p)?;
        match fields.as_slice() {
            [n] => out.push((n.clone(), None)),
            [n, d] => out.push((n.clone(), Some(d.clone()))),
            [] => return fail("argument with no name"),
            _ => {
                return fail(format!("too many fields in argument specifier \"{p}\""));
            }
        }
    }
    let name = name.text.trim_start_matches(':');
    it.define_proc(
        name,
        Proc {
            params: out,
            body: b.clone(),
        },
    )?;
    Ok(String::new())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    Exact,
    Glob,
}

fn switch(it: &mut Interp<'_>, a: &[Value]) -> R {
    let usage = "switch ?-option ...? string ?pattern body ...? ?default body?";
    let mut mode = Match::Exact;
    let mut nocase = false;
    let mut i = 0;
    while i + 2 < a.len() {
        match a[i].text.as_str() {
            "-exact" => mode = Match::Exact,
            "-glob" => mode = Match::Glob,
            "-nocase" => nocase = true,
            "-regexp" => return fail("regexp is not supported in the sandbox"),
            "--" => {
                i += 1;
                break;
            }
            o if o.starts_with('-') => {
                return fail(format!(
                    "bad option \"{o}\": must be -exact, -glob, -nocase, or --"
                ));
            }
            _ => break,
        }
        i += 1;
    }
    let Some(subject) = a.get(i) else {
        return wrong_args(usage);
    };
    let rest = a.get(i + 1..).unwrap_or_default();
    let pairs = match rest {
        [] => return wrong_args(usage),
        [one] => it.list_values(one)?,
        many => many.to_vec(),
    };
    if pairs.len() % 2 != 0 {
        return fail("extra switch pattern with no body");
    }
    let s = &subject.text;
    let mut k = 0;
    while k < pairs.len() {
        let pat = &pairs[k].text;
        let is_default = k + 2 == pairs.len() && pat == "default";
        let hit = is_default
            || match (mode, nocase) {
                (Match::Exact, false) => pat == s,
                (Match::Exact, true) => pat.to_lowercase() == s.to_lowercase(),
                (Match::Glob, nc) => super::list::glob_match(pat, s, nc),
            };
        if hit {
            let mut j = k + 1;
            while pairs.get(j).is_some_and(|b| b.text == "-") {
                j += 2;
            }
            let Some(b) = pairs.get(j) else {
                return fail(format!("no body specified for pattern \"{pat}\""));
            };
            return it.eval_value(b);
        }
        k += 2;
    }
    Ok(String::new())
}

fn expr_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    match a {
        [] => wrong_args("expr arg ?arg ...?"),
        [one] => it.expr_value(one),
        many => {
            let joined = lists::concat_values(it, many)?;
            it.expr_value(&Value::plain(joined))
        }
    }
}

fn subst(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((s, opts)) = a.split_last() else {
        return wrong_args("subst ?-nobackslashes? ?-nocommands? ?-novariables? string");
    };
    let mut flags = SubstFlags::ALL;
    for o in opts {
        match o.text.as_str() {
            "-nobackslashes" => flags.backslashes = false,
            "-nocommands" => flags.commands = false,
            "-novariables" => flags.variables = false,
            other => {
                return fail(format!(
                    "bad option \"{other}\": must be -nobackslashes, -nocommands, or -novariables"
                ));
            }
        }
    }
    let (code, base) = it.code_of(s);
    let mut p = Parser::new(code);
    let parts = p.parse_subst(flags).map_err(|e| Exc::Error {
        msg: e.message,
        at: base.map(|b| b + e.offset),
    })?;
    it.subst_parts(code, &parts, base)
}
