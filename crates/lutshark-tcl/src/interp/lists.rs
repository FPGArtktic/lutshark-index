// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! List and dictionary commands.
//!
//! # Invariants
//!
//! * Results are canonical Tcl lists built with [`format_list`].
//! * Commands that can multiply their input (`lrepeat`, `join`, `concat`)
//!   check the result size against the memory limit before or while
//!   building it.

use std::cmp::Ordering;

use super::builtins::{int_arg, list_arg};
use super::list::{format_list, glob_match, parse_double, parse_index, quote_element};
use super::{Exc, Interp, R, Value, fail, wrong_args};

/// Runs one of the list commands.
pub(crate) fn call(it: &mut Interp<'_>, name: &str, a: &[Value]) -> R {
    match name {
        "list" => {
            let items: Vec<&str> = a.iter().map(|v| v.text.as_str()).collect();
            Ok(format_list(&items))
        }
        "llength" => match a {
            [l] => Ok(list_arg(&l.text)?.len().to_string()),
            _ => wrong_args("llength list"),
        },
        "lindex" => lindex(a),
        "lrange" => lrange(a),
        "linsert" => linsert(a),
        "lreplace" => lreplace(a),
        "lrepeat" => lrepeat(it, a),
        "lreverse" => match a {
            [l] => {
                let mut v = list_arg(&l.text)?;
                v.reverse();
                Ok(format_list(&v))
            }
            _ => wrong_args("lreverse list"),
        },
        "lsearch" => lsearch(a),
        "lset" => lset(it, a),
        "lsort" => lsort(a),
        "lassign" => lassign(it, a),
        "lappend" => lappend(it, a),
        "concat" => concat_values(it, a),
        "join" => join(it, a),
        "split" => split(a),
        other => fail(format!("invalid command name \"{other}\"")),
    }
}

/// `concat`: trims each argument and joins the non-empty ones with spaces.
pub(crate) fn concat_values(it: &mut Interp<'_>, a: &[Value]) -> R {
    let mut out = String::new();
    for v in a {
        let t = v.text.trim_matches(|c: char| c.is_ascii_whitespace());
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(t);
        it.check_len(out.len())?;
    }
    Ok(out)
}

fn clamp_range(first: &str, last: &str, len: usize) -> R<Option<(usize, usize)>> {
    let f = parse_index(first, len).or_else(fail)?.max(0);
    let l = parse_index(last, len)
        .or_else(fail)?
        .min(i64::try_from(len).unwrap_or(i64::MAX) - 1);
    if f > l {
        return Ok(None);
    }
    let f = usize::try_from(f).unwrap_or(0);
    let l = usize::try_from(l).unwrap_or(0);
    Ok(Some((f, l)))
}

fn index_in(idx: &str, len: usize) -> R<Option<usize>> {
    let i = parse_index(idx, len).or_else(fail)?;
    Ok(usize::try_from(i).ok().filter(|&i| i < len))
}

fn lindex(a: &[Value]) -> R {
    let Some((l, idx)) = a.split_first() else {
        return wrong_args("lindex list ?index ...?");
    };
    let mut indices = Vec::new();
    for i in idx {
        if i.text.trim().contains(char::is_whitespace) {
            indices.extend(list_arg(&i.text)?);
        } else {
            indices.push(i.text.clone());
        }
    }
    let mut cur = l.text.clone();
    for i in indices {
        let items = list_arg(&cur)?;
        match index_in(&i, items.len())? {
            Some(k) => cur = items.into_iter().nth(k).unwrap_or_default(),
            None => return Ok(String::new()),
        }
    }
    Ok(cur)
}

fn lrange(a: &[Value]) -> R {
    let [l, f, e] = a else {
        return wrong_args("lrange list first last");
    };
    let items = list_arg(&l.text)?;
    Ok(match clamp_range(&f.text, &e.text, items.len())? {
        Some((f, e)) => format_list(&items[f..=e]),
        None => String::new(),
    })
}

fn linsert(a: &[Value]) -> R {
    let [l, idx, elems @ ..] = a else {
        return wrong_args("linsert list index ?element ...?");
    };
    let mut items = list_arg(&l.text)?;
    let len = items.len();
    let at = parse_index(&idx.text, len + 1).or_else(fail)?;
    let at = usize::try_from(at.max(0)).unwrap_or(0).min(len);
    let new: Vec<String> = elems.iter().map(|v| v.text.clone()).collect();
    items.splice(at..at, new);
    Ok(format_list(&items))
}

fn lreplace(a: &[Value]) -> R {
    let [l, f, e, elems @ ..] = a else {
        return wrong_args("lreplace list first last ?element ...?");
    };
    let mut items = list_arg(&l.text)?;
    let len = items.len();
    let first = parse_index(&f.text, len).or_else(fail)?.max(0);
    let first = usize::try_from(first).unwrap_or(0).min(len);
    let last = parse_index(&e.text, len).or_else(fail)?;
    let end = usize::try_from(last.saturating_add(1).max(0))
        .unwrap_or(0)
        .clamp(first, len);
    let new: Vec<String> = elems.iter().map(|v| v.text.clone()).collect();
    items.splice(first..end, new);
    Ok(format_list(&items))
}

fn lrepeat(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((n, elems)) = a.split_first() else {
        return wrong_args("lrepeat count ?value ...?");
    };
    let count = int_arg(&n.text)?;
    let Ok(count) = usize::try_from(count) else {
        return fail(format!("bad count \"{}\": must be integer >= 0", n.text));
    };
    let one: Vec<&str> = elems.iter().map(|v| v.text.as_str()).collect();
    let unit = format_list(&one).len() + 1;
    it.check_len(unit.saturating_mul(count))?;
    let mut all = Vec::with_capacity(count.saturating_mul(one.len()));
    for _ in 0..count {
        all.extend(one.iter().copied());
    }
    Ok(format_list(&all))
}

#[allow(clippy::struct_excessive_bools)] // independent lsearch flags
#[derive(Default)]
struct SearchOpts {
    glob: bool,
    all: bool,
    inline: bool,
    not: bool,
    nocase: bool,
}

fn lsearch(a: &[Value]) -> R {
    let usage = "lsearch ?-option value ...? list pattern";
    if a.len() < 2 {
        return wrong_args(usage);
    }
    let (opts, args) = a.split_at(a.len() - 2);
    let mut o = SearchOpts {
        glob: true,
        ..SearchOpts::default()
    };
    let mut start = 0usize;
    let mut k = 0;
    while k < opts.len() {
        match opts[k].text.as_str() {
            "-exact" => o.glob = false,
            "-glob" => o.glob = true,
            "-all" => o.all = true,
            "-inline" => o.inline = true,
            "-not" => o.not = true,
            "-nocase" => o.nocase = true,
            "-ascii" => {}
            "-start" => {
                k += 1;
                let Some(s) = opts.get(k) else {
                    return fail("missing starting index");
                };
                start = usize::try_from(int_arg(&s.text)?.max(0)).unwrap_or(0);
            }
            "-regexp" => return fail("regexp is not supported in the sandbox"),
            other => return fail(format!("bad option \"{other}\"")),
        }
        k += 1;
    }
    let [l, pat] = args else {
        return wrong_args(usage);
    };
    let items = list_arg(&l.text)?;
    let pat = &pat.text;
    let hit = |e: &str| {
        let m = if o.glob {
            glob_match(pat, e, o.nocase)
        } else if o.nocase {
            e.to_lowercase() == pat.to_lowercase()
        } else {
            e == pat
        };
        m != o.not
    };
    let found: Vec<(usize, &String)> = items
        .iter()
        .enumerate()
        .skip(start)
        .filter(|(_, e)| hit(e))
        .collect();
    if o.all {
        let out: Vec<String> = found
            .iter()
            .map(|(i, e)| {
                if o.inline {
                    (*e).clone()
                } else {
                    i.to_string()
                }
            })
            .collect();
        return Ok(format_list(&out));
    }
    Ok(match found.first() {
        Some((_, e)) if o.inline => (*e).clone(),
        Some((i, _)) => i.to_string(),
        None if o.inline => String::new(),
        None => "-1".to_owned(),
    })
}

fn lset_rec(list: &str, idx: &[String], value: &str) -> R {
    let Some((first, rest)) = idx.split_first() else {
        return Ok(value.to_owned());
    };
    let mut items = list_arg(list)?;
    let len = items.len();
    let i = parse_index(first, len).or_else(fail)?;
    let Some(i) = usize::try_from(i).ok().filter(|&i| i <= len) else {
        return fail("list index out of range");
    };
    if i == len {
        if !rest.is_empty() {
            return fail("list index out of range");
        }
        items.push(value.to_owned());
    } else {
        items[i] = lset_rec(&items[i], rest, value)?;
    }
    Ok(format_list(&items))
}

fn lset(it: &mut Interp<'_>, a: &[Value]) -> R {
    let [n, idx @ .., value] = a else {
        return wrong_args("lset listVar ?index? ?index ...? value");
    };
    let mut indices = Vec::new();
    for i in idx {
        indices.extend(list_arg(&i.text)?);
    }
    let cur = it.get_var(&n.text)?;
    let new = lset_rec(&cur, &indices, &value.text)?;
    it.set_var(&n.text, new)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Ascii,
    Integer,
    Real,
    Dictionary,
}

enum Key {
    S(String),
    I(i64),
    F(f64),
}

/// Tcl's `-dictionary` order: case-insensitive, digit runs compared as
/// numbers, case as tie-breaker.
fn dict_cmp(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut secondary = Ordering::Equal;
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while a[i] == '0' && a.get(i + 1).is_some_and(char::is_ascii_digit) {
                i += 1;
            }
            while b[j] == '0' && b.get(j + 1).is_some_and(char::is_ascii_digit) {
                j += 1;
            }
            let ei = i + a[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            let ej = j + b[j..].iter().take_while(|c| c.is_ascii_digit()).count();
            let ord = (ei - i)
                .cmp(&(ej - j))
                .then_with(|| a[i..ei].cmp(&b[j..ej]));
            if ord != Ordering::Equal {
                return ord;
            }
            if secondary == Ordering::Equal {
                secondary = (i - si).cmp(&(j - sj));
            }
            i = ei;
            j = ej;
            continue;
        }
        let (ca, cb) = (a[i], b[j]);
        if ca != cb {
            let (la, lb) = (ca.to_lowercase().next(), cb.to_lowercase().next());
            if la != lb {
                return la.cmp(&lb);
            }
            if secondary == Ordering::Equal {
                secondary = if ca.is_uppercase() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
        }
        i += 1;
        j += 1;
    }
    (a.len() - i).cmp(&(b.len() - j)).then(secondary)
}

fn lsort(a: &[Value]) -> R {
    let Some((l, opts)) = a.split_last() else {
        return wrong_args("lsort ?-option value ...? list");
    };
    let mut mode = SortMode::Ascii;
    let mut decreasing = false;
    let mut unique = false;
    let mut nocase = false;
    let mut index: Option<String> = None;
    let mut k = 0;
    while k < opts.len() {
        match opts[k].text.as_str() {
            "-ascii" => mode = SortMode::Ascii,
            "-integer" => mode = SortMode::Integer,
            "-real" => mode = SortMode::Real,
            "-dictionary" => mode = SortMode::Dictionary,
            "-increasing" => decreasing = false,
            "-decreasing" => decreasing = true,
            "-unique" => unique = true,
            "-nocase" => nocase = true,
            "-index" => {
                k += 1;
                let Some(i) = opts.get(k) else {
                    return fail("\"-index\" option must be followed by list index");
                };
                index = Some(i.text.clone());
            }
            other => return fail(format!("bad option \"{other}\"")),
        }
        k += 1;
    }
    let items = list_arg(&l.text)?;
    let mut keyed = Vec::with_capacity(items.len());
    for e in items {
        let raw = match &index {
            Some(i) => {
                let sub = list_arg(&e)?;
                match index_in(i, sub.len())? {
                    Some(k) => sub[k].clone(),
                    None => return fail(format!("element {i} missing from sublist \"{e}\"")),
                }
            }
            None => e.clone(),
        };
        let key = match mode {
            SortMode::Integer => Key::I(int_arg(&raw)?),
            SortMode::Real => Key::F(parse_double(&raw).map_or_else(
                || fail(format!("expected floating-point number but got \"{raw}\"")),
                Ok,
            )?),
            _ if nocase => Key::S(raw.to_lowercase()),
            _ => Key::S(raw),
        };
        keyed.push((key, e));
    }
    let cmp = |x: &Key, y: &Key| match (x, y) {
        (Key::I(a), Key::I(b)) => a.cmp(b),
        (Key::F(a), Key::F(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Key::S(a), Key::S(b)) if mode == SortMode::Dictionary => dict_cmp(a, b),
        (Key::S(a), Key::S(b)) => a.cmp(b),
        _ => Ordering::Equal,
    };
    keyed.sort_by(|x, y| {
        let o = cmp(&x.0, &y.0);
        if decreasing { o.reverse() } else { o }
    });
    let mut out: Vec<(Key, String)> = Vec::with_capacity(keyed.len());
    for (key, e) in keyed {
        if unique
            && let Some(last) = out.last_mut()
            && cmp(&last.0, &key) == Ordering::Equal
        {
            *last = (key, e);
            continue;
        }
        out.push((key, e));
    }
    let v: Vec<String> = out.into_iter().map(|(_, e)| e).collect();
    Ok(format_list(&v))
}

fn lassign(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((l, vars)) = a.split_first() else {
        return wrong_args("lassign list ?varName ...?");
    };
    let items = list_arg(&l.text)?;
    for (k, v) in vars.iter().enumerate() {
        it.set_var(&v.text, items.get(k).cloned().unwrap_or_default())?;
    }
    Ok(format_list(items.get(vars.len()..).unwrap_or_default()))
}

fn lappend(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((n, rest)) = a.split_first() else {
        return wrong_args("lappend varName ?value ...?");
    };
    // Unlike Tcl, the existing value is not re-parsed as a list: that would
    // make every append cost O(length) and loops quadratic.
    let add: usize = rest.iter().map(|v| v.text.len() * 2 + 3).sum();
    it.check_len(add)?;
    it.modify_var(&n.text, |s| {
        for v in rest {
            let first = s.trim().is_empty();
            if !first {
                s.push(' ');
            }
            s.push_str(&quote_element(&v.text, first));
        }
    })
}

fn join(it: &mut Interp<'_>, a: &[Value]) -> R {
    let (l, sep) = match a {
        [l] => (l, " "),
        [l, s] => (l, s.text.as_str()),
        _ => return wrong_args("join list ?joinString?"),
    };
    let mut out = String::new();
    for (i, e) in list_arg(&l.text)?.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(e);
        it.check_len(out.len())?;
    }
    Ok(out)
}

fn split(a: &[Value]) -> R {
    let (s, chars) = match a {
        [s] => (s.text.as_str(), " \t\n\r"),
        [s, c] => (s.text.as_str(), c.text.as_str()),
        _ => return wrong_args("split string ?splitChars?"),
    };
    let parts: Vec<String> = if chars.is_empty() {
        s.chars().map(String::from).collect()
    } else {
        s.split(|c| chars.contains(c)).map(str::to_owned).collect()
    };
    Ok(format_list(&parts))
}

// ---- dict ---------------------------------------------------------------

type Dict = Vec<(String, String)>;

fn parse_dict(s: &str) -> R<Dict> {
    let items = list_arg(s)?;
    if items.len() % 2 != 0 {
        return fail("missing value to go with key");
    }
    let mut d: Dict = Vec::with_capacity(items.len() / 2);
    for kv in items.chunks(2) {
        if let [k, v] = kv {
            dict_put(&mut d, k, v.clone());
        }
    }
    Ok(d)
}

fn dict_put(d: &mut Dict, k: &str, v: String) {
    match d.iter_mut().find(|(key, _)| key == k) {
        Some(slot) => slot.1 = v,
        None => d.push((k.to_owned(), v)),
    }
}

fn dict_get<'d>(d: &'d Dict, k: &str) -> Option<&'d String> {
    d.iter().find(|(key, _)| key == k).map(|(_, v)| v)
}

fn format_dict(d: &Dict) -> String {
    let flat: Vec<&str> = d
        .iter()
        .flat_map(|(k, v)| [k.as_str(), v.as_str()])
        .collect();
    format_list(&flat)
}

fn dict_set_path(d: &str, keys: &[String], value: String) -> R {
    let Some((k, rest)) = keys.split_first() else {
        return Ok(value);
    };
    let mut dict = parse_dict(d)?;
    let inner = if rest.is_empty() {
        value
    } else {
        let cur = dict_get(&dict, k).cloned().unwrap_or_default();
        dict_set_path(&cur, rest, value)?
    };
    dict_put(&mut dict, k, inner);
    Ok(format_dict(&dict))
}

fn dict_unset_path(d: &str, keys: &[String]) -> R {
    let Some((k, rest)) = keys.split_first() else {
        return Ok(d.to_owned());
    };
    let mut dict = parse_dict(d)?;
    if rest.is_empty() {
        dict.retain(|(key, _)| key != k);
    } else {
        let Some(cur) = dict_get(&dict, k).cloned() else {
            return fail(format!("key \"{k}\" not known in dictionary"));
        };
        let new = dict_unset_path(&cur, rest)?;
        dict_put(&mut dict, k, new);
    }
    Ok(format_dict(&dict))
}

fn texts(v: &[Value]) -> Vec<String> {
    v.iter().map(|x| x.text.clone()).collect()
}

fn var_or_empty(it: &Interp<'_>, name: &str) -> R {
    if it.var_exists(name) {
        it.get_var(name)
    } else {
        Ok(String::new())
    }
}

/// The `dict` command (subset).
#[allow(clippy::too_many_lines)] // one flat dispatch over the subcommands
pub(crate) fn dict(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((sub, rest)) = a.split_first() else {
        return wrong_args("dict subcommand ?arg ...?");
    };
    match sub.text.as_str() {
        "create" => {
            if rest.len() % 2 != 0 {
                return wrong_args("dict create ?key value ...?");
            }
            let mut d = Dict::new();
            for kv in rest.chunks(2) {
                if let [k, v] = kv {
                    dict_put(&mut d, &k.text, v.text.clone());
                }
            }
            Ok(format_dict(&d))
        }
        "get" => {
            let Some((d, keys)) = rest.split_first() else {
                return wrong_args("dict get dictionary ?key ...?");
            };
            let mut cur = d.text.clone();
            if keys.is_empty() {
                return Ok(format_dict(&parse_dict(&cur)?));
            }
            for k in keys {
                let dict = parse_dict(&cur)?;
                match dict_get(&dict, &k.text) {
                    Some(v) => cur.clone_from(v),
                    None => {
                        return fail(format!("key \"{}\" not known in dictionary", k.text));
                    }
                }
            }
            Ok(cur)
        }
        "exists" => {
            let [d, keys @ ..] = rest else {
                return wrong_args("dict exists dictionary key ?key ...?");
            };
            if keys.is_empty() {
                return wrong_args("dict exists dictionary key ?key ...?");
            }
            let mut cur = d.text.clone();
            for k in keys {
                let Ok(dict) = parse_dict(&cur) else {
                    return Ok("0".into());
                };
                match dict_get(&dict, &k.text) {
                    Some(v) => cur.clone_from(v),
                    None => return Ok("0".into()),
                }
            }
            Ok("1".into())
        }
        "set" => {
            let [n, keys @ .., value] = rest else {
                return wrong_args("dict set dictVarName key ?key ...? value");
            };
            if keys.is_empty() {
                return wrong_args("dict set dictVarName key ?key ...? value");
            }
            let cur = var_or_empty(it, &n.text)?;
            let new = dict_set_path(&cur, &texts(keys), value.text.clone())?;
            it.set_var(&n.text, new)
        }
        "unset" => {
            let [n, keys @ ..] = rest else {
                return wrong_args("dict unset dictVarName key ?key ...?");
            };
            if keys.is_empty() {
                return wrong_args("dict unset dictVarName key ?key ...?");
            }
            let cur = var_or_empty(it, &n.text)?;
            let new = dict_unset_path(&cur, &texts(keys))?;
            it.set_var(&n.text, new)
        }
        "keys" | "values" => {
            let (d, pat) = match rest {
                [d] => (d, None),
                [d, p] => (d, Some(p.text.as_str())),
                _ => return wrong_args("dict keys dictionary ?pattern?"),
            };
            let keys = sub.text == "keys";
            let out: Vec<String> = parse_dict(&d.text)?
                .into_iter()
                .filter(|(k, v)| pat.is_none_or(|p| glob_match(p, if keys { k } else { v }, false)))
                .map(|(k, v)| if keys { k } else { v })
                .collect();
            Ok(format_list(&out))
        }
        "size" => match rest {
            [d] => Ok(parse_dict(&d.text)?.len().to_string()),
            _ => wrong_args("dict size dictionary"),
        },
        "replace" => {
            let Some((d, kvs)) = rest.split_first() else {
                return wrong_args("dict replace dictionary ?key value ...?");
            };
            if kvs.len() % 2 != 0 {
                return wrong_args("dict replace dictionary ?key value ...?");
            }
            let mut dict = parse_dict(&d.text)?;
            for kv in kvs.chunks(2) {
                if let [k, v] = kv {
                    dict_put(&mut dict, &k.text, v.text.clone());
                }
            }
            Ok(format_dict(&dict))
        }
        "remove" => {
            let Some((d, keys)) = rest.split_first() else {
                return wrong_args("dict remove dictionary ?key ...?");
            };
            let mut dict = parse_dict(&d.text)?;
            dict.retain(|(k, _)| !keys.iter().any(|x| x.text == *k));
            Ok(format_dict(&dict))
        }
        "merge" => {
            let mut dict = Dict::new();
            for d in rest {
                for (k, v) in parse_dict(&d.text)? {
                    dict_put(&mut dict, &k, v);
                }
            }
            Ok(format_dict(&dict))
        }
        "append" | "lappend" => {
            let [n, k, vals @ ..] = rest else {
                return wrong_args(&format!("dict {} dictVarName key ?value ...?", sub.text));
            };
            let mut dict = parse_dict(&var_or_empty(it, &n.text)?)?;
            let mut cur = dict_get(&dict, &k.text).cloned().unwrap_or_default();
            for v in vals {
                if sub.text == "append" {
                    cur.push_str(&v.text);
                } else {
                    let first = cur.trim().is_empty();
                    if !first {
                        cur.push(' ');
                    }
                    cur.push_str(&quote_element(&v.text, first));
                }
                it.check_len(cur.len())?;
            }
            dict_put(&mut dict, &k.text, cur);
            it.set_var(&n.text, format_dict(&dict))
        }
        "incr" => {
            let (n, k, by) = match rest {
                [n, k] => (n, k, 1),
                [n, k, b] => (n, k, int_arg(&b.text)?),
                _ => return wrong_args("dict incr dictVarName key ?increment?"),
            };
            let mut dict = parse_dict(&var_or_empty(it, &n.text)?)?;
            let cur = match dict_get(&dict, &k.text) {
                Some(v) => int_arg(v)?,
                None => 0,
            };
            let Some(v) = cur.checked_add(by) else {
                return fail("integer overflow (big integers are not supported in the sandbox)");
            };
            dict_put(&mut dict, &k.text, v.to_string());
            it.set_var(&n.text, format_dict(&dict))
        }
        "for" => {
            let [vars, d, body] = rest else {
                return wrong_args("dict for {keyVarName valueVarName} dictionary script");
            };
            let names = list_arg(&vars.text)?;
            let [kn, vn] = names.as_slice() else {
                return fail("must have exactly two variable names");
            };
            for (k, v) in parse_dict(&d.text)? {
                it.step()?;
                it.set_var(kn, k)?;
                it.set_var(vn, v)?;
                match it.eval_value(body) {
                    Ok(_) | Err(Exc::Continue) => {}
                    Err(Exc::Break) => break,
                    Err(e) => return Err(e),
                }
            }
            Ok(String::new())
        }
        other => fail(format!(
            "unknown or ambiguous subcommand \"{other}\": must be append, create, exists, for, get, incr, keys, lappend, merge, remove, replace, set, size, unset, or values"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_order() {
        let mut v = vec!["x10", "x9", "X9", "a", "B", "x09"];
        v.sort_by(|a, b| dict_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "X9", "x9", "x09", "x10"]);
    }
}
