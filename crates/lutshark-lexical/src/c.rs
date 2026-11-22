// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! C / C++ lexer and declaration finder (HLS sources, Nios II/V and HPS
//! software).
//!
//! Like ctags, declarations are recognised by patterns, without a
//! preprocessor, include paths or a type checker:
//!
//! * `#define NAME` macros;
//! * `struct`, `union`, `enum` and `class` names (with a body), `typedef`
//!   and `using` aliases, and enumerators;
//! * function and method **definitions** (a parameter list followed by a
//!   body) at file, namespace, `extern "C"` or class scope. Prototypes are
//!   not declarations here (as in ctags' defaults): a prototype in a header
//!   next to the definition would make every call ambiguous.
//!
//! Every other identifier is a mention, except member names after `.` and
//! `->`, which name struct members this index does not record. Text on
//! preprocessor lines (macro bodies) yields mentions but never changes the
//! scope structure, so braces in a macro cannot confuse it. Everything
//! found this way is heuristic.

use lutshark_model::{ReferenceKind, SymbolKind};

use crate::token::{Cursor, Tok, TokKind};
use crate::{Decl, FileFacts, Mention};

/// Reserved words of C11 and C++20 (sorted, for binary search).
pub const KEYWORDS: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "asm",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "nullptr",
    "operator",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
];

/// Names before a parenthesis that are attributes, not functions.
const NOT_FUNCTIONS: &[&str] = &[
    "__attribute__",
    "__declspec",
    "__asm__",
    "__asm",
    "_Pragma",
    "alignas",
    "_Alignas",
];

/// The index after any attributes (`__attribute__((...))`,
/// `alignas(...)`, `__declspec(...)`, `[[...]]`) starting at `n`.
fn skip_attributes(stmt: &[(Tok, &str)], mut n: usize) -> usize {
    loop {
        match stmt.get(n).map(|(_, x)| *x) {
            Some(x)
                if NOT_FUNCTIONS.contains(&x)
                    && stmt.get(n + 1).is_some_and(|(_, y)| *y == "(") =>
            {
                n = skip_group(stmt, n + 1, "(", ")");
            }
            Some("[") if stmt.get(n + 1).is_some_and(|(_, y)| *y == "[") => {
                n = skip_group(stmt, n, "[", "]");
            }
            _ => return n,
        }
    }
}

/// The index after the balanced group that opens at `n`.
fn skip_group(stmt: &[(Tok, &str)], n: usize, open: &str, close: &str) -> usize {
    let mut depth = 0usize;
    for (k, (_, x)) in stmt.iter().enumerate().skip(n) {
        if *x == open {
            depth += 1;
        } else if *x == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return k + 1;
            }
        }
    }
    stmt.len()
}

/// Whether `stmt` ends with an anonymous `keyword` body: the last such
/// keyword is followed by attributes only (`typedef struct __attribute__((packed)) {`).
fn anonymous(stmt: &[(Tok, &str)], keywords: &[&str]) -> bool {
    stmt.iter()
        .rposition(|(t, x)| t.kind == TokKind::Keyword && keywords.contains(x))
        .is_some_and(|k| {
            let mut n = k + 1;
            if stmt.get(k).is_some_and(|(_, x)| *x == "enum") {
                // `enum : uint8_t {`
                if stmt.get(n).is_some_and(|(_, x)| *x == ":") {
                    return true;
                }
            }
            n = skip_attributes(stmt, n);
            n >= stmt.len()
        })
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Prefixes of a raw string literal (`R"delim( ... )delim"`).
const RAW_PREFIXES: &[&str] = &["R\"", "u8R\"", "uR\"", "UR\"", "LR\""];

/// Splits C or C++ source into tokens.
#[must_use]
pub fn lex(src: &str) -> Vec<Tok> {
    let mut c = Cursor::new(src);
    let mut out = Vec::new();
    // Only white space since the last newline: a `#` starts a directive.
    let mut line_start = true;
    // After `#include` on this line: `<...>` is a file name.
    let mut include = false;
    while let Some(ch) = c.peek() {
        let start = c.pos;
        let kind = if ch.is_whitespace() {
            c.eat_while(char::is_whitespace);
            if src.get(start..c.pos).is_some_and(|s| s.contains('\n')) {
                line_start = true;
                include = false;
            }
            out.push(Tok {
                kind: TokKind::Space,
                start,
                end: c.pos,
            });
            continue;
        } else if c.starts_with("//") {
            c.eat_while(|x| x != '\n');
            TokKind::Comment
        } else if c.starts_with("/*") {
            c.bump();
            c.bump();
            c.skip_past("*/");
            TokKind::Comment
        } else if ch == '#' && line_start {
            c.bump();
            c.eat_while(|x| x == ' ' || x == '\t');
            c.eat_while(is_ident_char);
            include = src
                .get(start..c.pos)
                .is_some_and(|d| d.ends_with("include") || d.ends_with("include_next"));
            TokKind::Directive
        } else if ch == '<' && include {
            c.eat_while(|x| x != '>' && x != '\n');
            if c.peek() == Some('>') {
                c.bump();
            }
            TokKind::Str
        } else if let Some(prefix) = RAW_PREFIXES.iter().find(|p| c.starts_with(p)) {
            c.pos += prefix.len();
            let delim_start = c.pos;
            c.eat_while(|x| x != '(' && x != '\n' && x != '"');
            let delim = src.get(delim_start..c.pos).unwrap_or_default().to_owned();
            c.skip_past(&format!("){delim}\""));
            TokKind::Str
        } else if ch == '"' || ch == '\'' {
            c.bump();
            while let Some(x) = c.bump() {
                if x == '\\' {
                    c.bump();
                } else if x == ch || x == '\n' {
                    break;
                }
            }
            TokKind::Str
        } else if ch.is_ascii_digit()
            || (ch == '.' && c.peek2().is_some_and(|n| n.is_ascii_digit()))
        {
            lex_number(&mut c);
            TokKind::Number
        } else if is_ident_start(ch) {
            c.eat_while(is_ident_char);
            if KEYWORDS.binary_search(&&src[start..c.pos]).is_ok() {
                TokKind::Keyword
            } else {
                TokKind::Ident
            }
        } else {
            c.bump();
            TokKind::Punct
        };
        line_start = false;
        out.push(Tok {
            kind,
            start,
            end: c.pos,
        });
    }
    out
}

/// A number: digits, `.`, suffixes, exponents with a sign, and C++14
/// digit separators (`1'000`).
fn lex_number(c: &mut Cursor<'_>) {
    while let Some(x) = c.peek() {
        if x.is_ascii_alphanumeric() || x == '.' || x == '_' {
            let exp = matches!(x, 'e' | 'E' | 'p' | 'P');
            c.bump();
            if exp && matches!(c.peek(), Some('+' | '-')) {
                c.bump();
            }
        } else if x == '\'' && c.peek2().is_some_and(|n| n.is_ascii_alphanumeric()) {
            c.bump();
        } else {
            break;
        }
    }
}

/// What a brace opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// A namespace or `extern "C"` block: definitions are found inside.
    Namespace,
    /// A struct, union or class body (with its declaration if named):
    /// method definitions are found inside.
    Type { class: Option<usize> },
    /// An enum body (with the enum declaration, if named).
    Enum { decl: Option<usize>, parens: usize },
    /// A function body or statement block (`init: false`), or an
    /// initializer (`init: true`: the statement goes on after it).
    /// Nothing is declared inside.
    Block { init: bool },
}

/// The byte ranges of preprocessor lines, continuations included.
fn directive_ranges(src: &str, toks: &[Tok]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for t in toks.iter().filter(|t| t.kind == TokKind::Directive) {
        let mut end = t.end;
        let bytes = src.as_bytes();
        loop {
            let Some(i) = src.get(end..).and_then(|r| r.find('\n')) else {
                end = src.len();
                break;
            };
            let nl = end + i;
            let cont = nl > 0
                && (bytes.get(nl - 1) == Some(&b'\\')
                    || (bytes.get(nl - 1) == Some(&b'\r')
                        && nl > 1
                        && bytes.get(nl - 2) == Some(&b'\\')));
            end = nl + 1;
            if !cont {
                break;
            }
        }
        out.push((t.start, end));
    }
    out
}

/// Finds the declarations of one file and the mentions of other names.
#[must_use]
pub fn analyse(src: &str) -> FileFacts {
    let toks = lex(src);
    let sig: Vec<(Tok, &str)> = toks
        .iter()
        .filter(|t| !matches!(t.kind, TokKind::Space | TokKind::Comment))
        .map(|t| (*t, t.text(src)))
        .collect();
    let pp = directive_ranges(src, &toks);
    let in_pp = |offset: usize| pp.iter().any(|(s, e)| (*s..*e).contains(&offset));
    let mut facts = FileFacts::default();

    // Macros.
    for (i, (t, text)) in sig.iter().enumerate() {
        if t.kind != TokKind::Directive || text.trim_start_matches('#').trim_start() != "define" {
            continue;
        }
        if let Some((n, name)) = sig.get(i + 1)
            && n.kind == TokKind::Ident
            && !src.get(t.end..n.start).unwrap_or("\n").contains('\n')
        {
            facts.decls.push(Decl {
                name: (*name).to_owned(),
                kind: SymbolKind::Macro,
                offset: n.start,
                parent: None,
            });
        }
    }

    // Structure, outside preprocessor lines.
    let code: Vec<(Tok, &str)> = sig
        .iter()
        .copied()
        .filter(|(t, _)| !in_pp(t.start))
        .collect();
    structure(&code, &mut facts);

    // Mentions: every other identifier, except members after `.` / `->`.
    let declared: std::collections::BTreeSet<usize> =
        facts.decls.iter().map(|d| d.offset).collect();
    for (i, (t, text)) in sig.iter().enumerate() {
        if t.kind != TokKind::Ident || declared.contains(&t.start) {
            continue;
        }
        let prev = i.checked_sub(1).and_then(|p| sig.get(p));
        let prev2 = i.checked_sub(2).and_then(|p| sig.get(p));
        let member = match (prev2, prev) {
            (_, Some((_, "."))) => true,
            (Some((minus, "-")), Some((gt, ">"))) => minus.end == gt.start,
            _ => false,
        };
        if member {
            continue;
        }
        facts.mentions.push(Mention {
            name: (*text).to_owned(),
            offset: t.start,
            kind: ReferenceKind::Use,
            context: None,
        });
    }
    facts
}

fn push_decl(
    facts: &mut FileFacts,
    name: &str,
    kind: SymbolKind,
    offset: usize,
    parent: Option<usize>,
) -> usize {
    facts.decls.push(Decl {
        name: name.to_owned(),
        kind,
        offset,
        parent,
    });
    facts.decls.len() - 1
}

/// Where definitions are found: every open scope is a namespace or a type
/// body. `class` is the innermost named class, the parent of what is found.
#[derive(Debug, Clone, Copy)]
struct DefScope {
    class: Option<usize>,
}

fn definition_scope(stack: &[Scope]) -> Option<DefScope> {
    let mut class = None;
    for s in stack {
        match s {
            Scope::Namespace => {}
            Scope::Type { class: c } => {
                if c.is_some() {
                    class = *c;
                }
            }
            Scope::Enum { .. } | Scope::Block { .. } => return None,
        }
    }
    Some(DefScope { class })
}

/// A named `struct`/`union`/`class`/`enum` whose body starts at the end of
/// `stmt`: the keyword and the name token.
fn tagged_type<'a>(stmt: &[(Tok, &'a str)]) -> Option<(&'a str, Tok, &'a str)> {
    let mut found = None;
    let mut skip = None;
    for (k, (t, text)) in stmt.iter().enumerate() {
        if t.kind != TokKind::Keyword
            || !matches!(*text, "struct" | "union" | "class" | "enum")
            || skip == Some(k)
        {
            continue;
        }
        // `enum class Name`, `enum struct Name`.
        let mut n = k + 1;
        if *text == "enum"
            && stmt
                .get(n)
                .is_some_and(|(_, x)| matches!(*x, "class" | "struct"))
        {
            n += 1;
            skip = Some(k + 1);
        }
        n = skip_attributes(stmt, n);
        let Some((name, after)) = stmt
            .get(n)
            .zip(stmt.get(n + 1).map(|(_, x)| *x).or(Some("{")))
        else {
            continue;
        };
        if name.0.kind == TokKind::Ident && matches!(after, "{" | ":" | "final") {
            found = Some((*text, name.0, name.1));
        }
    }
    found
}

/// The name of a function whose body starts at the end of `stmt`.
fn function_name(stmt: &[(Tok, &str)]) -> Option<(Tok, String)> {
    let mut depth = 0usize;
    for (k, (_, text)) in stmt.iter().enumerate() {
        match *text {
            "(" => {
                if depth == 0
                    && let Some((p, name)) = k.checked_sub(1).and_then(|p| stmt.get(p))
                    && p.kind == TokKind::Ident
                    && !NOT_FUNCTIONS.contains(name)
                {
                    let before_eq = stmt[..k].iter().all(|(_, x)| *x != "=");
                    return before_eq.then(|| (*p, (*name).to_owned()));
                }
                depth += 1;
            }
            ")" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// The name a `typedef` or `using` statement declares.
fn alias_name(stmt: &[(Tok, &str)]) -> Option<Tok> {
    let (first, rest) = stmt.split_first()?;
    match first.1 {
        "using" => {
            // using Name = type;
            match (rest.first(), rest.get(1)) {
                (Some((t, _)), Some((_, "="))) if t.kind == TokKind::Ident => Some(*t),
                _ => None,
            }
        }
        "typedef" => {
            // Function pointer: typedef int (*name)(int);
            for w in rest.windows(3) {
                if w[0].1 == "(" && w[1].1 == "*" && w[2].0.kind == TokKind::Ident {
                    return Some(w[2].0);
                }
            }
            // Otherwise the last identifier outside braces, brackets and
            // parentheses.
            let (mut braces, mut parens, mut brackets) = (0usize, 0usize, 0usize);
            let mut last = None;
            for (t, x) in rest {
                match *x {
                    "{" => braces += 1,
                    "}" => braces = braces.saturating_sub(1),
                    "(" => parens += 1,
                    ")" => parens = parens.saturating_sub(1),
                    "[" => brackets += 1,
                    "]" => brackets = brackets.saturating_sub(1),
                    _ if t.kind == TokKind::Ident && braces + parens + brackets == 0 => {
                        last = Some(*t);
                    }
                    _ => {}
                }
            }
            last
        }
        _ => None,
    }
}

fn structure(code: &[(Tok, &str)], facts: &mut FileFacts) {
    let mut stack: Vec<Scope> = Vec::new();
    // Where the current statement started, per open scope.
    let mut starts: Vec<usize> = vec![0];
    let mut parens = 0usize;
    for (j, (t, text)) in code.iter().enumerate() {
        let start = starts.last().copied().unwrap_or(0);
        match *text {
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "{" => {
                let stmt = code.get(start..j).unwrap_or_default();
                let scope = open_scope(&stack, stmt, facts);
                stack.push(scope);
                starts.push(j + 1);
                if let Some(Scope::Enum { parens: p, .. }) = stack.last_mut() {
                    *p = parens;
                }
            }
            "}" if stack.is_empty() => {
                // More closing than opening braces: the source is not
                // preprocessed, so both branches of an `#if`/`#else` that
                // each close a block are seen. Stay at file level and end
                // the statement, never pop the file-level start.
                if let Some(s) = starts.last_mut() {
                    *s = j + 1;
                }
            }
            "}" => {
                let closed = stack.pop();
                starts.pop();
                // After a function body or a namespace the statement is
                // over; after a type body or an initializer it goes on
                // (`struct S { } s;`, `typedef struct { } t;`).
                let ends = match closed {
                    Some(Scope::Block { init }) => !init,
                    Some(Scope::Namespace) => true,
                    Some(Scope::Type { .. } | Scope::Enum { .. }) | None => false,
                };
                if ends && let Some(s) = starts.last_mut() {
                    *s = j + 1;
                }
            }
            ";" if parens == 0 => {
                let stmt = code.get(start..j).unwrap_or_default();
                if definition_scope(&stack).is_some()
                    && let Some(name) = alias_name(stmt)
                {
                    let class = definition_scope(&stack).and_then(|d| d.class);
                    push_decl(
                        facts,
                        name_text(code, name),
                        SymbolKind::Type,
                        name.start,
                        class,
                    );
                }
                if let Some(s) = starts.last_mut() {
                    *s = j + 1;
                }
            }
            _ => {
                // Enumerators: the first identifier of each item.
                if let Some(Scope::Enum { decl, parens: p }) = stack.last()
                    && t.kind == TokKind::Ident
                    && parens == *p
                    && j.checked_sub(1)
                        .and_then(|k| code.get(k))
                        .is_some_and(|(_, prev)| matches!(*prev, "{" | ","))
                {
                    let decl = *decl;
                    push_decl(facts, text, SymbolKind::Parameter, t.start, decl);
                }
            }
        }
    }
}

fn name_text<'a>(code: &[(Tok, &'a str)], t: Tok) -> &'a str {
    code.iter()
        .find(|(x, _)| x.start == t.start)
        .map_or("", |(_, s)| *s)
}

/// Decides what a `{` opens, recording the declaration it belongs to.
fn open_scope(stack: &[Scope], stmt: &[(Tok, &str)], facts: &mut FileFacts) -> Scope {
    let init = stmt.iter().any(|(_, x)| *x == "=");
    let Some(DefScope { class }) = definition_scope(stack) else {
        return Scope::Block { init };
    };
    if stmt.iter().any(|(_, x)| *x == "namespace")
        || (stmt.first().is_some_and(|(_, x)| *x == "extern")
            && stmt.get(1).is_some_and(|(t, _)| t.kind == TokKind::Str))
    {
        return Scope::Namespace;
    }
    if let Some((keyword, name, text)) = tagged_type(stmt) {
        let decl = push_decl(facts, text, SymbolKind::Type, name.start, class);
        return if keyword == "enum" {
            Scope::Enum {
                decl: Some(decl),
                parens: 0,
            }
        } else {
            Scope::Type { class: Some(decl) }
        };
    }
    // Anonymous bodies: `typedef enum {`, `enum : uint8_t {`,
    // `typedef struct {`.
    if anonymous(stmt, &["enum"]) {
        return Scope::Enum {
            decl: None,
            parens: 0,
        };
    }
    if anonymous(stmt, &["struct", "union", "class"]) {
        return Scope::Type { class: None };
    }
    if let Some((name, text)) = function_name(stmt) {
        push_decl(facts, &text, SymbolKind::Function, name.start, class);
    }
    Scope::Block { init }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_in_both_preprocessor_branches_do_not_repeat_a_declaration() {
        // From coremark (neorv32): both branches close the loop body.
        let src = "int f(int x);\n\
                   int g(int n) {\n  while (n) {\n    n--;\n#if DEBUG\n    puts(\"x\");\n  }\n\
                   #else\n  }\n#endif\n  while (n) {\n#if DEBUG\n  }\n#else\n  }\n#endif\n\
                   return n;\n}\n\
                   int h(void) { return 0; }\nint k(void) { return 1; }\n";
        let d = decls(src);
        let f = d.iter().filter(|(n, _)| n == "f").count();
        assert_eq!(f, 0, "a prototype is not a declaration: {d:?}");
        assert!(has(src, "g", SymbolKind::Function), "{d:?}");
        assert!(has(src, "h", SymbolKind::Function), "{d:?}");
        assert!(has(src, "k", SymbolKind::Function), "{d:?}");
        let mut seen = std::collections::BTreeSet::new();
        for x in analyse(src).decls {
            assert!(seen.insert((x.offset, x.name.clone())), "duplicate {x:?}");
        }
    }

    fn decls(src: &str) -> Vec<(String, SymbolKind)> {
        analyse(src)
            .decls
            .into_iter()
            .map(|d| (d.name, d.kind))
            .collect()
    }

    fn has(src: &str, name: &str, kind: SymbolKind) -> bool {
        decls(src).contains(&(name.to_owned(), kind))
    }

    #[test]
    fn keywords_are_sorted() {
        assert!(KEYWORDS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn finds_macros_types_and_functions() {
        let src = r#"
#include <stdint.h>
#include "system.h"
#define LED_BASE 0xFF200000
#define WRITE(addr, v) do { *(volatile uint32_t *)(addr) = (v); } while (0)

typedef struct {
    uint32_t data;
} pio_regs_t;

typedef void (*irq_handler_t)(void *ctx);

typedef volatile struct __attribute__((packed,aligned(4))) {
  uint32_t CTRL;
} neorv32_uart_t;

typedef enum __attribute__((packed)) { UART_A, UART_B } uart_sel_t;

struct __attribute__((packed)) hdr { int x; };

enum led_mode { LED_OFF, LED_ON = 2, LED_BLINK };

struct uart { int base; };

static int uart_init(struct uart *u, int baud);

static int uart_init(struct uart *u, int baud)
{
    if (baud > 0) { u->base = baud; }
    return 0;
}

int main(void) {
    WRITE(LED_BASE, LED_ON);
    return uart_init(0, 115200);
}
"#;
        let d = decls(src);
        assert!(has(src, "LED_BASE", SymbolKind::Macro), "{d:?}");
        assert!(has(src, "WRITE", SymbolKind::Macro), "{d:?}");
        assert!(has(src, "pio_regs_t", SymbolKind::Type), "{d:?}");
        assert!(has(src, "irq_handler_t", SymbolKind::Type), "{d:?}");
        assert!(has(src, "neorv32_uart_t", SymbolKind::Type), "{d:?}");
        assert!(has(src, "uart_sel_t", SymbolKind::Type), "{d:?}");
        assert!(has(src, "UART_B", SymbolKind::Parameter), "{d:?}");
        assert!(has(src, "hdr", SymbolKind::Type), "{d:?}");
        assert!(has(src, "led_mode", SymbolKind::Type), "{d:?}");
        assert!(has(src, "LED_OFF", SymbolKind::Parameter), "{d:?}");
        assert!(has(src, "LED_ON", SymbolKind::Parameter), "{d:?}");
        assert!(has(src, "LED_BLINK", SymbolKind::Parameter), "{d:?}");
        assert!(has(src, "uart", SymbolKind::Type), "{d:?}");
        assert!(has(src, "main", SymbolKind::Function), "{d:?}");
        // One definition, the prototype is not a declaration.
        assert_eq!(
            d.iter().filter(|(n, _)| n == "uart_init").count(),
            1,
            "{d:?}"
        );
        // Nothing inside function bodies or macro bodies is declared.
        assert!(
            !d.iter()
                .any(|(n, _)| n == "baud" || n == "addr" || n == "data")
        );
    }

    #[test]
    fn finds_cpp_classes_methods_and_namespaces() {
        let src = r#"
namespace hls {
template <typename T> class Fir final : public Base {
public:
    Fir() : taps(8) {}
    T step(T x) const { return x; }
private:
    int taps;
};
using sample_t = short;
enum class Mode : int { Fast, Slow };
}
void hls::Fir<int>::reset() noexcept { }
extern "C" { int c_entry(int a) { return a; } }
"#;
        let d = decls(src);
        assert!(has(src, "Fir", SymbolKind::Type), "{d:?}");
        assert!(has(src, "step", SymbolKind::Function), "{d:?}");
        assert!(has(src, "sample_t", SymbolKind::Type), "{d:?}");
        assert!(has(src, "Mode", SymbolKind::Type), "{d:?}");
        assert!(has(src, "Fast", SymbolKind::Parameter), "{d:?}");
        assert!(has(src, "reset", SymbolKind::Function), "{d:?}");
        assert!(has(src, "c_entry", SymbolKind::Function), "{d:?}");
        assert!(
            !d.iter()
                .any(|(n, _)| n == "T" || n == "taps" || n == "Base")
        );
        let facts = analyse(src);
        let step = facts.decls.iter().position(|d| d.name == "step").unwrap();
        let fir = facts.decls.iter().position(|d| d.name == "Fir").unwrap();
        assert_eq!(facts.decls[step].parent, Some(fir));
    }

    #[test]
    fn members_and_strings_are_not_mentions() {
        let src = "int f(struct s *p) { return p->len + q.len + g(\"len\"); }\n";
        let facts = analyse(src);
        let names: Vec<&str> = facts.mentions.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"p") && names.contains(&"q") && names.contains(&"g"));
        assert!(!names.contains(&"len"), "{names:?}");
    }

    #[test]
    fn lexes_literals_comments_and_directives() {
        let src = "#include <a/b.h>\nchar *s = R\"x(\")x\"; int n = 1'000 + 0x1Fu + 1e-3; // c\n";
        let toks = lex(src);
        let kinds: Vec<(TokKind, &str)> = toks
            .iter()
            .filter(|t| t.kind != TokKind::Space)
            .map(|t| (t.kind, t.text(src)))
            .collect();
        assert!(kinds.contains(&(TokKind::Directive, "#include")));
        assert!(kinds.contains(&(TokKind::Str, "<a/b.h>")));
        assert!(kinds.contains(&(TokKind::Str, "R\"x(\")x\"")), "{kinds:?}");
        assert!(kinds.contains(&(TokKind::Number, "1'000")));
        assert!(kinds.contains(&(TokKind::Number, "0x1Fu")));
        assert!(kinds.contains(&(TokKind::Number, "1e-3")));
        assert!(kinds.contains(&(TokKind::Comment, "// c")));
        // `#` in the middle of a line is not a directive.
        assert!(lex("a # b").iter().all(|t| t.kind != TokKind::Directive));
    }
}
