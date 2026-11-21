// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Lexer for Platform Designer XML (`.qsys`, `.ip`), for syntax
//! highlighting only.
//!
//! Element names are keywords, attribute names directives. In the
//! attributes that hold names of instances, interfaces, component types and
//! connection end points ([`LINKED`]) every name is an identifier, so the
//! file view links it to its identifier page; every other attribute value
//! is a string. Nothing is indexed from here: the cross-references of
//! these files come from the Platform Designer frontend (`lutshark-qsys`).
//!
//! The tokens cover the whole text, malformed or not.

use crate::token::{Cursor, Tok, TokKind};

/// `(element, attribute)` pairs whose value holds names (sorted).
pub const LINKED: &[(&str, &str)] = &[
    ("connection", "end"),
    ("connection", "start"),
    ("interface", "internal"),
    ("interface", "name"),
    ("module", "kind"),
    ("module", "name"),
    ("system", "name"),
];

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.')
}

fn push(out: &mut Vec<Tok>, kind: TokKind, start: usize, end: usize) {
    if end > start {
        out.push(Tok { kind, start, end });
    }
}

/// Tokens of `src`.
#[must_use]
pub fn lex(src: &str) -> Vec<Tok> {
    let mut c = Cursor::new(src);
    let mut out = Vec::new();
    while c.pos < src.len() {
        let start = c.pos;
        if c.starts_with("<!--") {
            c.skip_past("-->");
            push(&mut out, TokKind::Comment, start, c.pos);
        } else if c.starts_with("<![CDATA[") {
            c.skip_past("]]>");
            push(&mut out, TokKind::Str, start, c.pos);
        } else if c.starts_with("<?") {
            c.skip_past("?>");
            push(&mut out, TokKind::Directive, start, c.pos);
        } else if c.starts_with("<!") {
            c.skip_past(">");
            push(&mut out, TokKind::Directive, start, c.pos);
        } else if c.starts_with("<") {
            tag(&mut c, &mut out);
        } else {
            match src.get(start..).and_then(|r| r.find('<')) {
                Some(i) => c.pos = start + i,
                None => c.pos = src.len(),
            }
            let text = src.get(start..c.pos).unwrap_or("");
            let kind = if text.trim().is_empty() {
                TokKind::Space
            } else {
                TokKind::Punct
            };
            push(&mut out, kind, start, c.pos);
        }
    }
    out
}

fn tag(c: &mut Cursor<'_>, out: &mut Vec<Tok>) {
    let src = c.src;
    let start = c.pos;
    c.bump();
    if c.peek() == Some('/') {
        c.bump();
    }
    push(out, TokKind::Punct, start, c.pos);
    let name_start = c.pos;
    c.eat_while(is_name_char);
    let element = src.get(name_start..c.pos).unwrap_or("");
    push(out, TokKind::Keyword, name_start, c.pos);
    let mut attribute = "";
    while let Some(ch) = c.peek() {
        let start = c.pos;
        if ch == '<' {
            // Malformed: let the caller start over.
            break;
        }
        if ch == '>' || (ch == '/' && c.peek2() == Some('>')) {
            c.skip_past(">");
            push(out, TokKind::Punct, start, c.pos);
            break;
        }
        if ch.is_whitespace() {
            c.eat_while(char::is_whitespace);
            push(out, TokKind::Space, start, c.pos);
        } else if is_name_char(ch) {
            c.eat_while(is_name_char);
            attribute = src.get(start..c.pos).unwrap_or("");
            push(out, TokKind::Directive, start, c.pos);
        } else if ch == '"' || ch == '\'' {
            let linked = LINKED.binary_search(&(element, attribute)).is_ok();
            value(c, out, ch, linked);
        } else {
            c.bump();
            push(out, TokKind::Punct, start, c.pos);
        }
    }
}

fn value(c: &mut Cursor<'_>, out: &mut Vec<Tok>, quote: char, linked: bool) {
    let src = c.src;
    let start = c.pos;
    c.bump();
    let body = c.pos;
    let end = src
        .get(body..)
        .and_then(|r| r.find(quote))
        .map_or(src.len(), |i| body + i);
    let text = src.get(body..end).unwrap_or("");
    if !linked || text.starts_with('$') {
        c.pos = end;
        c.bump();
        push(out, TokKind::Str, start, c.pos);
        return;
    }
    push(out, TokKind::Punct, start, body);
    let mut p = Cursor { src, pos: body };
    while p.pos < end {
        let s = p.pos;
        let Some(ch) = p.peek() else { break };
        let kind = if ch.is_alphabetic() || ch == '_' {
            p.eat_while(|x| x.is_alphanumeric() || x == '_');
            TokKind::Ident
        } else if ch.is_ascii_digit() {
            p.eat_while(|x| x.is_alphanumeric() || x == '_');
            TokKind::Number
        } else {
            p.bump();
            TokKind::Punct
        };
        p.pos = p.pos.min(end);
        push(out, kind, s, p.pos);
    }
    c.pos = end;
    if c.peek() == Some(quote) {
        c.bump();
        push(out, TokKind::Punct, end, c.pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(src: &str) -> Vec<(TokKind, &str)> {
        lex(src)
            .iter()
            .filter(|t| t.kind != TokKind::Space)
            .map(|t| (t.kind, t.text(src)))
            .collect()
    }

    #[test]
    fn linked_is_sorted() {
        assert!(LINKED.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn names_in_linked_attributes_are_identifiers() {
        let src = "<connection kind=\"clock\" start=\"clk_0.clk\" end=\"m.clk\" />";
        assert_eq!(
            toks(src),
            [
                (TokKind::Punct, "<"),
                (TokKind::Keyword, "connection"),
                (TokKind::Directive, "kind"),
                (TokKind::Punct, "="),
                (TokKind::Str, "\"clock\""),
                (TokKind::Directive, "start"),
                (TokKind::Punct, "="),
                (TokKind::Punct, "\""),
                (TokKind::Ident, "clk_0"),
                (TokKind::Punct, "."),
                (TokKind::Ident, "clk"),
                (TokKind::Punct, "\""),
                (TokKind::Directive, "end"),
                (TokKind::Punct, "="),
                (TokKind::Punct, "\""),
                (TokKind::Ident, "m"),
                (TokKind::Punct, "."),
                (TokKind::Ident, "clk"),
                (TokKind::Punct, "\""),
                (TokKind::Punct, "/>"),
            ]
        );
    }

    #[test]
    fn other_values_comments_and_placeholders_are_not_links() {
        let src = "<!-- a b -->\n<system name=\"$${FILENAME}\">\n<parameter name=\"x\" value=\"Cyclone V\"/>";
        let ids: Vec<&str> = toks(src)
            .into_iter()
            .filter(|(k, _)| *k == TokKind::Ident)
            .map(|(_, t)| t)
            .collect();
        assert_eq!(ids, Vec::<&str>::new());
        assert_eq!(toks(src)[0], (TokKind::Comment, "<!-- a b -->"));
    }

    #[test]
    fn tokens_cover_every_byte_even_when_malformed() {
        for src in [
            "<?xml version=\"1.0\"?>\n<system name=\"s\">\n <module name=\"a\" kind=\"b\"/>\n</system>\n",
            "<module name=\"unterminated",
            "<module name=\"a\" <interface name='x'>",
            "text <![CDATA[ x < y ]]> & more <!-- open",
            "<é name=\"ü.ß\">",
        ] {
            let t = lex(src);
            let mut at = 0;
            for tok in &t {
                assert_eq!(tok.start, at, "{src:?}");
                at = tok.end;
            }
            assert_eq!(at, src.len(), "{src:?}");
        }
    }
}
