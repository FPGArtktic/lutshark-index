// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Constraint changes: the commands a Quartus Tcl file (SDC, QSF, QIP,
//! `_hw.tcl`) issues in the sandbox, compared between two versions.
//!
//! A text diff of a constraint file shows edited lines, not edited
//! constraints: a changed `set clk_period` changes every clock that uses
//! it, and one `foreach` line stands for many calls. Here both versions
//! are evaluated with the same sandbox as the *Evaluated* view and the
//! expanded commands are compared as a multiset: order and line numbers
//! are ignored, and a command issued twice in one version and once in the
//! other counts once. If either version was only partially evaluated
//! (unknown commands, Tcl errors, a stopped sandbox), the result says so:
//! constraints those calls would have set cannot be compared.

use std::collections::HashMap;
use std::fmt::Write as _;

use lutshark_model::{Language, RepoPath};
use lutshark_tcl::SubstituteCommand;

use super::browse::{code_lines, ident_url, path_url};
use crate::html::escape;

/// Rows shown per side before the rest is only counted.
const MAX_ROWS: usize = 500;

/// One command as Quartus would see it, and the line that issued it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Command {
    text: String,
    line: u32,
}

/// The commands one version of a file issues.
#[derive(Debug, Default)]
pub(super) struct Side {
    commands: Vec<Command>,
    /// Calls not executed plus Tcl errors.
    problems: usize,
    /// Why the sandbox stopped, if it did.
    stopped: Option<String>,
}

impl Side {
    /// Evaluates `text` in the sandbox; an absent file issues nothing.
    pub(super) fn evaluate(path: &RepoPath, lang: Language, text: Option<&str>) -> Self {
        let Some(text) = text else {
            return Self::default();
        };
        match lutshark_tcl::evaluate_file(path, lang, text) {
            Ok(eval) => Self {
                commands: eval
                    .records
                    .iter()
                    .filter(|r| {
                        !SubstituteCommand::find(&r.command).is_some_and(|c| c.returns_collection)
                    })
                    .map(|r| Command {
                        text: lutshark_tcl::render(r),
                        line: r.location.start.line(),
                    })
                    .collect(),
                problems: eval.unknown_commands.len() + eval.errors.len(),
                stopped: None,
            },
            Err(e) => Self {
                stopped: Some(e.to_string()),
                ..Self::default()
            },
        }
    }

    fn complete(&self) -> bool {
        self.problems == 0 && self.stopped.is_none()
    }

    /// Why this version could not be compared completely, if it could not.
    fn gap(&self, which: &str) -> Option<String> {
        if let Some(why) = &self.stopped {
            return Some(format!("the sandbox stopped on the {which}: {why}"));
        }
        (self.problems > 0).then(|| {
            format!(
                "the {which} has {} call{} not executed or failed",
                self.problems,
                if self.problems == 1 { "" } else { "s" }
            )
        })
    }
}

/// Commands only in the base version and only in the compared one.
#[derive(Debug, Default)]
pub(super) struct Changes {
    removed: Vec<Command>,
    added: Vec<Command>,
    /// Both versions were evaluated without problems.
    complete: bool,
}

impl Changes {
    /// Numbers of added and removed commands.
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.added.len(), self.removed.len())
    }

    /// Both versions were evaluated without problems.
    pub(super) fn complete(&self) -> bool {
        self.complete
    }
}

/// Compares the commands of two versions.
pub(super) fn compare(old: &Side, new: &Side) -> Changes {
    Changes {
        removed: only_in(&old.commands, &new.commands),
        added: only_in(&new.commands, &old.commands),
        complete: old.complete() && new.complete(),
    }
}

/// The commands of `a` without one match in `b` each, in the order of `a`.
fn only_in(a: &[Command], b: &[Command]) -> Vec<Command> {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for c in b {
        *left.entry(c.text.as_str()).or_default() += 1;
    }
    a.iter()
        .filter(|c| match left.get_mut(c.text.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect()
}

/// Where the two versions live, for links.
pub(super) struct Versions<'a> {
    pub(super) project: &'a str,
    pub(super) from: &'a str,
    pub(super) to: &'a str,
    pub(super) path: &'a str,
}

/// The *Constraint changes* section of a file diff.
pub(super) fn section(v: &Versions<'_>, lang: Language, old: &Side, new: &Side) -> String {
    let ch = compare(old, new);
    let (add, del) = ch.counts();
    let mut s = format!(
        "<h2 class=\"section\">Constraint changes <span class=\"plus\">+{add}</span> \
         <span class=\"minus\">&minus;{del}</span></h2>\
         <p class=\"muted\">Commands as Quartus would see them after evaluation in the Tcl sandbox \
         (variables, loops and procs expanded), compared regardless of order and line. Edits that \
         leave a command the same are not listed.</p>"
    );
    let gaps: Vec<String> = [old.gap("base version"), new.gap("compared version")]
        .into_iter()
        .flatten()
        .collect();
    if !gaps.is_empty() {
        let _ = write!(
            s,
            "<div class=\"alert note\" role=\"note\"><b>Incomplete comparison.</b> {}. Constraints \
             those calls would have set are not compared; see the Evaluated view of each version.</div>",
            escape(&gaps.join("; "))
        );
    }
    if add + del == 0 {
        let _ = write!(
            s,
            "<p>{}</p>",
            if ch.complete {
                "No command changed: these edits do not change what Quartus is told."
            } else {
                "No difference among the commands that were evaluated."
            }
        );
        return s;
    }
    s.push_str(
        "<div class=\"card code diff unified cdiff\"><table>\
         <colgroup><col class=\"lncol\"><col></colgroup><tbody>",
    );
    rows(&mut s, v, v.from, lang, &ch.removed, "del");
    rows(&mut s, v, v.to, lang, &ch.added, "ins");
    s.push_str("</tbody></table></div>");
    s
}

fn rows(
    s: &mut String,
    v: &Versions<'_>,
    version: &str,
    lang: Language,
    cmds: &[Command],
    class: &str,
) {
    let file = path_url(v.project, version, v.path);
    let link = |name: &str| ident_url(v.project, version, name);
    for c in cmds.iter().take(MAX_ROWS) {
        let _ = write!(
            s,
            "<tr><td class=\"ln\"><a href=\"{}#L{line}\" title=\"Line {line} in {}\">{line}</a></td>\
             <td class=\"src {class}\"><code>{}</code></td></tr>",
            escape(&file),
            escape(version),
            code_lines(Some(lang), &c.text, &link).concat(),
            line = c.line,
        );
    }
    if cmds.len() > MAX_ROWS {
        let _ = write!(
            s,
            "<tr class=\"gap\"><td colspan=\"2\">&#8943; {} more not shown</td></tr>",
            cmds.len() - MAX_ROWS
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(text: &str) -> Side {
        Side::evaluate(&RepoPath::new("t.sdc").unwrap(), Language::Sdc, Some(text))
    }

    const V: Versions<'static> = Versions {
        project: "p",
        from: "v1",
        to: "v2",
        path: "t.sdc",
    };

    #[test]
    fn a_variable_change_shows_as_a_changed_constraint() {
        let old = side("set p 10\ncreate_clock -name c -period $p [get_ports clk]\n");
        let new = side("set p 8\ncreate_clock -name c -period $p [get_ports clk]\n");
        let ch = compare(&old, &new);
        assert_eq!(ch.counts(), (1, 1));
        assert!(ch.complete());
        assert!(ch.removed[0].text.contains("-period 10"));
        assert!(ch.added[0].text.contains("-period 8"));
        assert_eq!(ch.added[0].line, 2);
    }

    #[test]
    fn order_and_lines_are_ignored_but_duplicates_count() {
        let old = side("set_false_path -from [get_ports a]\nset_false_path -from [get_ports b]\n");
        let new = side(
            "\nset_false_path -from [get_ports b]\nset_false_path -from [get_ports a]\n\
             set_false_path -from [get_ports a]\n",
        );
        assert_eq!(compare(&old, &new).counts(), (1, 0));
        assert_eq!(compare(&old, &old).counts(), (0, 0));
    }

    #[test]
    fn loops_are_expanded_and_an_absent_file_issues_nothing() {
        let new = side("foreach i {0 1} { set_false_path -to [get_ports led$i] }\n");
        let ch = compare(&Side::default(), &new);
        assert_eq!(ch.counts(), (2, 0));
        let html = section(&V, Language::Sdc, &Side::default(), &new);
        assert!(html.contains("+2"), "{html}");
        assert!(html.contains("led1"), "{html}");
        assert!(html.contains("/p/p/v2/source/t.sdc#L1"), "{html}");
    }

    #[test]
    fn partial_evaluation_is_reported() {
        let old = side("create_clock -name c -period 10 [get_ports clk]\n");
        let new = side("create_clock -name c -period 10 [get_ports clk]\nmystery_cmd x\n");
        let html = section(&V, Language::Sdc, &old, &new);
        assert!(html.contains("Incomplete comparison"), "{html}");
        assert!(html.contains("compared version has 1 call"), "{html}");
        assert!(
            html.contains("No difference among the commands that were evaluated"),
            "{html}"
        );
        let same = section(&V, Language::Sdc, &old, &old);
        assert!(
            same.contains("do not change what Quartus is told"),
            "{same}"
        );
    }
}
