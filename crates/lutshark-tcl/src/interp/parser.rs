// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Tcl script parser (the syntax rules of the Tcl 8.6 dodekalogue).
//!
//! The parser turns script text into one [`Command`] at a time, so that the
//! interpreter can execute a command before the next one is parsed, as Tcl
//! does. It performs no substitution itself: words are returned as literal
//! text, variable references and command-substitution ranges.
//!
//! # Invariants
//!
//! * Every offset ([`Command::start`], [`Word`] ranges, [`Part::Cmd`]
//!   ranges) is a byte offset into the text given to [`Parser::new`] and
//!   always lies on a UTF-8 character boundary, because all syntax
//!   characters are ASCII.
//! * [`WordKind::Braced::content`] and [`WordKind::Parts::literal`] are
//!   ranges of raw source text. For a bare or quoted word, `literal` is only
//!   set when the raw text equals the word's value; for a braced word the
//!   raw text may differ from the value only by backslash-newline sequences,
//!   which parse identically when the text is evaluated as a script.
//! * Nesting of command substitutions is limited to [`MAX_NESTING`], so
//!   hostile input cannot exhaust the stack.

/// Maximum nesting depth of `[...]` while parsing.
pub(crate) const MAX_NESTING: usize = 256;

/// A syntax error with the byte offset at which it was detected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseError {
    /// Human-readable message, in the style of Tcl's own messages.
    pub message: String,
    /// Byte offset into the parsed text.
    pub offset: usize,
}

/// One parsed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    /// Offset of the first character of the first word.
    pub start: usize,
    /// The words, in order.
    pub words: Vec<Word>,
}

/// One word of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    /// Whether the word had the `{*}` expansion prefix.
    pub expand: bool,
    /// The word's syntax.
    pub kind: WordKind,
}

/// Syntax of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WordKind {
    /// `{...}`: no substitution.
    Braced {
        /// Value of the word (backslash-newline collapsed to a space).
        text: String,
        /// Raw content range, without the braces.
        content: (usize, usize),
    },
    /// Bare or `"..."` word with substitutions.
    Parts {
        /// The pieces to concatenate.
        parts: Vec<Part>,
        /// Raw content range if the raw text equals the value.
        literal: Option<(usize, usize)>,
    },
}

/// A piece of a word that undergoes substitution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    /// Literal text (backslash sequences already decoded).
    Lit(String),
    /// `$name`, `${name}` or `$name(index)`.
    Var(VarRef),
    /// `[script]`: the range of the script between the brackets.
    Cmd {
        /// Offset after `[`.
        start: usize,
        /// Offset of `]`.
        end: usize,
    },
}

/// A variable reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VarRef {
    /// Variable name (for `${...}` the full text between the braces).
    pub name: String,
    /// Array index pieces for `$name(index)`.
    pub index: Option<Vec<Part>>,
}

/// Where a run of parts ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    /// Bare word: whitespace, `;`, newline, or `]` when nested.
    Bare,
    /// Quoted word: `"`.
    Quote,
    /// Array index: `)`.
    Index,
    /// `subst`: only the end of the text.
    End,
}

/// What `subst` substitutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubstFlags {
    /// Decode backslash sequences.
    pub backslashes: bool,
    /// Substitute variables.
    pub variables: bool,
    /// Substitute commands.
    pub commands: bool,
}

impl SubstFlags {
    /// Everything is substituted, as in a script.
    pub(crate) const ALL: Self = Self {
        backslashes: true,
        variables: true,
        commands: true,
    };
}

/// Incremental parser over a script text.
pub(crate) struct Parser<'s> {
    src: &'s str,
    b: &'s [u8],
    /// Current byte offset.
    pub pos: usize,
    nested: bool,
    depth: usize,
    flags: SubstFlags,
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | 0x0b | 0x0c)
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn perr<T>(message: impl Into<String>, offset: usize) -> Result<T, ParseError> {
    Err(ParseError {
        message: message.into(),
        offset,
    })
}

impl<'s> Parser<'s> {
    /// Creates a parser over `src`, starting at offset 0.
    pub(crate) fn new(src: &'s str) -> Self {
        Self {
            src,
            b: src.as_bytes(),
            pos: 0,
            nested: false,
            depth: 0,
            flags: SubstFlags::ALL,
        }
    }

    fn sub(&self, pos: usize, nested: bool) -> Result<Self, ParseError> {
        if self.depth >= MAX_NESTING {
            return perr("too many nested command substitutions", pos);
        }
        Ok(Self {
            src: self.src,
            b: self.b,
            pos,
            nested,
            depth: self.depth + 1,
            flags: SubstFlags::ALL,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn peek_at(&self, i: usize) -> Option<u8> {
        self.b.get(i).copied()
    }

    /// Whether the current position ends a command.
    fn at_command_end(&self) -> bool {
        match self.peek() {
            None | Some(b'\n' | b';') => true,
            Some(b']') => self.nested,
            Some(_) => false,
        }
    }

    /// Whether the current position ends a word.
    fn at_word_end(&self) -> bool {
        match self.peek() {
            Some(c) if is_space(c) => true,
            Some(b'\\') => self.peek_at(self.pos + 1) == Some(b'\n'),
            _ => self.at_command_end(),
        }
    }

    /// Skips spaces and backslash-newline sequences inside a command.
    fn skip_inline_space(&mut self) {
        loop {
            match self.peek() {
                Some(c) if is_space(c) => self.pos += 1,
                Some(b'\\') if self.peek_at(self.pos + 1) == Some(b'\n') => {
                    self.pos += 2;
                }
                _ => return,
            }
        }
    }

    /// Skips separators and comments before a command.
    fn skip_to_command(&mut self) {
        loop {
            self.skip_inline_space();
            match self.peek() {
                Some(b'\n' | b';') => self.pos += 1,
                Some(b'#') => self.skip_comment(),
                _ => return,
            }
        }
    }

    fn skip_comment(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                b'\\' => self.pos += 2,
                b'\n' => return,
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.b.len());
    }

    /// Parses the next command; `None` at the end of the script (or at the
    /// closing `]` of a nested script).
    pub(crate) fn next_command(&mut self) -> Result<Option<Command>, ParseError> {
        self.skip_to_command();
        if self.peek().is_none() || (self.nested && self.peek() == Some(b']')) {
            return Ok(None);
        }
        let start = self.pos;
        let mut words = Vec::new();
        loop {
            self.skip_inline_space();
            if self.at_command_end() {
                if matches!(self.peek(), Some(b'\n' | b';')) {
                    self.pos += 1;
                }
                break;
            }
            words.push(self.parse_word()?);
        }
        Ok(Some(Command { start, words }))
    }

    fn parse_word(&mut self) -> Result<Word, ParseError> {
        let mut expand = false;
        if self.src[self.pos..].starts_with("{*}") {
            let save = self.pos;
            self.pos += 3;
            if self.at_word_end() {
                self.pos = save;
            } else {
                expand = true;
            }
        }
        let kind = match self.peek() {
            Some(b'{') => {
                let (text, content) = self.parse_braced()?;
                self.check_after("close-brace")?;
                WordKind::Braced { text, content }
            }
            Some(b'"') => {
                self.pos += 1;
                let s = self.pos;
                let parts = self.parse_parts(Term::Quote)?;
                let e = self.pos;
                self.pos += 1;
                self.check_after("close-quote")?;
                let literal = literal_range(self.src, s, e, &parts);
                WordKind::Parts { parts, literal }
            }
            _ => {
                let s = self.pos;
                let parts = self.parse_parts(Term::Bare)?;
                let literal = literal_range(self.src, s, self.pos, &parts);
                WordKind::Parts { parts, literal }
            }
        };
        Ok(Word { expand, kind })
    }

    fn check_after(&self, what: &str) -> Result<(), ParseError> {
        if self.at_word_end() {
            Ok(())
        } else {
            perr(format!("extra characters after {what}"), self.pos)
        }
    }

    /// Parses `{...}` at the current position. Returns the value and the
    /// raw content range; leaves the position after the closing brace.
    pub(crate) fn parse_braced(&mut self) -> Result<(String, (usize, usize)), ParseError> {
        let open = self.pos;
        self.pos += 1;
        let s = self.pos;
        let mut level = 1usize;
        let mut text = String::new();
        let mut run = s;
        loop {
            match self.peek() {
                None => return perr("missing close-brace", open),
                Some(b'{') => {
                    level += 1;
                    self.pos += 1;
                }
                Some(b'}') => {
                    level -= 1;
                    if level == 0 {
                        text.push_str(&self.src[run..self.pos]);
                        let e = self.pos;
                        self.pos += 1;
                        return Ok((text, (s, e)));
                    }
                    self.pos += 1;
                }
                Some(b'\\') => {
                    if self.peek_at(self.pos + 1) == Some(b'\n') {
                        text.push_str(&self.src[run..self.pos]);
                        text.push(' ');
                        self.pos += 2;
                        while self.peek().is_some_and(is_space) {
                            self.pos += 1;
                        }
                        run = self.pos;
                    } else {
                        self.pos += 1;
                        self.skip_char();
                    }
                }
                Some(_) => self.skip_char(),
            }
        }
    }

    fn skip_char(&mut self) {
        if let Some(c) = self.src.get(self.pos..).and_then(|r| r.chars().next()) {
            self.pos += c.len_utf8();
        }
    }

    fn at_term(&self, term: Term) -> bool {
        match term {
            Term::Bare => self.at_word_end(),
            Term::Quote => matches!(self.peek(), None | Some(b'"')),
            Term::Index => matches!(self.peek(), None | Some(b')')),
            Term::End => self.peek().is_none(),
        }
    }

    fn parse_parts(&mut self, term: Term) -> Result<Vec<Part>, ParseError> {
        let start = self.pos;
        let mut parts = Vec::new();
        let mut lit = String::new();
        while !self.at_term(term) {
            match self.peek() {
                Some(b'\\') if self.flags.backslashes => {
                    let (s, n) = backslash(&self.src[self.pos..]);
                    lit.push_str(&s);
                    self.pos += n;
                }
                Some(b'$') if self.flags.variables => {
                    if let Some(v) = self.parse_var()? {
                        flush(&mut lit, &mut parts);
                        parts.push(Part::Var(v));
                    } else {
                        lit.push('$');
                    }
                }
                Some(b'[') if self.flags.commands => {
                    let (s, e) = self.parse_bracket()?;
                    flush(&mut lit, &mut parts);
                    parts.push(Part::Cmd { start: s, end: e });
                }
                _ => {
                    let c0 = self.pos;
                    self.skip_char();
                    lit.push_str(&self.src[c0..self.pos]);
                }
            }
        }
        match term {
            Term::Quote if self.peek().is_none() => return perr("missing \"", start - 1),
            Term::Index if self.peek().is_none() => {
                return perr("missing )", start.saturating_sub(1));
            }
            _ => {}
        }
        flush(&mut lit, &mut parts);
        Ok(parts)
    }

    /// Parses `[script]` at the current position; returns the script range
    /// and leaves the position after `]`.
    pub(crate) fn parse_bracket(&mut self) -> Result<(usize, usize), ParseError> {
        let open = self.pos;
        let mut inner = self.sub(open + 1, true)?;
        while inner.next_command()?.is_some() {}
        if inner.peek() != Some(b']') {
            return perr("missing close-bracket", open);
        }
        let end = inner.pos;
        self.pos = end + 1;
        Ok((open + 1, end))
    }

    /// Parses a variable reference at `$`. Returns `None` (position after
    /// the `$`) if the `$` does not start a reference.
    pub(crate) fn parse_var(&mut self) -> Result<Option<VarRef>, ParseError> {
        let dollar = self.pos;
        self.pos += 1;
        if self.peek() == Some(b'{') {
            let s = self.pos + 1;
            let Some(len) = self.src[s..].find('}') else {
                return perr("missing close-brace for variable name", dollar);
            };
            self.pos = s + len + 1;
            return Ok(Some(VarRef {
                name: self.src[s..s + len].to_owned(),
                index: None,
            }));
        }
        let s = self.pos;
        loop {
            match self.peek() {
                Some(c) if is_name_char(c) => self.pos += 1,
                Some(b':') if self.peek_at(self.pos + 1) == Some(b':') => {
                    while self.peek() == Some(b':') {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
        if self.pos == s {
            return Ok(None);
        }
        let name = self.src[s..self.pos].to_owned();
        let index = if self.peek() == Some(b'(') {
            self.pos += 1;
            let parts = self.parse_parts(Term::Index)?;
            self.pos += 1;
            Some(parts)
        } else {
            None
        };
        Ok(Some(VarRef { name, index }))
    }

    /// Parses a `"..."` string at the current position (expression syntax):
    /// returns its parts and leaves the position after the closing quote.
    pub(crate) fn parse_quoted(&mut self) -> Result<Vec<Part>, ParseError> {
        self.pos += 1;
        let parts = self.parse_parts(Term::Quote)?;
        self.pos += 1;
        Ok(parts)
    }

    /// Parses the whole text as the body of `subst`.
    pub(crate) fn parse_subst(&mut self, flags: SubstFlags) -> Result<Vec<Part>, ParseError> {
        self.flags = flags;
        self.parse_parts(Term::End)
    }
}

fn flush(lit: &mut String, parts: &mut Vec<Part>) {
    if !lit.is_empty() {
        parts.push(Part::Lit(std::mem::take(lit)));
    }
}

fn literal_range(src: &str, s: usize, e: usize, parts: &[Part]) -> Option<(usize, usize)> {
    let all_lit = parts.iter().all(|p| matches!(p, Part::Lit(_)));
    let raw = src.get(s..e)?;
    (all_lit && !raw.contains('\\')).then_some((s, e))
}

/// Decodes one backslash sequence at the start of `s` (which begins with
/// `\`). Returns the replacement and the number of bytes consumed.
pub(crate) fn backslash(s: &str) -> (String, usize) {
    let b = s.as_bytes();
    let Some(&c) = b.get(1) else {
        return ("\\".to_owned(), 1);
    };
    let simple = |ch: char| (ch.to_string(), 2);
    match c {
        b'a' => simple('\x07'),
        b'b' => simple('\x08'),
        b'f' => simple('\x0c'),
        b'n' => simple('\n'),
        b'r' => simple('\r'),
        b't' => simple('\t'),
        b'v' => simple('\x0b'),
        b'\n' => {
            let mut n = 2;
            while b.get(n).copied().is_some_and(is_space) {
                n += 1;
            }
            (" ".to_owned(), n)
        }
        b'0'..=b'7' => {
            let mut n = 1;
            let mut v = 0u32;
            while n < 4 {
                match b.get(n) {
                    Some(&d @ b'0'..=b'7') => {
                        v = v * 8 + u32::from(d - b'0');
                        n += 1;
                    }
                    _ => break,
                }
            }
            (char::from_u32(v & 0xff).unwrap_or('?').to_string(), n)
        }
        b'x' => hex_escape(b, 2, 'x'),
        b'u' => hex_escape(b, 4, 'u'),
        b'U' => hex_escape(b, 8, 'U'),
        _ => {
            let ch = s[1..].chars().next().unwrap_or('\\');
            (ch.to_string(), 1 + ch.len_utf8())
        }
    }
}

fn hex_escape(b: &[u8], max: usize, letter: char) -> (String, usize) {
    let mut n = 2;
    let mut v = 0u32;
    while n < 2 + max {
        match b.get(n).and_then(|&d| char::from(d).to_digit(16)) {
            Some(d) => {
                v = v.wrapping_mul(16).wrapping_add(d);
                n += 1;
            }
            None => break,
        }
    }
    if n == 2 {
        return (letter.to_string(), 2);
    }
    (char::from_u32(v).unwrap_or('\u{fffd}').to_string(), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmds(src: &str) -> Vec<Command> {
        let mut p = Parser::new(src);
        let mut v = Vec::new();
        while let Some(c) = p.next_command().unwrap() {
            v.push(c);
        }
        v
    }

    fn lit(w: &Word) -> String {
        match &w.kind {
            WordKind::Braced { text, .. } => text.clone(),
            WordKind::Parts { parts, .. } => parts
                .iter()
                .map(|p| match p {
                    Part::Lit(s) => s.clone(),
                    Part::Var(v) => format!("${}", v.name),
                    Part::Cmd { start, end } => format!("[{start}..{end}]"),
                })
                .collect(),
        }
    }

    #[test]
    fn splits_commands_and_skips_comments() {
        let c = cmds("# c1\nset a 1; set b 2\n  # c2 \\\n still comment\nfoo");
        assert_eq!(c.len(), 3);
        assert_eq!(lit(&c[0].words[0]), "set");
        assert_eq!(lit(&c[1].words[1]), "b");
        assert_eq!(lit(&c[2].words[0]), "foo");
        assert_eq!(c[0].start, 5);
    }

    #[test]
    fn hash_inside_command_is_literal() {
        let c = cmds("set a #b");
        assert_eq!(lit(&c[0].words[2]), "#b");
    }

    #[test]
    fn braces_quotes_and_backslashes() {
        let c = cmds("x {a $b [c]} \"q $v\" a\\tb {n\\\n   m} \\{");
        let w = &c[0].words;
        assert_eq!(lit(&w[1]), "a $b [c]");
        assert_eq!(lit(&w[2]), "q $v");
        assert_eq!(lit(&w[3]), "a\tb");
        assert_eq!(lit(&w[4]), "n m");
        assert_eq!(lit(&w[5]), "{");
    }

    #[test]
    fn line_continuation_separates_words() {
        let c = cmds("a b\\\n   c\nd");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].words.len(), 3);
    }

    #[test]
    fn command_substitution_ranges() {
        let src = "set x [get_ports [list a]]";
        let c = cmds(src);
        match &c[0].words[2].kind {
            WordKind::Parts { parts, literal } => {
                assert!(literal.is_none());
                assert_eq!(parts[0], Part::Cmd { start: 7, end: 25 });
                assert_eq!(&src[7..25], "get_ports [list a]");
            }
            WordKind::Braced { .. } => panic!("braced"),
        }
    }

    #[test]
    fn variables_and_indices() {
        let c = cmds("x $a ${b c} $d($i) $::g $ a$");
        let w = &c[0].words;
        let var = |w: &Word| match &w.kind {
            WordKind::Parts { parts, .. } => parts.clone(),
            WordKind::Braced { .. } => Vec::new(),
        };
        assert!(matches!(&var(&w[1])[0], Part::Var(v) if v.name == "a"));
        assert!(matches!(&var(&w[2])[0], Part::Var(v) if v.name == "b c"));
        assert!(matches!(&var(&w[3])[0], Part::Var(v) if v.name == "d" && v.index.is_some()));
        assert!(matches!(&var(&w[4])[0], Part::Var(v) if v.name == "::g"));
        assert_eq!(var(&w[5]), vec![Part::Lit("$".into())]);
        assert_eq!(var(&w[6]), vec![Part::Lit("a$".into())]);
    }

    #[test]
    fn expansion_prefix() {
        let c = cmds("x {*}$l {*} {*}{a b}");
        let w = &c[0].words;
        assert!(w[1].expand);
        assert!(!w[2].expand);
        assert_eq!(lit(&w[2]), "*");
        assert!(w[3].expand);
    }

    #[test]
    fn literal_ranges() {
        let src = "foreach x {a b} {\n  body\n} plain \"q\"";
        let c = cmds(src);
        match &c[0].words[3].kind {
            WordKind::Braced { content, .. } => {
                assert_eq!(&src[content.0..content.1], "\n  body\n");
            }
            WordKind::Parts { .. } => panic!(),
        }
        match &c[0].words[4].kind {
            WordKind::Parts { literal, .. } => assert_eq!(literal, &Some((27, 32))),
            WordKind::Braced { .. } => panic!(),
        }
    }

    #[test]
    fn syntax_errors() {
        let e = |s: &str| {
            let mut p = Parser::new(s);
            loop {
                match p.next_command() {
                    Ok(Some(_)) => {}
                    Ok(None) => return None,
                    Err(e) => return Some(e.message),
                }
            }
        };
        assert_eq!(e("set a {b").as_deref(), Some("missing close-brace"));
        assert_eq!(e("set a \"b").as_deref(), Some("missing \""));
        assert_eq!(e("set a [b").as_deref(), Some("missing close-bracket"));
        assert_eq!(
            e("set a {b}c").as_deref(),
            Some("extra characters after close-brace")
        );
        assert_eq!(
            e("set a \"b\"c").as_deref(),
            Some("extra characters after close-quote")
        );
        let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
        assert!(e(&deep).is_some());
    }

    #[test]
    fn backslash_sequences() {
        assert_eq!(backslash("\\n"), ("\n".into(), 2));
        assert_eq!(backslash("\\101"), ("A".into(), 4));
        assert_eq!(backslash("\\x41z"), ("A".into(), 4));
        assert_eq!(backslash("\\u00e9"), ("é".into(), 6));
        assert_eq!(backslash("\\["), ("[".into(), 2));
        assert_eq!(backslash("\\\n   x"), (" ".into(), 5));
        assert_eq!(backslash("\\"), ("\\".into(), 1));
    }
}
