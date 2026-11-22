// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Verilog / SystemVerilog lexer and declaration finder.
//!
//! Declarations are recognised by keyword patterns, without preprocessing
//! or elaboration, in the spirit of ctags: modules, interfaces, packages,
//! ports, nets and variables, parameters, functions and tasks, macros and
//! instances. Everything found this way is heuristic.

use lutshark_model::{ReferenceKind, SymbolKind};

use crate::token::{Cursor, Tok, TokKind};
use crate::{Decl, FileFacts, Mention};

/// Reserved words of Verilog-2005 and the common SystemVerilog subset.
pub const KEYWORDS: &[&str] = &[
    "always",
    "always_comb",
    "always_ff",
    "always_latch",
    "and",
    "assert",
    "assign",
    "assume",
    "automatic",
    "begin",
    "bit",
    "buf",
    "bufif0",
    "bufif1",
    "byte",
    "case",
    "casex",
    "casez",
    "class",
    "cmos",
    "const",
    "cover",
    "deassign",
    "default",
    "defparam",
    "disable",
    "do",
    "edge",
    "else",
    "end",
    "endcase",
    "endclass",
    "endfunction",
    "endgenerate",
    "endinterface",
    "endmodule",
    "endpackage",
    "endprimitive",
    "endprogram",
    "endspecify",
    "endtable",
    "endtask",
    "enum",
    "event",
    "export",
    "extends",
    "extern",
    "final",
    "for",
    "force",
    "foreach",
    "forever",
    "fork",
    "function",
    "generate",
    "genvar",
    "highz0",
    "highz1",
    "if",
    "iff",
    "import",
    "initial",
    "inout",
    "input",
    "int",
    "integer",
    "interface",
    "join",
    "join_any",
    "join_none",
    "large",
    "localparam",
    "logic",
    "longint",
    "macromodule",
    "medium",
    "modport",
    "module",
    "nand",
    "negedge",
    "new",
    "nmos",
    "nor",
    "not",
    "notif0",
    "notif1",
    "null",
    "or",
    "output",
    "package",
    "packed",
    "parameter",
    "pmos",
    "posedge",
    "primitive",
    "priority",
    "program",
    "property",
    "pull0",
    "pull1",
    "pulldown",
    "pullup",
    "rcmos",
    "real",
    "realtime",
    "reg",
    "release",
    "repeat",
    "return",
    "rnmos",
    "rpmos",
    "rtran",
    "rtranif0",
    "rtranif1",
    "scalared",
    "shortint",
    "signed",
    "small",
    "specify",
    "specparam",
    "static",
    "string",
    "strong0",
    "strong1",
    "struct",
    "super",
    "supply0",
    "supply1",
    "table",
    "task",
    "this",
    "time",
    "tran",
    "tranif0",
    "tranif1",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "trireg",
    "typedef",
    "union",
    "unique",
    "unique0",
    "unsigned",
    "vectored",
    "virtual",
    "void",
    "wait",
    "wand",
    "weak0",
    "weak1",
    "while",
    "wire",
    "wor",
    "xnor",
    "xor",
];

/// The macro a directive token uses (`` `CNT_WIDTH `` -> `CNT_WIDTH`), or
/// `None` for compiler directives such as `` `include ``.
#[must_use]
pub fn macro_use(token: &str) -> Option<&str> {
    let name = token.strip_prefix('`')?;
    (!name.is_empty() && !DIRECTIVES.contains(&name)).then_some(name)
}

/// Directives that are not macro uses.
const DIRECTIVES: &[&str] = &[
    "define",
    "undef",
    "ifdef",
    "ifndef",
    "elsif",
    "else",
    "endif",
    "include",
    "timescale",
    "default_nettype",
    "resetall",
    "celldefine",
    "endcelldefine",
    "line",
    "pragma",
    "begin_keywords",
    "end_keywords",
    "unconnected_drive",
    "nounconnected_drive",
    "undefineall",
];

const DIRECTION: &[&str] = &["input", "output", "inout", "ref"];
const NET_TYPES: &[&str] = &[
    "wire", "reg", "logic", "tri", "tri0", "tri1", "wand", "wor", "triand", "trior", "trireg",
    "supply0", "supply1", "integer", "genvar", "bit", "byte", "int", "shortint", "longint", "real",
    "time", "uwire",
];

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// Splits Verilog/SystemVerilog source into tokens.
#[must_use]
pub fn lex(src: &str) -> Vec<Tok> {
    let mut c = Cursor::new(src);
    let mut out = Vec::new();
    while let Some(ch) = c.peek() {
        let start = c.pos;
        let kind = if ch.is_whitespace() {
            c.eat_while(char::is_whitespace);
            TokKind::Space
        } else if c.starts_with("//") {
            c.eat_while(|x| x != '\n');
            TokKind::Comment
        } else if c.starts_with("/*") {
            c.bump();
            c.bump();
            c.skip_past("*/");
            TokKind::Comment
        } else if ch == '"' {
            c.bump();
            while let Some(x) = c.bump() {
                if x == '\\' {
                    c.bump();
                } else if x == '"' || x == '\n' {
                    break;
                }
            }
            TokKind::Str
        } else if ch == '`' {
            c.bump();
            c.eat_while(is_ident_char);
            TokKind::Directive
        } else if ch == '\\' {
            // Escaped identifier: up to white space.
            c.bump();
            c.eat_while(|x| !x.is_whitespace());
            TokKind::Ident
        } else if ch == '$' {
            c.bump();
            c.eat_while(is_ident_char);
            TokKind::Keyword
        } else if ch.is_ascii_digit()
            || (ch == '\'' && c.peek2().is_some_and(|n| "bodhBODHsS".contains(n)))
        {
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_' || x == '\'' || x == '.');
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
        out.push(Tok {
            kind,
            start,
            end: c.pos,
        });
    }
    out
}

/// Significant tokens (no space, no comments) with their text.
fn significant<'a>(src: &'a str, toks: &[Tok]) -> Vec<(Tok, &'a str)> {
    toks.iter()
        .filter(|t| !matches!(t.kind, TokKind::Space | TokKind::Comment))
        .map(|t| (*t, t.text(src)))
        .collect()
}

/// Finds declarations and mentions in one Verilog/SystemVerilog file.
#[must_use]
#[allow(clippy::too_many_lines)] // one linear pattern scan reads best in one place
pub fn analyse(src: &str) -> FileFacts {
    let toks = lex(src);
    let sig = significant(src, &toks);
    let mut facts = FileFacts::default();
    let mut def_at = vec![false; sig.len()];
    let mut parent: Option<usize> = None; // index into facts.decls of the module
    let mut i = 0;
    let decl = |facts: &mut FileFacts, def_at: &mut Vec<bool>, j: usize, kind, parent| {
        // A token is declared at most once (patterns can overlap, e.g.
        // `parameter type T = x, int W = 1` matches both scans).
        if def_at[j] {
            return facts
                .decls
                .iter()
                .position(|d| d.offset == sig[j].0.start)
                .unwrap_or(0);
        }
        def_at[j] = true;
        facts.decls.push(Decl {
            name: sig[j].1.to_owned(),
            kind,
            offset: sig[j].0.start,
            parent,
        });
        facts.decls.len() - 1
    };

    while i < sig.len() {
        let (tok, text) = sig[i];
        let prev = if i > 0 { sig[i - 1].1 } else { ";" };
        match (tok.kind, text) {
            (
                TokKind::Keyword,
                "module" | "macromodule" | "interface" | "program" | "package" | "class",
            ) => {
                let kind = match text {
                    "interface" => SymbolKind::Interface,
                    "package" => SymbolKind::Package,
                    _ => SymbolKind::Module,
                };
                // `interface class`, lifetime keywords: take the next identifier.
                if let Some(j) =
                    (i + 1..sig.len().min(i + 4)).find(|&j| sig[j].0.kind == TokKind::Ident)
                {
                    let d = decl(&mut facts, &mut def_at, j, kind, None);
                    if kind != SymbolKind::Package {
                        parent = Some(d);
                    }
                    i = j;
                }
            }
            (TokKind::Keyword, "endmodule" | "endinterface" | "endprogram" | "endclass") => {
                parent = None;
            }
            (TokKind::Keyword, "function" | "task") => {
                // Name is the last identifier before the first '(' or ';'.
                let mut name = None;
                let mut j = i + 1;
                while j < sig.len() && sig[j].1 != "(" && sig[j].1 != ";" {
                    if sig[j].0.kind == TokKind::Ident {
                        name = Some(j);
                    }
                    j += 1;
                }
                if let Some(n) = name {
                    decl(&mut facts, &mut def_at, n, SymbolKind::Function, parent);
                }
            }
            (TokKind::Keyword, "parameter" | "localparam" | "specparam") => {
                let mut depth = 0i32;
                let mut j = i + 1;
                while j < sig.len() {
                    let t = sig[j].1;
                    match t {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => {
                            depth -= 1;
                            if depth < 0 {
                                break;
                            }
                        }
                        ";" | "parameter" | "localparam" if depth == 0 => break,
                        "=" if depth == 0 && j > 0 && sig[j - 1].0.kind == TokKind::Ident => {
                            decl(
                                &mut facts,
                                &mut def_at,
                                j - 1,
                                SymbolKind::Parameter,
                                parent,
                            );
                        }
                        _ => {}
                    }
                    j += 1;
                }
            }
            (TokKind::Keyword, kw)
                if DIRECTION.contains(&kw)
                    || (NET_TYPES.contains(&kw)
                        && !DIRECTION.contains(&prev)
                        && !NET_TYPES.contains(&prev)) =>
            {
                let kind = if DIRECTION.contains(&kw) {
                    SymbolKind::Port
                } else if matches!(
                    kw,
                    "wire"
                        | "tri"
                        | "tri0"
                        | "tri1"
                        | "wand"
                        | "wor"
                        | "triand"
                        | "trior"
                        | "trireg"
                        | "supply0"
                        | "supply1"
                        | "uwire"
                ) {
                    SymbolKind::Net
                } else {
                    SymbolKind::Variable
                };
                let mut depth = 0i32;
                let mut j = i + 1;
                while j < sig.len() {
                    let (word, word_text) = sig[j];
                    match word_text {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => {
                            depth -= 1;
                            if depth < 0 {
                                break;
                            }
                        }
                        ";" if depth == 0 => break,
                        _ if depth == 0
                            && word.kind == TokKind::Keyword
                            && DIRECTION.contains(&word_text) =>
                        {
                            break;
                        }
                        _ => {}
                    }
                    if depth == 0 && word.kind == TokKind::Ident {
                        let next = sig.get(j + 1).map_or(";", |n| n.1);
                        if matches!(next, "," | ";" | ")" | "=" | "[") {
                            decl(&mut facts, &mut def_at, j, kind, parent);
                        }
                    }
                    j += 1;
                }
            }
            (TokKind::Directive, "`define") => {
                if let Some(j) = sig
                    .get(i + 1)
                    .filter(|n| n.0.kind == TokKind::Ident)
                    .map(|_| i + 1)
                {
                    decl(&mut facts, &mut def_at, j, SymbolKind::Macro, None);
                    i = j;
                }
            }
            (TokKind::Ident, _)
                if parent.is_some()
                    && matches!(
                        prev,
                        ";" | "begin" | "end" | "generate" | "else" | ")" | ":"
                    ) =>
            {
                // Instance: TYPE [#( ... )] NAME ( ...
                let mut j = i + 1;
                if sig.get(j).is_some_and(|n| n.1 == "#") {
                    j += 1;
                    if sig.get(j).is_some_and(|n| n.1 == "(") {
                        let mut depth = 0i32;
                        while j < sig.len() {
                            match sig[j].1 {
                                "(" => depth += 1,
                                ")" => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            j += 1;
                        }
                        j += 1;
                    }
                }
                let is_inst = sig.get(j).is_some_and(|n| n.0.kind == TokKind::Ident)
                    && sig.get(j + 1).is_some_and(|n| n.1 == "(" || n.1 == "[");
                if is_inst {
                    facts.mentions.push(Mention {
                        name: text.to_owned(),
                        offset: tok.start,
                        kind: ReferenceKind::Instantiation,
                        context: parent,
                    });
                    def_at[i] = true; // already recorded as an instantiation
                    decl(&mut facts, &mut def_at, j, SymbolKind::Instance, parent);
                }
            }
            _ => {}
        }
        i += 1;
    }

    for (j, (tok, text)) in sig.iter().enumerate() {
        if def_at[j] {
            continue;
        }
        let name = match tok.kind {
            TokKind::Ident => *text,
            TokKind::Directive => {
                let n = &text[1..];
                if n.is_empty() || DIRECTIVES.contains(&n) {
                    continue;
                }
                n
            }
            _ => continue,
        };
        facts.mentions.push(Mention {
            name: name.to_owned(),
            offset: tok.start,
            kind: ReferenceKind::Use,
            context: None,
        });
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r"`define WIDTH 8
module top #(parameter N = 2, parameter M = 3) (
  input  wire       clk,
  input  wire [1:0] key,
  output reg  [`WIDTH-1:0] led
);
  wire tick; // a comment with module fake
  localparam DIV = 10;
  blink_div #(.DIV(DIV)) u_div (.clk(clk), .tick(tick));
  function automatic [3:0] inc(input [3:0] x); inc = x + 1; endfunction
  always @(posedge clk) led <= led + 1;
endmodule
";

    fn names(f: &FileFacts, k: SymbolKind) -> Vec<&str> {
        f.decls
            .iter()
            .filter(|d| d.kind == k)
            .map(|d| d.name.as_str())
            .collect()
    }

    #[test]
    fn keywords_are_sorted_for_binary_search() {
        let mut s = KEYWORDS.to_vec();
        s.sort_unstable();
        assert_eq!(s, KEYWORDS);
    }

    #[test]
    fn finds_declarations() {
        let f = analyse(SRC);
        assert_eq!(names(&f, SymbolKind::Module), ["top"]);
        assert_eq!(names(&f, SymbolKind::Macro), ["WIDTH"]);
        assert_eq!(names(&f, SymbolKind::Parameter), ["N", "M", "DIV"]);
        assert_eq!(names(&f, SymbolKind::Port), ["clk", "key", "led", "x"]);
        assert_eq!(names(&f, SymbolKind::Net), ["tick"]);
        assert_eq!(names(&f, SymbolKind::Instance), ["u_div"]);
        assert_eq!(names(&f, SymbolKind::Function), ["inc"]);
        let top = f.decls.iter().position(|d| d.name == "top");
        assert!(
            f.decls
                .iter()
                .filter(|d| d.kind == SymbolKind::Port)
                .all(|d| d.parent == top)
        );
    }

    #[test]
    fn overlapping_patterns_declare_a_name_once() {
        // From intel/fpga-partial-reconfig (MIT): typed parameters.
        let f = analyse("class c #(parameter type T = x, int A = -1, int B = -1);\nendclass\n");
        let mut offsets: Vec<usize> = f.decls.iter().map(|d| d.offset).collect();
        let n = offsets.len();
        offsets.dedup();
        assert_eq!(offsets.len(), n, "{:?}", f.decls);
        assert_eq!(names(&f, SymbolKind::Parameter), ["T", "A", "B"]);
    }

    #[test]
    fn finds_instantiations_and_mentions() {
        let f = analyse(SRC);
        let inst: Vec<_> = f
            .mentions
            .iter()
            .filter(|m| m.kind == ReferenceKind::Instantiation)
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(inst, ["blink_div"]);
        let uses = |n: &str| {
            f.mentions
                .iter()
                .filter(|m| m.name == n && m.kind == ReferenceKind::Use)
                .count()
        };
        assert_eq!(uses("clk"), 3, "(.clk(clk) twice, posedge clk)");
        assert_eq!(uses("WIDTH"), 1, "macro use");
        assert_eq!(uses("fake"), 0, "comments are ignored");
        assert_eq!(uses("posedge"), 0, "keywords are not mentions");
    }
}
