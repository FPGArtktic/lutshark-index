// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Lexer for Tcl-based files (SDC, QSF, QIP, `_hw.tcl`, Tcl).
//!
//! Only *mentions* of names are extracted: words that look like design
//! object names, with bus indices and hierarchy separators split off. No
//! command is interpreted and no constraint relation is derived; per
//! ADR-0002 the meaning of these files comes only from the sandboxed Tcl
//! interpreter. Mentions are therefore always heuristic.

use lutshark_model::ReferenceKind;

use crate::token::{Cursor, Tok, TokKind};
use crate::{FileFacts, Mention};

/// Words never reported as mentions: Tcl built-ins and the Quartus/SDC
/// commands of the substitute table (lowercase, sorted).
pub const COMMANDS: &[&str] = &[
    "add_fileset",
    "add_fileset_file",
    "add_interface",
    "add_interface_port",
    "add_parameter",
    "append",
    "array",
    "break",
    "catch",
    "concat",
    "continue",
    "create_clock",
    "create_generated_clock",
    "derive_clock_uncertainty",
    "derive_pll_clocks",
    "dict",
    "else",
    "elseif",
    "error",
    "expr",
    "for",
    "foreach",
    "format",
    "get_cells",
    "get_clocks",
    "get_keepers",
    "get_nets",
    "get_pins",
    "get_ports",
    "get_registers",
    "if",
    "incr",
    "join",
    "lappend",
    "lassign",
    "lindex",
    "linsert",
    "list",
    "llength",
    "lrange",
    "lrepeat",
    "lreplace",
    "lreverse",
    "lsearch",
    "lset",
    "lsort",
    "package",
    "proc",
    "regexp",
    "regsub",
    "return",
    "scan",
    "set",
    "set_clock_groups",
    "set_clock_latency",
    "set_clock_uncertainty",
    "set_false_path",
    "set_global_assignment",
    "set_input_delay",
    "set_instance_assignment",
    "set_interface_property",
    "set_location_assignment",
    "set_max_delay",
    "set_max_skew",
    "set_min_delay",
    "set_module_property",
    "set_multicycle_path",
    "set_output_delay",
    "set_parameter",
    "set_parameter_property",
    "split",
    "string",
    "subst",
    "switch",
    "unset",
    "upvar",
    "variable",
    "while",
];

/// Splits a Tcl-based file into tokens.
#[must_use]
pub fn lex(src: &str) -> Vec<Tok> {
    let mut c = Cursor::new(src);
    let mut out = Vec::new();
    let mut command_start = true;
    while let Some(ch) = c.peek() {
        let start = c.pos;
        let kind = if ch == '\n' || ch == ';' {
            c.bump();
            command_start = true;
            if ch == '\n' {
                TokKind::Space
            } else {
                TokKind::Punct
            }
        } else if ch.is_whitespace() {
            c.eat_while(|x| x.is_whitespace() && x != '\n');
            TokKind::Space
        } else if ch == '#' && command_start {
            c.eat_while(|x| x != '\n');
            TokKind::Comment
        } else if ch == '"' {
            c.bump();
            while let Some(x) = c.bump() {
                if x == '\\' {
                    c.bump();
                } else if x == '"' {
                    break;
                }
            }
            command_start = false;
            TokKind::Str
        } else if ch == '[' || ch == '{' {
            c.bump();
            command_start = ch == '[';
            TokKind::Punct
        } else if "]}()|*:.,\\/<>=+!&".contains(ch) {
            c.bump();
            TokKind::Punct
        } else if ch == '-' && c.peek2().is_some_and(|n| n.is_ascii_alphabetic()) {
            c.bump();
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_');
            command_start = false;
            TokKind::Directive
        } else if ch == '$' {
            c.bump();
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_' || x == ':');
            command_start = false;
            TokKind::Keyword
        } else if ch.is_ascii_digit() {
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '.' || x == '_');
            command_start = false;
            TokKind::Number
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            c.eat_while(|x| x.is_ascii_alphanumeric() || x == '_');
            let word = &src[start..c.pos];
            let k = if command_start || COMMANDS.binary_search(&word).is_ok() {
                TokKind::Keyword
            } else {
                TokKind::Ident
            };
            command_start = false;
            k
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

/// Finds name mentions in one Tcl-based file.
#[must_use]
pub fn analyse(src: &str) -> FileFacts {
    let toks = lex(src);
    let mut facts = FileFacts::default();
    let mut after_name_option = false;
    for t in toks.iter().filter(|t| t.kind != TokKind::Space) {
        let text = t.text(src);
        match t.kind {
            TokKind::Directive => after_name_option = text == "-name",
            TokKind::Ident if after_name_option => after_name_option = false,
            TokKind::Ident => facts.mentions.push(Mention {
                name: text.to_owned(),
                offset: t.start,
                kind: ReferenceKind::Use,
                context: None,
            }),
            _ => after_name_option = false,
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_sorted() {
        let mut s = COMMANDS.to_vec();
        s.sort_unstable();
        assert_eq!(s, COMMANDS);
    }

    #[test]
    fn mentions_skip_commands_options_variables_and_comments() {
        let src = "# create_clock on fake\nset p 20\ncreate_clock -name clk_50 -period $p [get_ports {clk}]\n\
                   set_location_assignment PIN_P11 -to led[0]\n\
                   set_instance_assignment -name IO_STANDARD \"3.3-V LVTTL\" -to key[*]\n\
                   set_false_path -from [get_registers *u_sync|q*]\n";
        let f = analyse(src);
        let names: Vec<_> = f.mentions.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["p", "clk", "PIN_P11", "led", "key", "u_sync", "q"]);
    }
}
