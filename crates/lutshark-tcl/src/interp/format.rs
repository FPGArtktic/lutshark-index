// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! `format` and `scan`.
//!
//! Supported conversions: `%d %i %u %x %X %o %b %c %s %f %e %E %g %G %%`
//! with flags `- + space 0 #`, width and precision (also `*`) and the size
//! modifiers `h l ll L j z t q`. Without a size modifier, integers are
//! truncated to 32 bits as in Tcl 8.6.
//!
//! # Invariants
//!
//! * Width and precision are checked against the memory limit before any
//!   padding is generated; the result is checked after every field.

use super::builtins::int_arg;
use super::list::{format_list, parse_double, parse_int};
use super::{Interp, R, Value, fail, wrong_args};

#[allow(clippy::struct_excessive_bools)] // the five independent printf flags
#[derive(Default, Clone, Copy)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    zero: bool,
    alt: bool,
    width: usize,
    precision: Option<usize>,
    wide: bool,
}

fn truncate32(v: i64) -> i64 {
    let b = v.to_le_bytes();
    i64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn unsigned(v: i64, wide: bool) -> u64 {
    if wide {
        u64::from_le_bytes(v.to_le_bytes())
    } else {
        let b = v.to_le_bytes();
        u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn pad(out: &mut String, sign: &str, body: &str, spec: Spec, numeric: bool) {
    let len = sign.chars().count() + body.chars().count();
    let fill = spec.width.saturating_sub(len);
    if spec.left {
        out.push_str(sign);
        out.push_str(body);
        out.extend(std::iter::repeat_n(' ', fill));
    } else if spec.zero && numeric {
        out.push_str(sign);
        out.extend(std::iter::repeat_n('0', fill));
        out.push_str(body);
    } else {
        out.extend(std::iter::repeat_n(' ', fill));
        out.push_str(sign);
        out.push_str(body);
    }
}

fn sign_of(neg: bool, spec: Spec) -> &'static str {
    if neg {
        "-"
    } else if spec.plus {
        "+"
    } else if spec.space {
        " "
    } else {
        ""
    }
}

/// C-style `%e` body for a non-negative finite value.
fn sci(x: f64, prec: usize, upper: bool) -> String {
    let s = format!("{x:.prec$e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    let sign = if e < 0 { '-' } else { '+' };
    format!("{m}{}{sign}{:02}", if upper { 'E' } else { 'e' }, e.abs())
}

fn strip_zeros(s: &str) -> String {
    if !s.contains('.') {
        return s.to_owned();
    }
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// C-style `%g` body for a non-negative finite value.
fn gfmt(x: f64, prec: usize, alt: bool, upper: bool) -> String {
    let p = prec.max(1);
    let probe = format!("{x:.*e}", p - 1);
    let exp: i64 = probe
        .split_once('e')
        .and_then(|(_, e)| e.parse().ok())
        .unwrap_or(0);
    let p_i = i64::try_from(p).unwrap_or(i64::MAX);
    if exp < -4 || exp >= p_i {
        let s = sci(x, p - 1, upper);
        if alt {
            return s;
        }
        let (m, e) = s.split_at(s.find(['e', 'E']).unwrap_or(s.len()));
        return format!("{}{e}", strip_zeros(m));
    }
    let decimals = usize::try_from(p_i - 1 - exp).unwrap_or(0);
    let s = format!("{x:.decimals$}");
    if alt { s } else { strip_zeros(&s) }
}

fn float_body(x: f64, conv: char, spec: Spec) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return "Inf".to_owned();
    }
    let prec = spec.precision.unwrap_or(6);
    match conv {
        'f' => {
            let s = format!("{x:.prec$}");
            if spec.alt && prec == 0 { s + "." } else { s }
        }
        'e' | 'E' => sci(x, prec, conv == 'E'),
        _ => gfmt(x, prec, spec.alt, conv == 'G'),
    }
}

/// `format formatString ?arg ...?`
#[allow(clippy::too_many_lines)] // a single printf-style state machine
pub(crate) fn format_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let Some((fmt, args)) = a.split_first() else {
        return wrong_args("format formatString ?arg ...?");
    };
    let f: Vec<char> = fmt.text.chars().collect();
    let mut out = String::new();
    let mut next_arg = 0usize;
    let mut i = 0;
    let mut take = |what: &str| -> R<&Value> {
        let v = args.get(next_arg);
        next_arg += 1;
        v.map_or_else(
            || {
                fail(format!(
                    "not enough arguments for all format specifiers ({what})"
                ))
            },
            Ok,
        )
    };
    while i < f.len() {
        let c = f[i];
        i += 1;
        if c != '%' {
            out.push(c);
            continue;
        }
        if f.get(i) == Some(&'%') {
            out.push('%');
            i += 1;
            continue;
        }
        let mut spec = Spec::default();
        while let Some(&fl) = f.get(i) {
            match fl {
                '-' => spec.left = true,
                '+' => spec.plus = true,
                ' ' => spec.space = true,
                '0' => spec.zero = true,
                '#' => spec.alt = true,
                _ => break,
            }
            i += 1;
        }
        if f.get(i) == Some(&'*') {
            i += 1;
            let w = int_arg(&take("width")?.text)?;
            if w < 0 {
                spec.left = true;
            }
            spec.width = usize::try_from(w.unsigned_abs()).unwrap_or(usize::MAX);
        } else {
            let s = i;
            while f.get(i).is_some_and(char::is_ascii_digit) {
                i += 1;
            }
            let digits: String = f[s..i].iter().collect();
            spec.width = if digits.is_empty() {
                0
            } else {
                digits.parse().unwrap_or(usize::MAX)
            };
        }
        if f.get(i) == Some(&'.') {
            i += 1;
            if f.get(i) == Some(&'*') {
                i += 1;
                let p = int_arg(&take("precision")?.text)?;
                spec.precision = Some(usize::try_from(p.max(0)).unwrap_or(0));
            } else {
                let s = i;
                while f.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                let digits: String = f[s..i].iter().collect();
                spec.precision = Some(digits.parse().unwrap_or(usize::MAX));
            }
        }
        it.check_len(spec.width)?;
        it.check_len(spec.precision.unwrap_or(0))?;
        while let Some(&m) = f.get(i) {
            match m {
                'h' => {}
                'l' | 'L' | 'j' | 'z' | 't' | 'q' => spec.wide = true,
                _ => break,
            }
            i += 1;
        }
        let Some(&conv) = f.get(i) else {
            return fail("format string ended in middle of field specifier");
        };
        i += 1;
        match conv {
            'd' | 'i' => {
                let mut v = int_arg(&take("integer")?.text)?;
                if !spec.wide {
                    v = truncate32(v);
                }
                let mut digits = v.unsigned_abs().to_string();
                if let Some(p) = spec.precision
                    && digits.len() < p
                {
                    digits = "0".repeat(p - digits.len()) + &digits;
                }
                let numeric = spec.precision.is_none();
                pad(&mut out, sign_of(v < 0, spec), &digits, spec, numeric);
            }
            'u' | 'x' | 'X' | 'o' | 'b' => {
                let v = unsigned(int_arg(&take("integer")?.text)?, spec.wide);
                let mut digits = match conv {
                    'u' => v.to_string(),
                    'x' => format!("{v:x}"),
                    'X' => format!("{v:X}"),
                    'o' => format!("{v:o}"),
                    _ => format!("{v:b}"),
                };
                if let Some(p) = spec.precision
                    && digits.len() < p
                {
                    digits = "0".repeat(p - digits.len()) + &digits;
                }
                let prefix = match (spec.alt && v != 0, conv) {
                    (true, 'x') => "0x",
                    (true, 'X') => "0X",
                    (true, 'o') => "0",
                    (true, 'b') => "0b",
                    _ => "",
                };
                let numeric = spec.precision.is_none();
                pad(&mut out, prefix, &digits, spec, numeric);
            }
            'c' => {
                let v = int_arg(&take("character")?.text)?;
                let ch = u32::try_from(v)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}');
                pad(&mut out, "", &ch.to_string(), spec, false);
            }
            's' => {
                let v = take("string")?;
                let body: String = match spec.precision {
                    Some(p) => v.text.chars().take(p).collect(),
                    None => v.text.clone(),
                };
                pad(&mut out, "", &body, spec, false);
            }
            'f' | 'e' | 'E' | 'g' | 'G' => {
                let t = &take("number")?.text;
                let Some(x) = parse_double(t) else {
                    return fail(format!("expected floating-point number but got \"{t}\""));
                };
                let body = float_body(x.abs(), conv, spec);
                pad(
                    &mut out,
                    sign_of(x.is_sign_negative() && !x.is_nan(), spec),
                    &body,
                    spec,
                    x.is_finite(),
                );
            }
            other => return fail(format!("bad field specifier \"{other}\"")),
        }
        it.check_len(out.len())?;
    }
    Ok(out)
}

/// One converted `scan` field.
enum Field {
    Int(i64),
    Str(String),
    Dbl(f64),
}

/// `scan string format ?varName ...?`
#[allow(clippy::too_many_lines)] // a single scanf-style state machine
pub(crate) fn scan_cmd(it: &mut Interp<'_>, a: &[Value]) -> R {
    let [input, fmt, vars @ ..] = a else {
        return wrong_args("scan string format ?varName ...?");
    };
    let s: Vec<char> = input.text.chars().collect();
    let f: Vec<char> = fmt.text.chars().collect();
    let mut fields: Vec<Option<Field>> = Vec::new();
    let (mut si, mut fi) = (0usize, 0usize);
    let mut converted = 0usize;
    let mut eof_before_first = false;
    'fmt: while fi < f.len() {
        let c = f[fi];
        fi += 1;
        if c.is_whitespace() {
            while s.get(si).is_some_and(|c| c.is_whitespace()) {
                si += 1;
            }
            continue;
        }
        if c != '%' || f.get(fi) == Some(&'%') {
            if c == '%' {
                fi += 1;
            }
            if s.get(si) == Some(&c) {
                si += 1;
                continue;
            }
            break;
        }
        let suppress = f.get(fi) == Some(&'*');
        if suppress {
            fi += 1;
        }
        let ws = fi;
        while f.get(fi).is_some_and(char::is_ascii_digit) {
            fi += 1;
        }
        let width: String = f[ws..fi].iter().collect();
        let width = width.parse::<usize>().ok().filter(|&w| w > 0);
        while matches!(f.get(fi), Some('h' | 'l' | 'L')) {
            fi += 1;
        }
        let Some(&conv) = f.get(fi) else {
            return fail("unterminated format specifier");
        };
        fi += 1;
        if conv != 'c' && conv != 'n' {
            while s.get(si).is_some_and(|c| c.is_whitespace()) {
                si += 1;
            }
        }
        if si >= s.len() && conv != 'n' {
            if converted == 0 {
                eof_before_first = true;
            }
            break 'fmt;
        }
        let max = width.unwrap_or(usize::MAX);
        let field = match conv {
            'n' => Some(Field::Int(i64::try_from(si).unwrap_or(i64::MAX))),
            'c' => {
                let ch = s[si];
                si += 1;
                Some(Field::Int(i64::from(u32::from(ch))))
            }
            's' => {
                let start = si;
                while si < s.len() && si - start < max && !s[si].is_whitespace() {
                    si += 1;
                }
                Some(Field::Str(s[start..si].iter().collect()))
            }
            'd' | 'u' | 'x' | 'o' | 'i' => {
                let radix = match conv {
                    'x' => 16,
                    'o' => 8,
                    _ => 10,
                };
                let start = si;
                if matches!(s.get(si), Some('+' | '-')) && si - start < max {
                    si += 1;
                }
                if conv == 'x'
                    && s.get(si) == Some(&'0')
                    && matches!(s.get(si + 1), Some('x' | 'X'))
                {
                    si += 2;
                }
                let ds = si;
                while si < s.len() && si - start < max && s[si].is_digit(radix) {
                    si += 1;
                }
                if si == ds {
                    break 'fmt;
                }
                let digits: String = s[ds..si].iter().collect();
                let neg = s.get(start) == Some(&'-');
                let v = i64::from_str_radix(&digits, radix)
                    .ok()
                    .map(|v| if neg { -v } else { v })
                    .or_else(|| parse_int(&digits));
                v.map(Field::Int)
            }
            'f' | 'e' | 'g' | 'E' | 'G' => {
                let start = si;
                let mut j = si;
                if matches!(s.get(j), Some('+' | '-')) {
                    j += 1;
                }
                while s.get(j).is_some_and(char::is_ascii_digit) {
                    j += 1;
                }
                if s.get(j) == Some(&'.') {
                    j += 1;
                    while s.get(j).is_some_and(char::is_ascii_digit) {
                        j += 1;
                    }
                }
                if matches!(s.get(j), Some('e' | 'E')) {
                    let mut k = j + 1;
                    if matches!(s.get(k), Some('+' | '-')) {
                        k += 1;
                    }
                    if s.get(k).is_some_and(char::is_ascii_digit) {
                        while s.get(k).is_some_and(char::is_ascii_digit) {
                            k += 1;
                        }
                        j = k;
                    }
                }
                let j = j.min(start.saturating_add(max));
                let text: String = s[start..j].iter().collect();
                let Some(v) = parse_double(&text) else {
                    break 'fmt;
                };
                si = j;
                Some(Field::Dbl(v))
            }
            other => return fail(format!("bad scan conversion character \"{other}\"")),
        };
        if !suppress {
            if field.is_some() {
                converted += 1;
            }
            fields.push(field);
        }
    }
    let render = |f: &Field| match f {
        Field::Int(i) => i.to_string(),
        Field::Str(s) => s.clone(),
        Field::Dbl(d) => super::list::format_double(*d),
    };
    let specs = count_specs(&f);
    fields.resize_with(specs.max(fields.len()), || None);
    let at_eof = eof_before_first && converted == 0;
    if vars.is_empty() {
        if at_eof {
            return Ok(String::new());
        }
        let out: Vec<String> = fields
            .iter()
            .map(|f| f.as_ref().map(render).unwrap_or_default())
            .collect();
        return Ok(format_list(&out));
    }
    if vars.len() != specs {
        return fail("different numbers of variable names and field specifiers");
    }
    for (v, f) in vars.iter().zip(&fields) {
        if let Some(f) = f {
            it.set_var(&v.text, render(f))?;
        }
    }
    Ok(if at_eof {
        "-1".to_owned()
    } else {
        converted.to_string()
    })
}

/// Number of assigning conversions (`%` not followed by `%` or `*`).
fn count_specs(f: &[char]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < f.len() {
        if f[i] == '%' {
            match f.get(i + 1) {
                Some('%') => i += 1,
                Some('*') => {}
                _ => n += 1,
            }
        }
        i += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_bodies() {
        let s = Spec::default();
        assert_eq!(
            float_body(
                1.23456,
                'f',
                Spec {
                    precision: Some(2),
                    ..s
                }
            ),
            "1.23"
        );
        assert_eq!(float_body(1234.5, 'e', s), "1.234500e+03");
        assert_eq!(float_body(0.0001, 'g', s), "0.0001");
        assert_eq!(float_body(1e-5, 'g', s), "1e-05");
        assert_eq!(float_body(123_456_789.0, 'g', s), "1.23457e+08");
        assert_eq!(float_body(20.0, 'g', s), "20");
        assert_eq!(float_body(2.5, 'G', Spec { alt: true, ..s }), "2.50000");
    }

    #[test]
    fn integer_truncation() {
        assert_eq!(truncate32(4_294_967_297), 1);
        assert_eq!(unsigned(-1, false), 0xffff_ffff);
        assert_eq!(unsigned(-1, true), u64::MAX);
    }
}
