// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Verilog file lists of Makefiles, read without running them (ADR-0016).
//!
//! Many open-source designs keep the files of a board in a Makefile
//! (`SYN_FILES += rtl/fpga_core.v`, `VERILOG_SOURCES += ../../rtl/x.v`).
//! A Makefile is repository content, hostile like the rest, and make runs
//! shell commands, so it is never executed. Only variable assignments at
//! the top level are read:
//!
//! * `=`, `:=`, `::=`, `:::=`, `?=` and `+=`, also after `export` or
//!   `override`;
//! * references `$(NAME)` and `${NAME}` to variables assigned in the same
//!   file; anything else (`$(shell ...)`, `$(wildcard ...)`, substitution
//!   references, automatic variables, variables from the command line or
//!   from included files) is not evaluated, and words containing it are
//!   left out;
//! * assignments inside conditionals (`ifeq` ... `endif`), `define`
//!   blocks, `!=` (shell) and recipes are not read; variables assigned
//!   there count as unknown, because their value depends on how make is
//!   invoked. An append (`+=`) inside a conditional only adds words, so
//!   the words outside it stay known; the build's note says that more may
//!   be added.
//!
//! The words of the variables that name Verilog or SystemVerilog files of
//! the commit are one build. VHDL files are not taken: Makefiles give
//! their libraries only as tool options in recipes, so a VHDL build
//! without a QSF is declared in the configuration instead
//! ([`crate::declared`]).
//!
//! Paths are relative to the Makefile's directory or, for Makefiles that
//! hand their lists to a tool run one directory further down
//! (verilog-ethernet's `fpga/fpga/Makefile` names `rtl/fpga.v` of
//! `fpga/`), to its parent: whichever names more files of the commit; the
//! note of the build says which.

use std::collections::HashMap;
use std::fmt::Write as _;

use lutshark_model::{Language, Project, ProjectOrigin, ProjectSource, RepoPath, SourceFile};

use crate::resolve::{Resolver, dir_of, normalize};

/// Nesting of variable references that is expanded.
const MAX_DEPTH: usize = 16;
/// Longest expansion of one variable, in bytes.
const MAX_VALUE: usize = 1 << 20;
/// Marks a word that contains something not evaluated.
const UNKNOWN: char = '\u{0}';

/// Whether `path` names a Makefile (`Makefile`, `makefile`,
/// `GNUmakefile` or `*.mk`).
#[must_use]
pub fn is_makefile(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "Makefile" | "makefile" | "GNUmakefile")
        || std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mk"))
}

/// A build read from a Makefile, with what the auditor needs to know about
/// how it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakeBuild {
    /// The build.
    pub project: Project,
    /// How it was read: variables, base directory, words left out.
    pub note: String,
    /// Whether everything named was read: no word left out, no file
    /// missing from the commit, no append inside a conditional.
    pub complete: bool,
}

/// Coverage reason of a Makefile whose file lists were read without gaps,
/// followed by `: ` and the note. Reading Makefiles this way is by design.
pub const REASON_READ: &str =
    "build file: its Verilog file lists were read as text, never run (ADR-0016)";

/// Coverage reason of a Makefile with gaps, followed by `: ` and the note.
pub const REASON_GAPS: &str = "Makefile read for its file lists only, never run (ADR-0016)";

impl MakeBuild {
    /// The coverage reason of the Makefile.
    #[must_use]
    pub fn reason(&self) -> String {
        let head = if self.complete {
            REASON_READ
        } else {
            REASON_GAPS
        };
        format!("{head}: {}", self.note)
    }
}

#[derive(Debug, Clone)]
struct Var {
    value: String,
    recursive: bool,
    /// Assigned where its value depends on the invocation.
    unknown: bool,
    /// Appended to inside a conditional: more words may follow.
    partial: bool,
}

#[derive(Default)]
struct Vars {
    map: HashMap<String, Var>,
    order: Vec<String>,
}

impl Vars {
    fn set(&mut self, name: &str, var: Var) {
        if !self.map.contains_key(name) {
            self.order.push(name.to_owned());
        }
        self.map.insert(name.to_owned(), var);
    }

    fn taint(&mut self, name: &str) {
        let var = Var {
            value: String::new(),
            recursive: false,
            unknown: true,
            partial: false,
        };
        self.set(name, var);
    }

    /// Expands references in `text`; what cannot be evaluated becomes
    /// [`UNKNOWN`].
    fn expand(&self, text: &str, depth: usize) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(i) = rest.find('$') {
            out.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            let Some(c) = after.chars().next() else {
                rest = after;
                break;
            };
            if c == '$' {
                out.push('$');
                rest = &after[1..];
                continue;
            }
            let close = match c {
                '(' => ')',
                '{' => '}',
                _ => {
                    // `$@`, `$<`, `$X`: automatic or one-letter variables.
                    out.push(UNKNOWN);
                    rest = &after[c.len_utf8()..];
                    continue;
                }
            };
            let Some(end) = matching(after, c, close) else {
                out.push(UNKNOWN);
                rest = "";
                break;
            };
            let inner = &after[1..end];
            out.push_str(&self.reference(inner, depth));
            rest = &after[end + 1..];
            if out.len() > MAX_VALUE {
                out.truncate(MAX_VALUE);
                out.push(UNKNOWN);
                return out;
            }
        }
        out.push_str(rest);
        out
    }

    fn reference(&self, name: &str, depth: usize) -> String {
        let plain = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        match self.map.get(name) {
            Some(v) if plain && !v.unknown && depth < MAX_DEPTH => {
                if v.recursive {
                    self.expand(&v.value, depth + 1)
                } else {
                    v.value.clone()
                }
            }
            _ => UNKNOWN.to_string(),
        }
    }
}

/// Position of the `close` matching the `open` at the start of `s`.
fn matching(s: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Logical lines: continuations joined, comments removed, recipe lines
/// (starting with a tab) dropped.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<(String, bool)> = None;
    for raw in text.lines() {
        let (mut line, recipe) = match current.take() {
            Some((acc, recipe)) => (format!("{acc} {}", raw.trim_start()), recipe),
            None => (raw.to_owned(), raw.starts_with('\t')),
        };
        if line.ends_with('\\') {
            line.pop();
            current = Some((line, recipe));
            continue;
        }
        if recipe {
            continue;
        }
        if let Some(i) = comment_start(&line) {
            line.truncate(i);
        }
        out.push(line);
    }
    if let Some((line, false)) = current {
        out.push(line);
    }
    out
}

fn comment_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    (0..bytes.len()).find(|&i| bytes[i] == b'#' && (i == 0 || bytes[i - 1] != b'\\'))
}

/// Name, operator and value of an assignment line.
fn assignment(line: &str) -> Option<(&str, &str, &str)> {
    let line = line.trim_start();
    let line = ["export ", "override "]
        .iter()
        .fold(line, |l, p| l.strip_prefix(p).map_or(l, str::trim_start));
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    if name.is_empty() {
        return None;
    }
    let rest = rest.trim_start();
    for op in [":::=", "::=", ":=", "+=", "?=", "!=", "="] {
        if let Some(value) = rest.strip_prefix(op) {
            return Some((name, op, value.trim()));
        }
    }
    None
}

impl Var {
    fn known(value: String, recursive: bool) -> Self {
        Self {
            value,
            recursive,
            unknown: false,
            partial: false,
        }
    }
}

/// Applies one top-level assignment; `depth` is the conditional nesting.
fn assign(vars: &mut Vars, name: &str, op: &str, value: &str, depth: usize) {
    if depth > 0 && op == "+=" {
        // Only adds words: those outside the conditional stay known.
        match vars.map.get_mut(name) {
            Some(v) => v.partial = true,
            None => vars.taint(name),
        }
        return;
    }
    if depth > 0 || op == "!=" {
        vars.taint(name);
        return;
    }
    let old = vars.map.get(name).cloned();
    let var = match (op, old) {
        ("=", _) | ("?=" | "+=", None) => Var::known(value.to_owned(), true),
        ("?=", Some(_)) => return,
        ("+=", Some(v)) if v.unknown => v,
        ("+=", Some(v)) if v.recursive => Var {
            value: format!("{} {value}", v.value),
            ..v
        },
        ("+=", Some(v)) => Var {
            value: format!("{} {}", v.value, vars.expand(value, 0)),
            ..v
        },
        _ => Var::known(vars.expand(value, 0), false),
    };
    vars.set(name, var);
}

fn read(text: &str) -> Vars {
    let mut vars = Vars::default();
    let mut depth = 0usize;
    let mut in_define: Option<String> = None;
    for line in logical_lines(text) {
        let t = line.trim();
        let word = t.split_whitespace().next().unwrap_or("");
        if let Some(name) = &in_define {
            if word == "endef" {
                let name = name.clone();
                vars.taint(&name);
                in_define = None;
            }
            continue;
        }
        match word {
            "ifeq" | "ifneq" | "ifdef" | "ifndef" => depth += 1,
            "endif" => depth = depth.saturating_sub(1),
            "else" => {}
            "define" => {
                in_define = Some(t.split_whitespace().nth(1).unwrap_or("").to_owned());
            }
            _ => {
                if let Some((name, op, value)) = assignment(t) {
                    assign(&mut vars, name, op, value, depth);
                }
            }
        }
    }
    vars
}

/// Whether `word` names a Verilog or SystemVerilog file, by its file
/// name (the word itself may start with `../`).
fn is_verilog(word: &str) -> bool {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    RepoPath::new(name).is_ok_and(|p| {
        matches!(
            Language::from_path(&p),
            Some(Language::Verilog | Language::SystemVerilog)
        )
    })
}

/// What the variables of a Makefile name.
struct Words<'a> {
    /// Variable and Verilog file name, in order.
    files: Vec<(String, String)>,
    /// Words not evaluated.
    left_out: usize,
    /// Variables with Verilog files that are appended to in conditionals.
    partial: Vec<&'a str>,
}

fn words(vars: &Vars) -> Words<'_> {
    let mut words: Vec<(String, String)> = Vec::new();
    let mut left_out = 0usize;
    let mut partial: Vec<&str> = Vec::new();
    for name in &vars.order {
        let Some(v) = vars.map.get(name).filter(|v| !v.unknown) else {
            continue;
        };
        let value = if v.recursive {
            vars.expand(&v.value, 0)
        } else {
            v.value.clone()
        };
        let before = words.len();
        for w in value.split_whitespace() {
            if w.contains(UNKNOWN) {
                left_out += 1;
            } else if is_verilog(w) {
                words.push((name.clone(), w.to_owned()));
            }
        }
        if v.partial && words.len() > before {
            partial.push(name);
        }
    }
    Words {
        files: words,
        left_out,
        partial,
    }
}

/// The build of one Makefile, if its variables name Verilog files of the
/// commit.
fn build(file: &SourceFile, resolver: &Resolver) -> Option<MakeBuild> {
    let vars = read(&String::from_utf8_lossy(&file.content));
    let w = words(&vars);
    let words = &w.files;
    if words.is_empty() {
        return None;
    }
    let own = dir_of(file.path.as_str());
    let parent = dir_of(own);
    let found = |base: &str| -> Vec<(String, String)> {
        words
            .iter()
            .filter_map(|(n, w)| Some((n.clone(), resolver.lookup(&normalize(base, w)?)?)))
            .collect()
    };
    let (base, hits) = {
        let a = found(own);
        let b = if own.is_empty() {
            Vec::new()
        } else {
            found(parent)
        };
        if b.len() > a.len() {
            (parent, b)
        } else {
            (own, a)
        }
    };
    let mut sources: Vec<ProjectSource> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for (n, p) in &hits {
        let Ok(path) = RepoPath::new(p.clone()) else {
            continue;
        };
        if !sources.iter().any(|s| s.path == path) {
            sources.push(ProjectSource {
                path,
                library: None,
            });
        }
        if !names.contains(&n.as_str()) {
            names.push(n);
        }
    }
    if sources.is_empty() {
        return None;
    }
    let missing = words.len() - hits.len();
    let complete = missing == 0 && w.left_out == 0 && w.partial.is_empty();
    let note = note(sources.len(), &names, base, missing, &w);
    Some(MakeBuild {
        complete,
        project: Project {
            origin: ProjectOrigin::Makefile {
                file: file.path.clone(),
            },
            top: None,
            sources,
            include_dirs: Vec::new(),
            defines: Vec::new(),
        },
        note,
    })
}

/// How a Makefile was read, for the coverage report.
fn note(sources: usize, names: &[&str], base: &str, missing: usize, w: &Words<'_>) -> String {
    let (left_out, partial) = (w.left_out, &w.partial);
    let mut note = format!(
        "{sources} Verilog file{} from {} (paths relative to {})",
        if sources == 1 { "" } else { "s" },
        names.join(", "),
        if base.is_empty() {
            "the repository root"
        } else {
            base
        }
    );
    if missing > 0 {
        let _ = write!(note, "; {missing} named but not in the commit");
    }
    if left_out > 0 {
        let _ = write!(
            note,
            "; {left_out} word{} with make functions or unknown variables not evaluated",
            if left_out == 1 { "" } else { "s" }
        );
    }
    if !partial.is_empty() {
        let _ = write!(
            note,
            "; words appended to {} inside conditionals not read",
            partial.join(", ")
        );
    }
    note
}

/// The builds of the Makefiles among `files` (other files are ignored).
#[must_use]
pub fn builds(files: &[SourceFile], resolver: &Resolver) -> Vec<MakeBuild> {
    files
        .iter()
        .filter(|f| is_makefile(f.path.as_str()))
        .filter_map(|f| build(f, resolver))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile {
            path: RepoPath::new(path).unwrap(),
            content: text.as_bytes().to_vec(),
        }
    }

    fn values(text: &str, name: &str) -> String {
        let v = read(text);
        let var = v.map.get(name).unwrap();
        if var.unknown {
            return "?".to_owned();
        }
        let s = if var.recursive {
            v.expand(&var.value, 0)
        } else {
            var.value.clone()
        };
        s.replace(UNKNOWN, "?")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn assignments_expand_like_make() {
        let mk = "DUT = fpga_core\nA = rtl/$(DUT).v\nA += ${B}\nB := lib/x.v\n\
                  C ?= c.v\nC ?= d.v\nexport D := $(shell ls) d.v\n";
        assert_eq!(values(mk, "A"), "rtl/fpga_core.v lib/x.v");
        assert_eq!(values(mk, "C"), "c.v");
        assert_eq!(values(mk, "D"), "? d.v");
    }

    #[test]
    fn conditionals_recipes_and_defines_are_not_read() {
        let mk = "E = e.v\nifdef X\nE += x.v\nendif\nifeq ($(BOARD),x)\nA = a.v\nelse\nA = b.v\nendif\n\
                  all:\n\tB = c.v\ndefine C\nc.v\nendef\nD = $(A) d.v \\\n  e.v # comment\n";
        assert_eq!(values(mk, "A"), "?");
        assert_eq!(values(mk, "E"), "e.v");
        assert!(read(mk).map["E"].partial);
        assert!(!read(mk).map.contains_key("B"));
        assert_eq!(values(mk, "C"), "?");
        assert_eq!(values(mk, "D"), "? d.v e.v");
    }

    #[test]
    fn a_board_makefile_becomes_a_build_relative_to_its_parent() {
        let tb = file(
            "example/b/fpga/tb/core/Makefile",
            "DUT = fpga\nVERILOG_SOURCES += ../../rtl/$(DUT).v\n\
             ifeq ($(SIM), icarus)\n\tifeq ($(WAVES), 1)\n\t\tVERILOG_SOURCES += dump.v\n\tendif\nendif\n",
        );
        let mk = file(
            "example/b/fpga/fpga/Makefile",
            "FPGA_TOP = fpga\nSYN_FILES = rtl/fpga.v\nSYN_FILES += lib/eth/rtl/mac.v\n\
             SYN_FILES += rtl/gone.v\nSYN_FILES += cores/phy.qip\n\
             VHDL = rtl/x.vhd\nX = $(patsubst %,../%,$(SYN_FILES))\n",
        );
        let r = Resolver::new(
            [
                "example/b/fpga/rtl/fpga.v",
                "rtl/mac.v",
                "example/b/fpga/rtl/x.vhd",
            ],
            [("example/b/fpga/lib/eth", "../../../../")],
        );
        let b = builds(&[mk, tb], &r);
        assert_eq!(b.len(), 2);
        assert_eq!(
            b[1].project.sources[0].path.as_str(),
            "example/b/fpga/rtl/fpga.v"
        );
        let paths: Vec<&str> = b[0]
            .project
            .sources
            .iter()
            .map(|s| s.path.as_str())
            .collect();
        assert_eq!(paths, ["example/b/fpga/rtl/fpga.v", "rtl/mac.v"]);
        assert!(
            b[0].note.contains("relative to example/b/fpga"),
            "{}",
            b[0].note
        );
        assert!(
            b[0].note.contains("1 named but not in the commit"),
            "{}",
            b[0].note
        );
        assert!(b[0].note.contains("1 word"), "{}", b[0].note);
        assert!(!b[0].complete && b[0].reason().starts_with(REASON_GAPS));
        assert!(b[1].complete && b[1].reason().starts_with(REASON_READ));
    }

    #[test]
    fn makefiles_without_verilog_files_are_no_build() {
        let mk = file("osflow/filesets.mk", "ICE40_SRC := devices/ice40/c.vhd\n");
        let r = Resolver::new(["osflow/devices/ice40/c.vhd"], []);
        assert_eq!(builds(&[mk], &r), Vec::new());
        assert!(is_makefile("a/GNUmakefile") && is_makefile("x.mk") && !is_makefile("mk.v"));
    }
}
