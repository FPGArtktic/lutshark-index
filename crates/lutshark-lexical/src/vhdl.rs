// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! VHDL lexer and declaration finder (case-insensitive, heuristic).

use lutshark_model::{ReferenceKind, SymbolKind};

use crate::token::{Cursor, Tok, TokKind};
use crate::{Decl, FileFacts, Mention};

/// Reserved words of VHDL-2008 (lowercase, sorted).
pub const KEYWORDS: &[&str] = &[
    "abs",
    "access",
    "after",
    "alias",
    "all",
    "and",
    "architecture",
    "array",
    "assert",
    "assume",
    "attribute",
    "begin",
    "block",
    "body",
    "buffer",
    "bus",
    "case",
    "component",
    "configuration",
    "constant",
    "context",
    "cover",
    "default",
    "disconnect",
    "downto",
    "else",
    "elsif",
    "end",
    "entity",
    "exit",
    "fairness",
    "file",
    "for",
    "force",
    "function",
    "generate",
    "generic",
    "group",
    "guarded",
    "if",
    "impure",
    "in",
    "inertial",
    "inout",
    "is",
    "label",
    "library",
    "linkage",
    "literal",
    "loop",
    "map",
    "mod",
    "nand",
    "new",
    "next",
    "nor",
    "not",
    "null",
    "of",
    "on",
    "open",
    "or",
    "others",
    "out",
    "package",
    "parameter",
    "port",
    "postponed",
    "procedure",
    "process",
    "property",
    "protected",
    "pure",
    "range",
    "record",
    "register",
    "reject",
    "release",
    "rem",
    "report",
    "restrict",
    "return",
    "rol",
    "ror",
    "select",
    "sequence",
    "severity",
    "shared",
    "signal",
    "sla",
    "sll",
    "sra",
    "srl",
    "strong",
    "subtype",
    "then",
    "to",
    "transport",
    "type",
    "unaffected",
    "units",
    "until",
    "use",
    "variable",
    "vmode",
    "vprop",
    "vunit",
    "wait",
    "when",
    "while",
    "with",
    "xnor",
    "xor",
];

fn is_kw(s: &str) -> bool {
    KEYWORDS
        .binary_search(&s.to_ascii_lowercase().as_str())
        .is_ok()
}

/// Splits VHDL source into tokens.
#[must_use]
pub fn lex(src: &str) -> Vec<Tok> {
    let mut c = Cursor::new(src);
    let mut out: Vec<Tok> = Vec::new();
    while let Some(ch) = c.peek() {
        let start = c.pos;
        let prev_sig = out
            .iter()
            .rev()
            .find(|t| !matches!(t.kind, TokKind::Space | TokKind::Comment));
        let kind = if ch.is_whitespace() {
            c.eat_while(char::is_whitespace);
            TokKind::Space
        } else if c.starts_with("--") {
            c.eat_while(|x| x != '\n');
            TokKind::Comment
        } else if c.starts_with("/*") {
            c.bump();
            c.bump();
            c.skip_past("*/");
            TokKind::Comment
        } else if ch == '"' {
            c.bump();
            c.eat_while(|x| x != '"' && x != '\n');
            c.bump();
            TokKind::Str
        } else if ch == '\'' {
            // Character literal 'x' unless this is an attribute tick
            // (after a name or a closing parenthesis).
            let tick = prev_sig.is_some_and(|t| {
                t.kind == TokKind::Ident || (t.kind == TokKind::Punct && t.text(src) == ")")
            });
            c.bump();
            if !tick && src.get(c.pos..).and_then(|r| r.chars().nth(1)) == Some('\'') {
                c.bump();
                c.bump();
                TokKind::Str
            } else {
                TokKind::Punct
            }
        } else if ch == '\\' {
            c.bump();
            c.eat_while(|x| x != '\\' && x != '\n');
            c.bump();
            TokKind::Ident
        } else if ch.is_ascii_digit() {
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_' || x == '.' || x == '#');
            TokKind::Number
        } else if ch.is_ascii_alphabetic() {
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_');
            if is_kw(&src[start..c.pos]) {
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

/// Finds declarations and mentions in one VHDL file.
#[must_use]
#[allow(clippy::too_many_lines)] // one linear pattern scan reads best in one place
pub fn analyse(src: &str) -> FileFacts {
    let toks = lex(src);
    let sig: Vec<(Tok, String)> = toks
        .iter()
        .filter(|t| !matches!(t.kind, TokKind::Space | TokKind::Comment))
        .map(|t| (*t, t.text(src).to_ascii_lowercase()))
        .collect();
    let raw = |j: usize| sig[j].0.text(src).to_owned();
    let mut facts = FileFacts::default();
    let mut used = vec![false; sig.len()];
    let mut unit: Option<usize> = None;
    let kw = |j: usize, w: &str| {
        sig.get(j)
            .is_some_and(|s| s.0.kind == TokKind::Keyword && s.1 == w)
    };
    let ident = |j: usize| sig.get(j).is_some_and(|s| s.0.kind == TokKind::Ident);

    let mut i = 0;
    while i < sig.len() {
        let prev = if i > 0 { sig[i - 1].1.as_str() } else { ";" };
        let mut push_decl =
            |facts: &mut FileFacts, j: usize, kind: SymbolKind, parent: Option<usize>| {
                if used[j] {
                    return facts
                        .decls
                        .iter()
                        .position(|d| d.offset == sig[j].0.start)
                        .unwrap_or(0);
                }
                used[j] = true;
                facts.decls.push(Decl {
                    name: raw(j),
                    kind,
                    offset: sig[j].0.start,
                    parent,
                });
                facts.decls.len() - 1
            };
        if kw(i, "entity") && prev != ":" && ident(i + 1) && kw(i + 2, "is") {
            unit = Some(push_decl(&mut facts, i + 1, SymbolKind::Entity, None));
        } else if kw(i, "architecture") && ident(i + 1) && kw(i + 2, "of") && ident(i + 3) {
            unit = Some(push_decl(&mut facts, i + 1, SymbolKind::Architecture, None));
        } else if kw(i, "package") && !kw(i + 1, "body") && ident(i + 1) && kw(i + 2, "is") {
            unit = Some(push_decl(&mut facts, i + 1, SymbolKind::Package, None));
        } else if (kw(i, "function") || kw(i, "procedure")) && ident(i + 1) {
            push_decl(&mut facts, i + 1, SymbolKind::Function, unit);
        } else if kw(i, "signal") || kw(i, "variable") || kw(i, "constant") {
            let kind = match sig[i].1.as_str() {
                "signal" => SymbolKind::Net,
                "constant" => SymbolKind::Parameter,
                _ => SymbolKind::Variable,
            };
            let mut j = i + 1;
            while ident(j) {
                push_decl(&mut facts, j, kind, unit);
                if sig.get(j + 1).is_some_and(|s| s.1 == ",") {
                    j += 2;
                } else {
                    break;
                }
            }
        } else if (kw(i, "port") || kw(i, "generic")) && sig.get(i + 1).is_some_and(|s| s.1 == "(")
        {
            // name {, name} : [mode] type ; ... )
            let kind = if sig[i].1 == "port" {
                SymbolKind::Port
            } else {
                SymbolKind::Parameter
            };
            let mut depth = 0i32;
            let mut j = i + 1;
            let mut expecting_names = true;
            while j < sig.len() {
                match sig[j].1.as_str() {
                    "(" => {
                        depth += 1;
                        if depth == 1 {
                            expecting_names = true;
                        }
                    }
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    ";" if depth == 1 => expecting_names = true,
                    ":" if depth == 1 => expecting_names = false,
                    _ if depth == 1 && expecting_names && sig[j].0.kind == TokKind::Ident => {
                        push_decl(&mut facts, j, kind, unit);
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else if ident(i) && sig.get(i + 1).is_some_and(|s| s.1 == ":") {
            // Instantiation: label : [entity lib.] name [(arch)] {generic|port} map
            //                label : component name ...
            let mut j = i + 2;
            let direct = kw(j, "entity");
            if direct || kw(j, "component") {
                j += 1;
            }
            if direct && ident(j) && sig.get(j + 1).is_some_and(|s| s.1 == ".") {
                j += 2;
            }
            let mut k = j + 1;
            if sig.get(k).is_some_and(|s| s.1 == "(")
                && ident(k + 1)
                && sig.get(k + 2).is_some_and(|s| s.1 == ")")
            {
                k += 3;
            }
            let maps = (kw(k, "port") || kw(k, "generic")) && kw(k + 1, "map");
            if ident(j) && (direct || maps || kw(i + 2, "component")) {
                push_decl(&mut facts, i, SymbolKind::Instance, unit);
                used[j] = true;
                facts.mentions.push(Mention {
                    name: raw(j),
                    offset: sig[j].0.start,
                    kind: ReferenceKind::Instantiation,
                    context: unit,
                });
                i = j;
            }
        }
        i += 1;
    }
    for (j, (tok, _)) in sig.iter().enumerate() {
        // Attribute names after a tick (clk'event) are not object names.
        let after_tick = j > 0 && sig[j - 1].1 == "'";
        if used[j] || tok.kind != TokKind::Ident || after_tick {
            continue;
        }
        facts.mentions.push(Mention {
            name: raw(j),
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

    const SRC: &str = "library ieee; use ieee.std_logic_1164.all;
-- entity fake is
entity Counter is
  generic (WIDTH : natural := 8);
  port (clk, rst : in std_logic; q : out std_logic_vector(WIDTH-1 downto 0));
end entity;
architecture rtl of counter is
  signal cnt : unsigned(WIDTH-1 downto 0);
  constant ZERO : natural := 0;
begin
  u0 : entity work.divider port map (clk => clk, tick => open);
  u1 : divider generic map (N => 2) port map (clk, open);
  process (clk) begin if clk'event and clk = '1' then cnt <= cnt + 1; end if; end process;
end architecture;
";

    fn names(f: &FileFacts, k: SymbolKind) -> Vec<&str> {
        f.decls
            .iter()
            .filter(|d| d.kind == k)
            .map(|d| d.name.as_str())
            .collect()
    }

    #[test]
    fn keywords_are_sorted() {
        let mut s = KEYWORDS.to_vec();
        s.sort_unstable();
        assert_eq!(s, KEYWORDS);
    }

    #[test]
    fn finds_declarations() {
        let f = analyse(SRC);
        assert_eq!(names(&f, SymbolKind::Entity), ["Counter"]);
        assert_eq!(names(&f, SymbolKind::Architecture), ["rtl"]);
        assert_eq!(names(&f, SymbolKind::Port), ["clk", "rst", "q"]);
        assert_eq!(names(&f, SymbolKind::Parameter), ["WIDTH", "ZERO"]);
        assert_eq!(names(&f, SymbolKind::Net), ["cnt"]);
        assert_eq!(names(&f, SymbolKind::Instance), ["u0", "u1"]);
    }

    #[test]
    fn finds_instantiations_and_ignores_ticks_and_comments() {
        let f = analyse(SRC);
        let inst: Vec<_> = f
            .mentions
            .iter()
            .filter(|m| m.kind == ReferenceKind::Instantiation)
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(inst, ["divider", "divider"]);
        assert!(
            f.mentions.iter().any(|m| m.name == "counter"),
            "architecture of counter"
        );
        assert!(!f.mentions.iter().any(|m| m.name == "fake"));
        assert!(
            !f.mentions.iter().any(|m| m.name == "event"),
            "attribute after tick is punct+ident"
        );
    }
}
