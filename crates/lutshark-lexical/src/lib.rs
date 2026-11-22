// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Lexical identifier index, in the spirit of Bootlin Elixir.
//!
//! Every file is split into tokens; declarations are recognised by keyword
//! patterns (like ctags) and every other identifier becomes a mention.
//! Mentions are then linked to declarations of the same name: same file
//! first, then the whole commit. There is no preprocessing, elaboration or
//! Tcl evaluation, so:
//!
//! # Invariants
//!
//! * Every reference is [`Confidence::Heuristic`] (a single plausible
//!   declaration) or [`Confidence::Unresolved`] (none, or ambiguous; the
//!   detail says which). Nothing produced here is `Resolved` or `Exact`.
//! * Tcl-based files only yield mentions (`ReferenceKind::Use`); no
//!   constraint relation is claimed (ADR-0002, ADR-0005).
//! * C/C++ names are linked only to C/C++ declarations, and HDL and Tcl
//!   names only to HDL declarations: software and hardware share names by
//!   accident, not by meaning.
//! * Every input file gets a coverage entry, `partial` with the reason
//!   that only a lexical index was built.
//!
//! The same lexers drive syntax highlighting in the web UI ([`highlight`]),
//! which also covers Platform Designer XML ([`xml`]); those files are
//! indexed by their own frontend, not here.

pub mod c;
pub mod tcl;
mod token;
pub mod verilog;
pub mod vhdl;
pub mod xml;

use std::collections::BTreeMap;

pub use token::{LineIndex, Tok, TokKind};

use lutshark_model::{
    Confidence, CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput,
    FrontendOutput, Language, Location, Position, Reference, ReferenceKind, ReferenceTarget,
    RepoPath, Symbol, SymbolId, SymbolKind,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "lexical";

/// Coverage reason of an HDL file: a limitation of this index by design,
/// not a defect of the file.
pub const REASON_HDL: &str =
    "lexical index only: declarations by pattern, references by name (heuristic, no elaboration)";

/// Coverage reason of a C or C++ file (by design, see [`REASON_HDL`]).
pub const REASON_C: &str = "lexical index only: declarations by pattern without preprocessor, references by name (heuristic)";

/// Coverage reason of a Tcl script that is not a Quartus constraint or
/// component file (by design, see [`REASON_HDL`]).
pub const REASON_TCL: &str = "lexical index only: a Tcl script that is not an SDC, QSF, QIP or _hw.tcl file is not evaluated; names in it are mentions, without constraint semantics";

/// Whether a coverage reason is one of this frontend's by-design
/// limitations ([`REASON_HDL`], [`REASON_C`], [`REASON_TCL`]), as opposed to
/// something a file contained that was not understood.
#[must_use]
pub fn is_by_design(reason: &str) -> bool {
    [REASON_HDL, REASON_C, REASON_TCL].contains(&reason)
}

/// A declaration found in one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    /// Name as written.
    pub name: String,
    /// What it declares.
    pub kind: SymbolKind,
    /// Byte offset of the name.
    pub offset: usize,
    /// Index of the enclosing declaration (module, entity, ...) in the same
    /// file's list.
    pub parent: Option<usize>,
}

/// A use of a name in one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    /// Name as written.
    pub name: String,
    /// Byte offset.
    pub offset: usize,
    /// `Use` or `Instantiation`.
    pub kind: ReferenceKind,
    /// Enclosing declaration, if known.
    pub context: Option<usize>,
}

/// What the lexer found in one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFacts {
    /// Declarations.
    pub decls: Vec<Decl>,
    /// Mentions.
    pub mentions: Vec<Mention>,
}

/// Which lexer applies to a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Verilog,
    Vhdl,
    Tcl,
    C,
}

fn family(lang: Language) -> Option<Family> {
    match lang {
        Language::Verilog | Language::SystemVerilog => Some(Family::Verilog),
        Language::Vhdl => Some(Family::Vhdl),
        Language::Sdc | Language::Qsf | Language::Qip | Language::HwTcl | Language::Tcl => {
            Some(Family::Tcl)
        }
        Language::C | Language::Cpp => Some(Family::C),
        _ => None,
    }
}

/// Hardware description and constraints, or software. Names are linked
/// only within one domain: a C function and a Verilog net that share a
/// name are unrelated.
fn software(lang: Language) -> bool {
    family(lang) == Some(Family::C)
}

/// Tokens of `src` for syntax highlighting, if the language is supported.
#[must_use]
pub fn highlight(lang: Language, src: &str) -> Option<Vec<Tok>> {
    if matches!(lang, Language::Qsys | Language::Ip) {
        return Some(xml::lex(src));
    }
    Some(match family(lang)? {
        Family::Verilog => verilog::lex(src),
        Family::Vhdl => vhdl::lex(src),
        Family::Tcl => tcl::lex(src),
        Family::C => c::lex(src),
    })
}

/// Facts of one file, if the language is supported.
#[must_use]
pub fn analyse(lang: Language, src: &str) -> Option<FileFacts> {
    Some(match family(lang)? {
        Family::Verilog => verilog::analyse(src),
        Family::Vhdl => vhdl::analyse(src),
        Family::Tcl => tcl::analyse(src),
        Family::C => c::analyse(src),
    })
}

/// Key under which names are matched: VHDL is case-insensitive, so all
/// matching is case-insensitive; the exact spelling is kept for display.
#[must_use]
pub fn name_key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

/// The lexical frontend.
#[derive(Debug, Clone, Default)]
pub struct LexicalFrontend;

impl LexicalFrontend {
    /// Creates the frontend.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

struct Analysed {
    path: RepoPath,
    lang: Language,
    facts: FileFacts,
    lines: LineIndexOwned,
    decl_ids: Vec<SymbolId>,
}

/// Line starts of a file, kept after the text is gone.
struct LineIndexOwned {
    starts: Vec<usize>,
    text: String,
}

impl LineIndexOwned {
    fn position(&self, offset: usize) -> Position {
        let line = self.starts.partition_point(|s| *s <= offset).max(1);
        let start = self.starts[line - 1];
        let col = self
            .text
            .get(start..offset)
            .map_or(0, |s| s.chars().count())
            + 1;
        Position::new(
            u32::try_from(line).unwrap_or(u32::MAX),
            u32::try_from(col).unwrap_or(u32::MAX),
        )
        // Both values are at least 1 by construction.
        .unwrap_or(Position::START)
    }
}

fn kind_tag(k: SymbolKind) -> &'static str {
    match k {
        SymbolKind::Module => "module",
        SymbolKind::Interface => "interface",
        SymbolKind::Package => "package",
        SymbolKind::Entity => "entity",
        SymbolKind::Architecture => "architecture",
        SymbolKind::Port => "port",
        SymbolKind::Net => "net",
        SymbolKind::Variable => "variable",
        SymbolKind::Parameter => "parameter",
        SymbolKind::Instance => "instance",
        SymbolKind::Function => "function",
        SymbolKind::Macro => "macro",
        SymbolKind::Type => "type",
        _ => "symbol",
    }
}

impl Frontend for LexicalFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        Language::from_path(path).and_then(family).is_some()
    }

    #[allow(clippy::too_many_lines)] // coverage, symbols, then references, in order
    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        let info = self.info();
        let prov = info.provenance(&input.commit);
        let mut out = FrontendOutput::empty(info, input.commit.clone());
        let mut files = Vec::new();

        for f in &input.files {
            let Some(lang) = Language::from_path(&f.path).filter(|l| family(*l).is_some()) else {
                out.coverage.record(
                    f.path.clone(),
                    Language::from_path(&f.path),
                    CoverageStatus::Skipped {
                        reason: "language not supported by the lexical index".to_owned(),
                    },
                );
                continue;
            };
            let text = String::from_utf8_lossy(&f.content).into_owned();
            let facts = analyse(lang, &text).unwrap_or_default();
            let reason = match family(lang) {
                Some(Family::Tcl) => REASON_TCL,
                Some(Family::C) => REASON_C,
                _ => REASON_HDL,
            };
            out.coverage.record(
                f.path.clone(),
                Some(lang),
                CoverageStatus::Partial {
                    reason: reason.to_owned(),
                },
            );
            let mut starts = vec![0];
            starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
            files.push(Analysed {
                path: f.path.clone(),
                lang,
                facts,
                lines: LineIndexOwned { starts, text },
                decl_ids: Vec::new(),
            });
        }

        // Symbols.
        let mut by_name: BTreeMap<String, Vec<(usize, SymbolId)>> = BTreeMap::new();
        let mut emitted: std::collections::BTreeSet<SymbolId> = std::collections::BTreeSet::new();
        for (fi, file) in files.iter_mut().enumerate() {
            let mut ids = Vec::with_capacity(file.facts.decls.len());
            for d in &file.facts.decls {
                let pos = file.lines.position(d.offset);
                let id = SymbolId::new(format!(
                    "lex:{}:{}:{}:{}:{}",
                    kind_tag(d.kind),
                    file.path,
                    pos.line(),
                    pos.column(),
                    d.name
                ))
                .map_err(|e| FrontendError::Backend(e.to_string()))?;
                ids.push(id);
            }
            for (di, d) in file.facts.decls.iter().enumerate() {
                // The same declaration found twice (the heuristics see both
                // branches of an `#if`) is one symbol; a duplicate id would
                // make the whole commit's output invalid.
                if !emitted.insert(ids[di].clone()) {
                    continue;
                }
                let pos = file.lines.position(d.offset);
                out.symbols.push(Symbol {
                    id: ids[di].clone(),
                    name: d.name.clone(),
                    kind: d.kind,
                    language: file.lang,
                    location: Location::new(file.path.clone(), pos),
                    parent: d.parent.and_then(|p| ids.get(p).cloned()),
                    provenance: prov.clone(),
                });
                by_name
                    .entry(name_key(&d.name))
                    .or_default()
                    .push((fi, ids[di].clone()));
            }
            file.decl_ids = ids;
        }
        let kinds: BTreeMap<SymbolId, SymbolKind> =
            out.symbols.iter().map(|s| (s.id.clone(), s.kind)).collect();

        // References.
        for (fi, file) in files.iter().enumerate() {
            for m in &file.facts.mentions {
                let all = by_name
                    .get(&name_key(&m.name))
                    .map_or(&[][..], Vec::as_slice);
                let domain = software(file.lang);
                let candidates: Vec<(usize, SymbolId)> = all
                    .iter()
                    .filter(|(f, _)| files.get(*f).is_some_and(|o| software(o.lang) == domain))
                    .cloned()
                    .collect();
                let same_file: Vec<_> = candidates.iter().filter(|(f, _)| *f == fi).collect();
                let pool: Vec<&SymbolId> = if m.kind == ReferenceKind::Instantiation {
                    candidates
                        .iter()
                        .filter(|(_, id)| {
                            matches!(
                                kinds.get(id),
                                Some(
                                    SymbolKind::Module | SymbolKind::Entity | SymbolKind::Interface
                                )
                            )
                        })
                        .map(|(_, id)| id)
                        .collect()
                } else if same_file.is_empty() {
                    candidates.iter().map(|(_, id)| id).collect()
                } else {
                    same_file.iter().map(|(_, id)| id).collect()
                };
                let (target, confidence, detail) = match pool.as_slice() {
                    [one] => (
                        ReferenceTarget::Symbol { id: (*one).clone() },
                        Confidence::Heuristic,
                        None,
                    ),
                    [] => (
                        ReferenceTarget::Unresolved {
                            name: m.name.clone(),
                        },
                        Confidence::Unresolved,
                        Some("no declaration found".to_owned()),
                    ),
                    many => (
                        ReferenceTarget::Unresolved {
                            name: m.name.clone(),
                        },
                        Confidence::Unresolved,
                        Some(format!("ambiguous: {} declarations", many.len())),
                    ),
                };
                out.references.push(Reference {
                    kind: m.kind,
                    location: Location::new(file.path.clone(), file.lines.position(m.offset)),
                    target,
                    confidence,
                    detail,
                    provenance: prov.clone(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{CommitId, SourceFile};

    fn input(files: &[(&str, &str)]) -> FrontendInput {
        FrontendInput {
            projects: Vec::new(),
            commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            files: files
                .iter()
                .map(|(p, c)| SourceFile {
                    path: RepoPath::new(*p).unwrap(),
                    content: c.as_bytes().to_vec(),
                })
                .collect(),
        }
    }

    #[test]
    fn links_instantiations_across_files_and_languages() {
        let input = input(&[
            (
                "rtl/top.v",
                "module top(input clk);\n  wire t;\n  div u0 (.clk(clk), .t(t));\nendmodule\n",
            ),
            (
                "rtl/div.vhd",
                "entity DIV is port (clk : in bit; t : out bit); end;\n",
            ),
            ("top.sdc", "create_clock -period 10 [get_ports clk]\n"),
        ]);
        let out = LexicalFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let div = out.symbols.iter().find(|s| s.name == "DIV").unwrap();
        let inst = out
            .references
            .iter()
            .find(|r| r.kind == ReferenceKind::Instantiation)
            .unwrap();
        assert_eq!(inst.target, ReferenceTarget::Symbol { id: div.id.clone() });
        assert_eq!(inst.confidence, Confidence::Heuristic);
        // clk in top.v resolves to the port in the same file.
        let clk_in_v = out
            .references
            .iter()
            .filter(|r| r.location.path.as_str() == "rtl/top.v")
            .find(|r| matches!(&r.target, ReferenceTarget::Symbol { id } if id.as_str().contains("port:rtl/top.v")));
        assert!(clk_in_v.is_some());
        // clk in the SDC is ambiguous (two ports named clk): unresolved, kept.
        let sdc = out
            .references
            .iter()
            .find(|r| r.location.path.as_str() == "top.sdc")
            .unwrap();
        assert_eq!(sdc.confidence, Confidence::Unresolved);
        assert_eq!(sdc.detail.as_deref(), Some("ambiguous: 2 declarations"));
        assert!(
            out.references
                .iter()
                .all(|r| r.confidence <= Confidence::Heuristic)
        );
        assert!(
            out.coverage
                .entries
                .iter()
                .all(|e| matches!(e.status, CoverageStatus::Partial { .. }))
        );
    }
}

#[cfg(test)]
mod c_tests {
    use super::*;
    use lutshark_model::{CommitId, SourceFile};

    #[test]
    fn c_calls_link_to_c_definitions_only() {
        let input = FrontendInput {
            projects: Vec::new(),
            commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            files: [
                ("sw/uart.c", "int uart_init(int baud) { return baud; }\n"),
                (
                    "sw/uart.h",
                    "int uart_init(int baud);\n#define UART_BAUD 115200\n",
                ),
                (
                    "sw/main.c",
                    "#include \"uart.h\"\nint main(void) { return uart_init(UART_BAUD); }\n",
                ),
                ("rtl/top.v", "module top(input uart_init);\nendmodule\n"),
            ]
            .iter()
            .map(|(p, c)| SourceFile {
                path: RepoPath::new(*p).unwrap(),
                content: c.as_bytes().to_vec(),
            })
            .collect(),
        };
        let out = LexicalFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let def = out
            .symbols
            .iter()
            .find(|s| s.name == "uart_init" && s.language == Language::C)
            .unwrap();
        assert_eq!(def.kind, SymbolKind::Function);
        assert_eq!(def.location.path.as_str(), "sw/uart.c");
        let call = out
            .references
            .iter()
            .find(|r| {
                r.location.path.as_str() == "sw/main.c"
                    && r.location.start.line() == 2
                    && matches!(&r.target, ReferenceTarget::Symbol { id } if id == &def.id)
            })
            .expect("the call links to the C definition, not the Verilog port");
        assert_eq!(call.confidence, Confidence::Heuristic);
        let mac = out.symbols.iter().find(|s| s.name == "UART_BAUD").unwrap();
        assert_eq!(mac.kind, SymbolKind::Macro);
        assert!(out.coverage.entries.iter().any(|e| e.path.as_str() == "sw/main.c"
            && matches!(&e.status, CoverageStatus::Partial { reason } if reason.contains("without preprocessor"))));
    }
}
