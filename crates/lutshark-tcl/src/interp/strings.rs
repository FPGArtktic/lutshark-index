// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The `string` command (subset).
//!
//! Indices count characters (Unicode scalar values), as in Tcl.
//!
//! # Invariants
//!
//! * `string repeat` checks the result size before allocating; `string map`
//!   and `string cat` check it while building the result.

use std::cmp::Ordering;

use super::builtins::int_arg;
use super::expr::str_bool;
use super::list::{glob_match, parse_double, parse_index, parse_int, parse_list};
use super::{Interp, R, Value, fail, wrong_args};

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn idx(s: &str, len: usize) -> R<i64> {
    parse_index(s, len).or_else(fail)
}

/// Range `first..=last` clamped to `0..len`, or `None` if empty.
fn range(first: &str, last: &str, len: usize) -> R<Option<(usize, usize)>> {
    let f = idx(first, len)?.max(0);
    let l = idx(last, len)?.min(i64::try_from(len).unwrap_or(i64::MAX) - 1);
    if f > l {
        return Ok(None);
    }
    Ok(Some((
        usize::try_from(f).unwrap_or(0),
        usize::try_from(l).unwrap_or(0),
    )))
}

fn bool_str(b: bool) -> String {
    u8::from(b).to_string()
}

/// Parses `-nocase` / `-length n` options before two string operands.
fn cmp_args<'v>(a: &'v [Value], usage: &str) -> R<(bool, Option<usize>, &'v str, &'v str)> {
    let mut nocase = false;
    let mut length = None;
    let mut i = 0;
    while i + 2 < a.len() {
        match a[i].text.as_str() {
            "-nocase" => nocase = true,
            "-length" => {
                i += 1;
                let n = int_arg(&a[i].text)?;
                length = usize::try_from(n).ok();
            }
            other => {
                return fail(format!(
                    "bad option \"{other}\": must be -nocase or -length"
                ));
            }
        }
        i += 1;
    }
    match a.get(i..) {
        Some([x, y]) => Ok((nocase, length, x.text.as_str(), y.text.as_str())),
        _ => wrong_args(usage),
    }
}

fn compare(nocase: bool, length: Option<usize>, x: &str, y: &str) -> Ordering {
    let prep = |s: &str| -> Vec<char> {
        let it = s.chars().take(length.unwrap_or(usize::MAX));
        if nocase {
            it.flat_map(char::to_lowercase).collect()
        } else {
            it.collect()
        }
    };
    prep(x).cmp(&prep(y))
}

fn is_class(class: &str, s: &str) -> R<bool> {
    let all = |f: fn(&char) -> bool| s.chars().all(|c| f(&c));
    Ok(match class {
        "integer" | "wide" | "entier" => parse_int(s).is_some(),
        "int" => parse_int(s).is_some_and(|v| i32::try_from(v).is_ok()),
        "double" => parse_double(s).is_some(),
        "boolean" => {
            matches!(s.trim(), "0" | "1") || (parse_double(s).is_none() && str_bool(s).is_some())
        }
        "true" => str_bool(s) == Some(true) && (parse_double(s).is_none() || s == "1"),
        "false" => str_bool(s) == Some(false) && (parse_double(s).is_none() || s == "0"),
        "alpha" => all(|c| c.is_alphabetic()),
        "alnum" => all(|c| c.is_alphanumeric()),
        "digit" => all(char::is_ascii_digit),
        "space" => all(|c| c.is_whitespace()),
        "upper" => all(|c| c.is_uppercase()),
        "lower" => all(|c| c.is_lowercase()),
        "xdigit" => all(char::is_ascii_hexdigit),
        "wordchar" => all(|c| c.is_alphanumeric() || *c == '_'),
        "ascii" => all(char::is_ascii),
        "control" => all(|c| c.is_control()),
        "print" => all(|c| !c.is_control()),
        "graph" => all(|c| !c.is_control() && !c.is_whitespace()),
        "punct" => all(char::is_ascii_punctuation),
        "list" => parse_list(s).is_ok(),
        other => {
            return fail(format!(
                "bad class \"{other}\": must be alnum, alpha, ascii, boolean, control, digit, double, entier, false, graph, integer, list, lower, print, punct, space, true, upper, wide, wordchar, or xdigit"
            ));
        }
    })
}

fn trim_set(a: &[Value]) -> Option<Vec<char>> {
    a.get(1).map(|v| chars(&v.text))
}

fn trim_char(set: Option<&Vec<char>>, c: char) -> bool {
    set.map_or(c.is_whitespace() || c == '\0', |s| s.contains(&c))
}

fn case_map(a: &[Value], f: fn(&str) -> String, usage: &str) -> R {
    let Some(s) = a.first() else {
        return wrong_args(usage);
    };
    let c = chars(&s.text);
    let (first, last) = match a {
        [_] => (0, c.len().saturating_sub(1)),
        [_, f] => {
            let Some((x, _)) = range(&f.text, &f.text, c.len())? else {
                return Ok(s.text.clone());
            };
            (x, x)
        }
        [_, f, l] => match range(&f.text, &l.text, c.len())? {
            Some(r) => r,
            None => return Ok(s.text.clone()),
        },
        _ => return wrong_args(usage),
    };
    if c.is_empty() {
        return Ok(String::new());
    }
    let pre: String = c[..first].iter().collect();
    let mid: String = c[first..=last].iter().collect();
    let post: String = c[last + 1..].iter().collect();
    Ok(format!("{pre}{}{post}", f(&mid)))
}

fn totitle(s: &str) -> String {
    let mut it = s.chars();
    match it.next() {
        Some(c) => c
            .to_uppercase()
            .chain(it.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

/// The `string` command.
#[allow(clippy::too_many_lines)] // one flat dispatch over the subcommands
pub(crate) fn string(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((sub, a)) = a.split_first() else {
        return wrong_args("string subcommand ?arg ...?");
    };
    match sub.text.as_str() {
        "length" => match a {
            [s] => Ok(s.text.chars().count().to_string()),
            _ => wrong_args("string length string"),
        },
        "bytelength" => match a {
            [s] => Ok(s.text.len().to_string()),
            _ => wrong_args("string bytelength string"),
        },
        "index" => match a {
            [s, i] => {
                let c = chars(&s.text);
                let k = idx(&i.text, c.len())?;
                Ok(usize::try_from(k)
                    .ok()
                    .and_then(|k| c.get(k))
                    .map(char::to_string)
                    .unwrap_or_default())
            }
            _ => wrong_args("string index string charIndex"),
        },
        "range" => match a {
            [s, f, l] => {
                let c = chars(&s.text);
                Ok(match range(&f.text, &l.text, c.len())? {
                    Some((f, l)) => c[f..=l].iter().collect(),
                    None => String::new(),
                })
            }
            _ => wrong_args("string range string first last"),
        },
        "equal" => {
            let (nc, len, x, y) =
                cmp_args(a, "string equal ?-nocase? ?-length int? string1 string2")?;
            Ok(bool_str(compare(nc, len, x, y) == Ordering::Equal))
        }
        "compare" => {
            let (nc, len, x, y) =
                cmp_args(a, "string compare ?-nocase? ?-length int? string1 string2")?;
            Ok(match compare(nc, len, x, y) {
                Ordering::Less => "-1",
                Ordering::Equal => "0",
                Ordering::Greater => "1",
            }
            .to_owned())
        }
        "match" => match a {
            [p, s] => Ok(bool_str(glob_match(&p.text, &s.text, false))),
            [o, p, s] if o.text == "-nocase" => Ok(bool_str(glob_match(&p.text, &s.text, true))),
            _ => wrong_args("string match ?-nocase? pattern string"),
        },
        "tolower" => case_map(a, str::to_lowercase, "string tolower string ?first? ?last?"),
        "toupper" => case_map(a, str::to_uppercase, "string toupper string ?first? ?last?"),
        "totitle" => case_map(a, totitle, "string totitle string ?first? ?last?"),
        "trim" | "trimleft" | "trimright" => {
            let Some(s) = a.first().filter(|_| a.len() <= 2) else {
                return wrong_args(&format!("string {} string ?chars?", sub.text));
            };
            let set = trim_set(a);
            let f = |c: char| trim_char(set.as_ref(), c);
            Ok(match sub.text.as_str() {
                "trim" => s.text.trim_matches(f),
                "trimleft" => s.text.trim_start_matches(f),
                _ => s.text.trim_end_matches(f),
            }
            .to_owned())
        }
        "first" | "last" => {
            let (needle, hay, start) = match a {
                [n, h] => (n, h, None),
                [n, h, s] => (n, h, Some(s)),
                _ => {
                    return wrong_args(&format!(
                        "string {} needleString haystackString ?startIndex?",
                        sub.text
                    ));
                }
            };
            let h = chars(&hay.text);
            let n = chars(&needle.text);
            if n.is_empty() || n.len() > h.len() {
                return Ok("-1".into());
            }
            let positions = 0..=(h.len() - n.len());
            let found = if sub.text == "first" {
                let from = match start {
                    Some(s) => usize::try_from(idx(&s.text, h.len())?.max(0)).unwrap_or(0),
                    None => 0,
                };
                positions
                    .filter(|&p| p >= from)
                    .find(|&p| h[p..p + n.len()] == n[..])
            } else {
                let upto = match start {
                    Some(s) => idx(&s.text, h.len())?,
                    None => i64::try_from(h.len()).unwrap_or(i64::MAX),
                };
                positions
                    .rev()
                    .filter(|&p| i64::try_from(p).is_ok_and(|p| p <= upto))
                    .find(|&p| h[p..p + n.len()] == n[..])
            };
            Ok(found.map_or_else(|| "-1".to_owned(), |p| p.to_string()))
        }
        "map" => {
            let (nocase, m, s) = match a {
                [m, s] => (false, m, s),
                [o, m, s] if o.text == "-nocase" => (true, m, s),
                _ => return wrong_args("string map ?-nocase? charMap string"),
            };
            let pairs = parse_list(&m.text).or_else(fail)?;
            if pairs.len() % 2 != 0 {
                return fail("char map list unbalanced");
            }
            let fold = |s: &str| -> Vec<char> {
                if nocase {
                    s.chars().flat_map(char::to_lowercase).collect()
                } else {
                    s.chars().collect()
                }
            };
            let keys: Vec<(Vec<char>, &str)> = pairs
                .chunks(2)
                .filter_map(|kv| match kv {
                    [k, v] if !k.is_empty() => Some((fold(k), v.as_str())),
                    _ => None,
                })
                .collect();
            let src = chars(&s.text);
            let folded = fold(&s.text);
            let mut out = String::new();
            let mut i = 0;
            'outer: while i < src.len() {
                for (k, v) in &keys {
                    if folded.len() == src.len()
                        && i + k.len() <= folded.len()
                        && folded[i..i + k.len()] == k[..]
                    {
                        out.push_str(v);
                        it.check_len(out.len())?;
                        i += k.len();
                        continue 'outer;
                    }
                }
                out.push(src[i]);
                i += 1;
            }
            Ok(out)
        }
        "repeat" => match a {
            [s, n] => {
                let n = int_arg(&n.text)?;
                let n = usize::try_from(n.max(0)).unwrap_or(0);
                it.check_len(s.text.len().saturating_mul(n))?;
                Ok(s.text.repeat(n))
            }
            _ => wrong_args("string repeat string count"),
        },
        "replace" => {
            let (s, f, l, new) = match a {
                [s, f, l] => (s, f, l, ""),
                [s, f, l, n] => (s, f, l, n.text.as_str()),
                _ => return wrong_args("string replace string first last ?string?"),
            };
            let c = chars(&s.text);
            Ok(match range(&f.text, &l.text, c.len())? {
                Some((f, l)) => {
                    let mut out: String = c[..f].iter().collect();
                    out.push_str(new);
                    out.extend(&c[l + 1..]);
                    out
                }
                None => s.text.clone(),
            })
        }
        "reverse" => match a {
            [s] => Ok(s.text.chars().rev().collect()),
            _ => wrong_args("string reverse string"),
        },
        "cat" => {
            let mut out = String::new();
            for v in a {
                out.push_str(&v.text);
                it.check_len(out.len())?;
            }
            Ok(out)
        }
        "is" => {
            let usage = "string is class ?-strict? ?-failindex var? str";
            let Some((class, rest)) = a.split_first() else {
                return wrong_args(usage);
            };
            let mut strict = false;
            let mut i = 0;
            while i + 1 < rest.len() {
                match rest[i].text.as_str() {
                    "-strict" => strict = true,
                    "-failindex" => {
                        return fail("string is -failindex is not supported in the sandbox");
                    }
                    other => {
                        return fail(format!(
                            "bad option \"{other}\": must be -strict or -failindex"
                        ));
                    }
                }
                i += 1;
            }
            let Some(s) = rest.get(i).filter(|_| i + 1 == rest.len()) else {
                return wrong_args(usage);
            };
            if s.text.is_empty() {
                is_class(&class.text, "")?;
                return Ok(bool_str(!strict));
            }
            Ok(bool_str(is_class(&class.text, &s.text)?))
        }
        other => fail(format!(
            "unknown or ambiguous subcommand \"{other}\": must be bytelength, cat, compare, equal, first, index, is, last, length, map, match, range, repeat, replace, reverse, tolower, totitle, toupper, trim, trimleft, or trimright"
        )),
    }
}
