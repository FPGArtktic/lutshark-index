// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Tcl list syntax, list indices, numbers and glob matching.
//!
//! Pure string functions without interpreter state. Lists follow the Tcl
//! 8.6 rules: elements are separated by whitespace and may be braced,
//! quoted or bare; [`format_list`] produces the canonical form that
//! [`parse_list`] reads back unchanged.
//!
//! # Invariants
//!
//! * `parse_list(&format_list(v)) == Ok(v)` for every vector of strings.
//! * Spans returned by [`parse_list_spans`] are byte ranges into the input
//!   and are only present when the raw text equals the element value.

use std::fmt::Write as _;

use super::parser::backslash;

fn is_list_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// A list element and the raw range it was read from, if literal.
pub(crate) type SpannedElement = (String, Option<(usize, usize)>);

/// Splits a Tcl list into its elements.
///
/// # Errors
///
/// Returns a Tcl error message for malformed lists (unbalanced braces or
/// quotes, garbage after a closing brace or quote).
pub(crate) fn parse_list(s: &str) -> Result<Vec<String>, String> {
    Ok(parse_list_spans(s)?.into_iter().map(|(e, _)| e).collect())
}

/// Like [`parse_list`], also returning the literal source range of each
/// element.
///
/// # Errors
///
/// As [`parse_list`].
pub(crate) fn parse_list_spans(s: &str) -> Result<Vec<SpannedElement>, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    loop {
        while b.get(i).copied().is_some_and(is_list_space) {
            i += 1;
        }
        let Some(&c) = b.get(i) else {
            return Ok(out);
        };
        match c {
            b'{' => {
                let start = i + 1;
                let mut level = 1usize;
                i += 1;
                loop {
                    match b.get(i) {
                        None => return Err("unmatched open brace in list".into()),
                        Some(b'{') => level += 1,
                        Some(b'}') => {
                            level -= 1;
                            if level == 0 {
                                break;
                            }
                        }
                        Some(b'\\') => i += 1,
                        Some(_) => {}
                    }
                    i += 1;
                }
                let end = i;
                i += 1;
                after_element(b, i, "braces")?;
                let text = s.get(start..end).unwrap_or_default().to_owned();
                out.push((text, Some((start, end))));
            }
            b'"' => {
                i += 1;
                let start = i;
                let mut text = String::new();
                let mut literal = true;
                loop {
                    match b.get(i) {
                        None => return Err("unmatched open quote in list".into()),
                        Some(b'"') => break,
                        Some(b'\\') => {
                            let (r, n) = backslash(&s[i..]);
                            text.push_str(&r);
                            i += n;
                            literal = false;
                        }
                        Some(_) => {
                            let ch = s[i..].chars().next().unwrap_or(' ');
                            text.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                }
                let end = i;
                i += 1;
                after_element(b, i, "quotes")?;
                out.push((text, literal.then_some((start, end))));
            }
            _ => {
                let start = i;
                let mut text = String::new();
                let mut literal = true;
                while let Some(&c) = b.get(i) {
                    if is_list_space(c) {
                        break;
                    }
                    if c == b'\\' {
                        let (r, n) = backslash(&s[i..]);
                        text.push_str(&r);
                        i += n;
                        literal = false;
                    } else {
                        let ch = s[i..].chars().next().unwrap_or(' ');
                        text.push(ch);
                        i += ch.len_utf8();
                    }
                }
                out.push((text, literal.then_some((start, i))));
            }
        }
    }
}

fn after_element(b: &[u8], i: usize, what: &str) -> Result<(), String> {
    match b.get(i) {
        None => Ok(()),
        Some(&c) if is_list_space(c) => Ok(()),
        Some(&c) => Err(format!(
            "list element in {what} followed by \"{}\" instead of space",
            char::from(c)
        )),
    }
}

/// Quotes one element so that it reads back as itself in a list.
pub(crate) fn quote_element(e: &str, first: bool) -> String {
    if e.is_empty() {
        return "{}".to_owned();
    }
    let mut special = first && e.starts_with('#');
    let mut can_brace = true;
    let mut level = 0i64;
    let b = e.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => {
                special = true;
                level += 1;
            }
            b'}' => {
                special = true;
                level -= 1;
                if level < 0 {
                    can_brace = false;
                }
            }
            b'\\' => {
                special = true;
                match b.get(i + 1) {
                    None | Some(b'\n') => can_brace = false,
                    Some(_) => i += 1,
                }
            }
            b'[' | b']' | b'$' | b'"' | b';' | b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => {
                special = true;
            }
            _ => {}
        }
        i += 1;
    }
    if level != 0 {
        can_brace = false;
    }
    if !special {
        return e.to_owned();
    }
    if can_brace {
        return format!("{{{e}}}");
    }
    let mut out = String::with_capacity(e.len() * 2);
    for ch in e.chars() {
        match ch {
            '{' | '}' | '[' | ']' | '$' | '"' | ';' | '\\' | ' ' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\x0b' => out.push_str("\\v"),
            '\x0c' => out.push_str("\\f"),
            _ => out.push(ch),
        }
    }
    if first && out.starts_with('#') {
        out.insert(0, '\\');
    }
    out
}

/// Builds a canonical Tcl list from elements.
pub(crate) fn format_list<S: AsRef<str>>(items: &[S]) -> String {
    let mut out = String::new();
    for (i, e) in items.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&quote_element(e.as_ref(), i == 0));
    }
    out
}

/// Parses a Tcl integer: optional sign, then decimal, `0x` hex, `0o` or
/// leading-zero octal, or `0b` binary; surrounding whitespace allowed.
pub(crate) fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if rest.is_empty() {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    let (radix, digits) = if let Some(d) = lower.strip_prefix("0x") {
        (16, d.to_owned())
    } else if let Some(d) = lower.strip_prefix("0b") {
        (2, d.to_owned())
    } else if let Some(d) = lower.strip_prefix("0o") {
        (8, d.to_owned())
    } else if lower.len() > 1 && lower.starts_with('0') {
        (8, lower[1..].to_owned())
    } else {
        (10, lower)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let mag = u64::from_str_radix(&digits, radix).ok()?;
    if neg {
        if mag == 1u64 << 63 {
            Some(i64::MIN)
        } else {
            i64::try_from(mag).ok().map(|v| -v)
        }
    } else {
        i64::try_from(mag).ok()
    }
}

/// Parses a Tcl floating-point number (also accepts integers).
pub(crate) fn parse_double(s: &str) -> Option<f64> {
    if let Some(i) = parse_int(s) {
        #[allow(clippy::cast_precision_loss)] // Tcl converts the same way
        return Some(i as f64);
    }
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    let lower = t.to_ascii_lowercase();
    let body = lower.trim_start_matches(['+', '-']);
    if body.is_empty() || !body.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return match body {
            "inf" | "infinity" | "nan" => lower.parse().ok(),
            _ => None,
        };
    }
    t.parse().ok()
}

/// Formats a double the way Tcl 8.6 does with `tcl_precision` 0: the
/// shortest representation that reads back exactly, always with a `.` or
/// an exponent; exponent form below 1e-4 and from 1e17 on (`e%+d`).
pub(crate) fn format_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Inf" } else { "-Inf" }.to_owned();
    }
    let sci = format!("{x:e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (neg, mant) = mant.strip_prefix('-').map_or((false, mant), |m| (true, m));
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if !(-4..17).contains(&exp) {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let sign = if exp < 0 { '-' } else { '+' };
        let _ = write!(out, "e{sign}{}", exp.abs());
        return out;
    }
    let n = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(&digits);
    } else if exp + 1 >= n {
        out.push_str(&digits);
        for _ in 0..(exp + 1 - n) {
            out.push('0');
        }
        out.push_str(".0");
    } else {
        let split = usize::try_from(exp + 1).unwrap_or(0);
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    }
    out
}

/// Resolves a Tcl index (`N`, `end`, `end-N`, `end+N`, `N+M`, `N-M`)
/// against a list or string of length `len`. The result may be out of
/// range; callers decide what that means.
///
/// # Errors
///
/// Returns a Tcl error message for malformed indices.
pub(crate) fn parse_index(s: &str, len: usize) -> Result<i64, String> {
    let bad = || format!("bad index \"{s}\": must be integer?[+-]integer? or end?[+-]integer?");
    let len = i64::try_from(len).map_err(|_| bad())?;
    let t = s.trim();
    let (base, rest) = if let Some(r) = t.strip_prefix("end") {
        (len - 1, r)
    } else {
        let cut = t
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c == '+' || c == '-')
            .map_or(t.len(), |(i, _)| i);
        (parse_int(&t[..cut]).ok_or_else(bad)?, &t[cut..])
    };
    if rest.is_empty() {
        return Ok(base);
    }
    let off = match rest.as_bytes().first() {
        Some(b'+') => parse_int(&rest[1..]),
        Some(b'-') => parse_int(&rest[1..]).and_then(i64::checked_neg),
        _ => None,
    }
    .ok_or_else(bad)?;
    base.checked_add(off).ok_or_else(bad)
}

/// Tcl glob matching (`*`, `?`, `[a-z]`, `\x`), as used by `string match`.
pub(crate) fn glob_match(pattern: &str, text: &str, nocase: bool) -> bool {
    let fold = |s: &str| -> Vec<char> {
        if nocase {
            s.chars().flat_map(char::to_lowercase).collect()
        } else {
            s.chars().collect()
        }
    };
    let p = fold(pattern);
    let t = fold(text);
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    while pi < p.len() && p[pi] == '*' {
                        pi += 1;
                    }
                    if pi == p.len() {
                        return true;
                    }
                    star = Some((pi, ti));
                    continue;
                }
                '?' => {
                    pi += 1;
                    ti += 1;
                    continue;
                }
                '[' => {
                    if let Some((ok, next)) = class_match(&p, pi, t[ti])
                        && ok
                    {
                        pi = next;
                        ti += 1;
                        continue;
                    }
                }
                '\\' if pi + 1 < p.len() => {
                    if p[pi + 1] == t[ti] {
                        pi += 2;
                        ti += 1;
                        continue;
                    }
                }
                c => {
                    if c == t[ti] {
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                }
            }
        }
        match star {
            Some((sp, st)) => {
                pi = sp;
                ti = st + 1;
                star = Some((sp, st + 1));
            }
            None => return false,
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Matches `c` against the class starting at `p[at] == '['`. Returns the
/// result and the index after the class, or `None` if unterminated.
fn class_match(p: &[char], at: usize, c: char) -> Option<(bool, usize)> {
    let mut i = at + 1;
    let mut ok = false;
    while i < p.len() && p[i] != ']' {
        let mut lo = p[i];
        if lo == '\\' && i + 1 < p.len() {
            i += 1;
            lo = p[i];
        }
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            let hi = p[i + 2];
            let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            if (a..=b).contains(&c) {
                ok = true;
            }
            i += 3;
        } else {
            if lo == c {
                ok = true;
            }
            i += 1;
        }
    }
    (i < p.len()).then_some((ok, i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lists() {
        assert_eq!(parse_list("a b  c").unwrap(), vec!["a", "b", "c"]);
        assert_eq!(
            parse_list(" {a b} \"c d\" e\\ f {}").unwrap(),
            vec!["a b", "c d", "e f", ""]
        );
        assert_eq!(parse_list("{a {b c}} d").unwrap(), vec!["a {b c}", "d"]);
        assert_eq!(
            parse_list("key[0] key[1]").unwrap(),
            vec!["key[0]", "key[1]"]
        );
        assert!(parse_list("{a").is_err());
        assert!(parse_list("\"a").is_err());
        assert!(parse_list("{a}b").is_err());
        assert_eq!(parse_list("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn spans_point_at_literal_text() {
        let s = "a {b c} \\x41";
        let v = parse_list_spans(s).unwrap();
        assert_eq!(v[0].1, Some((0, 1)));
        assert_eq!(&s[3..6], "b c");
        assert_eq!(v[1].1, Some((3, 6)));
        assert_eq!(v[2], ("A".to_owned(), None));
    }

    #[test]
    fn formats_lists_canonically() {
        assert_eq!(
            format_list(&["a", "b c", "", "key[0]"]),
            "a {b c} {} {key[0]}"
        );
        assert_eq!(format_list(&["#x", "#y"]), "{#x} #y");
        assert_eq!(format_list(&["a}b"]), "a\\}b");
        assert_eq!(format_list(&["x\\"]), "x\\\\");
        for v in [
            vec!["a{", "}", "\\", "x y", "\"q\"", "$v", "[c]", "a\nb", "#c"],
            vec!["{a b}", "{", "\\\n"],
        ] {
            let l = format_list(&v);
            assert_eq!(parse_list(&l).unwrap(), v, "{l}");
        }
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_int("42"), Some(42));
        assert_eq!(parse_int(" -0x1F "), Some(-31));
        assert_eq!(parse_int("0b101"), Some(5));
        assert_eq!(parse_int("017"), Some(15));
        assert_eq!(parse_int("08"), None);
        assert_eq!(parse_int("1.5"), None);
        assert_eq!(parse_int("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(parse_int("9223372036854775808"), None);
        assert_eq!(parse_double("20.000"), Some(20.0));
        assert_eq!(parse_double(".5e1"), Some(5.0));
        assert_eq!(parse_double("abc"), None);
        assert!(parse_double("Inf").unwrap().is_infinite());
    }

    #[test]
    fn doubles_format_like_tcl() {
        assert_eq!(format_double(20.0), "20.0");
        assert_eq!(format_double(0.1), "0.1");
        assert_eq!(format_double(-2.5), "-2.5");
        assert_eq!(format_double(1e20), "1e+20");
        assert_eq!(format_double(1.5e-7), "1.5e-7");
        assert_eq!(format_double(1e-5), "1e-5");
        assert_eq!(format_double(1e16), "10000000000000000.0");
        assert_eq!(format_double(0.0001), "0.0001");
        assert_eq!(format_double(123_456.789), "123456.789");
        assert_eq!(format_double(f64::INFINITY), "Inf");
    }

    #[test]
    fn indices() {
        assert_eq!(parse_index("end", 5), Ok(4));
        assert_eq!(parse_index("end-1", 5), Ok(3));
        assert_eq!(parse_index("end+1", 5), Ok(5));
        assert_eq!(parse_index("2", 5), Ok(2));
        assert_eq!(parse_index("1+2", 5), Ok(3));
        assert_eq!(parse_index("-1", 5), Ok(-1));
        assert!(parse_index("foo", 5).is_err());
    }

    #[test]
    fn glob() {
        assert!(glob_match("key[*]", "key*", false));
        assert!(!glob_match("key[*]", "key[", false));
        assert!(glob_match("key\\[*\\]", "key[3]", false));
        assert!(glob_match("*", "", false));
        assert!(glob_match("a*b?c", "aXXbYc", false));
        assert!(!glob_match("a*b?c", "aXXbc", false));
        assert!(glob_match("[a-c]x", "bx", false));
        assert!(!glob_match("[a-c]x", "dx", false));
        assert!(glob_match("ABC*", "abcdef", true));
        assert!(glob_match("*a*a*a*", "xaxaxax", false));
    }
}
