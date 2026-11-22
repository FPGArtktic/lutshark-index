// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The coverage page as an evaluator needs it: where the index is really
//! incomplete, first.
//!
//! The model has four statuses; the page shows five groups. "Partial" is
//! split by its reason: the lexical index reports every HDL, C/C++ and
//! generic Tcl file as partial *by design* (its reasons are the constants
//! of `lutshark-lexical`, matched exactly, not guessed from the wording),
//! while any other partial file contained something that was not
//! understood, such as SDC commands the sandbox did not execute. Mixing
//! both under one badge hid the real gaps among a hundred expected rows.
//! Makefiles whose file lists were read without gaps are *build files*,
//! also by design (ADR-0016).
//!
//! The JSON API keeps the four statuses of the model.

use std::fmt::Write as _;

use lutshark_model::{CommitId, CoverageReport, CoverageStatus};

use super::browse::{path_url, version_url};
use super::url_encode;
use crate::html::escape;

/// What a file's status means for an evaluator, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Group {
    Failed,
    Incomplete,
    Skipped,
    Lexical,
    Build,
    Indexed,
}

impl Group {
    /// All groups, most urgent first.
    pub(super) const ALL: [Self; 6] = [
        Self::Failed,
        Self::Incomplete,
        Self::Skipped,
        Self::Lexical,
        Self::Build,
        Self::Indexed,
    ];

    /// Key in URLs and CSS classes.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Incomplete => "incomplete",
            Self::Skipped => "skipped",
            Self::Lexical => "lexical",
            Self::Build => "build",
            Self::Indexed => "indexed",
        }
    }

    /// Label on tiles and badges.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Lexical => "lexical only",
            Self::Build => "build files",
            other => other.key(),
        }
    }

    /// One line under the count.
    fn hint(self) -> &'static str {
        match self {
            Self::Failed => "indexing failed",
            Self::Incomplete => "parts not understood: read the reason",
            Self::Skipped => "not indexed",
            Self::Lexical => "by design: links are heuristic",
            Self::Build => "Makefiles read for their file lists",
            Self::Indexed => "fully indexed",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.key() == key)
    }

    /// The group of a status.
    pub(super) fn of(status: &CoverageStatus) -> Self {
        match status {
            CoverageStatus::Indexed => Self::Indexed,
            CoverageStatus::Failed { .. } => Self::Failed,
            CoverageStatus::Skipped { .. } => Self::Skipped,
            CoverageStatus::Partial { reason } if lutshark_lexical::is_by_design(reason) => {
                Self::Lexical
            }
            CoverageStatus::Partial { reason }
                if reason.starts_with(lutshark_build::REASON_READ) =>
            {
                Self::Build
            }
            CoverageStatus::Partial { .. } => Self::Incomplete,
        }
    }
}

/// Number of files per group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts([usize; 6]);

impl Counts {
    pub(super) fn of(report: &CoverageReport) -> Self {
        let mut c = Self::default();
        for e in &report.entries {
            c.0[Group::of(&e.status) as usize] += 1;
        }
        c
    }

    pub(super) fn get(self, g: Group) -> usize {
        self.0[g as usize]
    }

    pub(super) fn add(&mut self, other: Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a += b;
        }
    }
}

/// The short text shown instead of a by-design reason; the full text is
/// in the legend above the table.
fn lexical_label(reason: &str) -> &'static str {
    if reason == lutshark_lexical::REASON_TCL {
        "lexical only: Tcl script that Quartus does not read as constraints, not evaluated"
    } else if reason == lutshark_lexical::REASON_C {
        "lexical only: C/C++"
    } else {
        "lexical only: HDL"
    }
}

/// The count tiles; each links to its group.
pub(super) fn tiles(
    counts: Counts,
    href: &dyn Fn(Option<Group>) -> String,
    on: Option<Group>,
) -> String {
    let mut s = String::from("<div class=\"stats\">");
    for g in Group::ALL {
        let _ = write!(
            s,
            "<a class=\"card stat {key}{cur}\" href=\"{href}\"><b>{n}</b><span>{label}</span>\
             <small>{hint}</small></a>",
            key = g.key(),
            cur = if on == Some(g) { " on" } else { "" },
            href = escape(&href(Some(g))),
            n = counts.get(g),
            label = g.label(),
            hint = g.hint(),
        );
    }
    s.push_str("</div>");
    s
}

/// The coverage of one commit: tiles, the legend for lexical-only files,
/// and every file, most urgent first, or only the files of `show`.
pub(super) fn project_html(
    project: Option<&str>,
    commit: &CommitId,
    report: &CoverageReport,
    show: Option<&str>,
) -> String {
    let show = show.and_then(Group::parse);
    let counts = Counts::of(report);
    let base = |g: Option<Group>| {
        let mut q = String::from("/coverage?");
        if let Some(p) = project {
            let _ = write!(q, "project={}&", url_encode(p));
        }
        let _ = write!(q, "commit={}", commit.as_str());
        if let Some(g) = g {
            let _ = write!(q, "&show={}", g.key());
        }
        q
    };
    let mut body = format!(
        "<p class=\"subtitle\">{}Commit <code>{}</code>: what happened to every file of a type \
         lutshark-index reads (HDL, C/C++, Quartus Tcl files, Platform Designer files, \
         Makefiles); other files, such as READMEs or shell scripts, are not indexed and not \
         listed</p>",
        project.map_or_else(String::new, |p| format!(
            "<a href=\"{}\">{}</a> \u{b7} ",
            escape(&version_url(p, commit.as_str())),
            escape(p)
        )),
        escape(commit.as_str()),
    );
    body.push_str(&tiles(counts, &base, show));
    if counts.get(Group::Lexical) > 0 {
        body.push_str(
            "<p class=\"legend\"><span class=\"badge lexical\">lexical only</span> HDL, C/C++ and \
             generic Tcl files are covered by the lexical index: declarations are found by pattern \
             and references by name, so every link from them is <i>heuristic</i> (ADR-0005). \
             This is how the index works today, not a problem of the file; the files are listed \
             so that nothing is hidden. Quartus constraint and component files (SDC, QSF, QIP, \
             <code>_hw.tcl</code>) are evaluated in the Tcl sandbox instead, and their gaps are \
             shown as <span class=\"badge incomplete\">incomplete</span>.</p>",
        );
    }
    if counts.get(Group::Build) > 0 {
        body.push_str(
            "<p class=\"legend\"><span class=\"badge build\">build files</span> Makefiles whose \
             Verilog file lists were read as text, never run; each list is compiled as one build \
             (ADR-0016). A Makefile with words that were not evaluated or files missing from the \
             commit is shown as <span class=\"badge incomplete\">incomplete</span>.</p>",
        );
    }
    let mut entries: Vec<_> = report
        .entries
        .iter()
        .map(|e| (Group::of(&e.status), e))
        .filter(|(g, _)| show.is_none_or(|s| s == *g))
        .collect();
    entries.sort_by(|a, b| (a.0, &a.1.path).cmp(&(b.0, &b.1.path)));
    let _ = write!(
        body,
        "<p class=\"filters\">{} <a href=\"{}\"{}>all files</a></p>\
         <div class=\"card\"><table class=\"grid\"><thead><tr><th>File</th><th>Language</th>\
         <th>Status</th><th>Reason</th></tr></thead><tbody>",
        show.map_or_else(
            || "Most urgent first.".to_owned(),
            |g| format!("Only <b>{}</b> files.", g.label())
        ),
        escape(&base(None)),
        if show.is_none() { " class=\"on\"" } else { "" },
    );
    for (g, e) in &entries {
        let file = match project {
            Some(p) => format!(
                "<a href=\"{}\"><code>{}</code></a>",
                escape(&path_url(p, commit.as_str(), e.path.as_str())),
                escape(e.path.as_str())
            ),
            None => format!("<code>{}</code>", escape(e.path.as_str())),
        };
        let reason = e.status.reason().unwrap_or("");
        let reason = if *g == Group::Lexical {
            format!("<span class=\"muted\">{}</span>", lexical_label(reason))
        } else {
            escape(reason)
        };
        let _ = write!(
            body,
            "<tr><td>{file}</td><td>{}</td><td><span class=\"badge {}\">{}</span></td><td>{reason}</td></tr>",
            escape(&e.language.map(|l| super::enum_name(&l)).unwrap_or_default()),
            g.key(),
            g.label(),
        );
    }
    if entries.is_empty() {
        body.push_str("<tr><td colspan=\"4\" class=\"muted\">No file in this group.</td></tr>");
    }
    body.push_str("</tbody></table></div>");
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{Language, RepoPath};

    fn report() -> CoverageReport {
        let mut r = CoverageReport::new();
        let mut add = |p: &str, l: Language, s: CoverageStatus| {
            r.record(RepoPath::new(p).unwrap(), Some(l), s);
        };
        add(
            "a/top.v",
            Language::Verilog,
            CoverageStatus::Partial {
                reason: lutshark_lexical::REASON_HDL.into(),
            },
        );
        add(
            "b/build.tcl",
            Language::Tcl,
            CoverageStatus::Partial {
                reason: lutshark_lexical::REASON_TCL.into(),
            },
        );
        add(
            "c/top.sdc",
            Language::Sdc,
            CoverageStatus::Partial {
                reason: "80 call(s) of unknown command(s) not executed: query_collection".into(),
            },
        );
        add("d/sys.qsys", Language::Qsys, CoverageStatus::Indexed);
        add(
            "e/broken.qsys",
            Language::Qsys,
            CoverageStatus::Failed {
                reason: "malformed XML at line 3".into(),
            },
        );
        r.record(
            RepoPath::new("f/Makefile").unwrap(),
            None,
            CoverageStatus::Partial {
                reason: format!(
                    "{}: 3 Verilog files from SYN_FILES",
                    lutshark_build::REASON_READ
                ),
            },
        );
        r
    }

    #[test]
    fn partial_is_split_by_design_and_real_gaps() {
        let c = Counts::of(&report());
        let got: Vec<usize> = Group::ALL.iter().map(|g| c.get(*g)).collect();
        assert_eq!(got, [1, 1, 0, 2, 1, 1]);
    }

    #[test]
    fn real_gaps_come_first_and_lexical_rows_are_short() {
        let commit = CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap();
        let html = project_html(Some("p"), &commit, &report(), None);
        let failed = html.find("e/broken.qsys").unwrap();
        let incomplete = html.find("c/top.sdc").unwrap();
        let lexical = html.find("a/top.v").unwrap();
        let indexed = html.find("d/sys.qsys").unwrap();
        assert!(failed < incomplete && incomplete < lexical && lexical < indexed);
        assert!(html.contains("<span class=\"badge incomplete\">incomplete</span>"));
        assert!(html.contains("80 call(s) of unknown command(s) not executed"));
        // The boilerplate is in the legend once, not in every row.
        assert!(!html.contains(lutshark_lexical::REASON_HDL));
        assert!(html.contains("lexical only: HDL"));
        assert!(
            html.contains(
                "href=\"/p/p/0123456789abcdef0123456789abcdef01234567/source/c/top.sdc\""
            )
        );
    }

    #[test]
    fn a_group_can_be_shown_alone() {
        let commit = CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap();
        let html = project_html(Some("p"), &commit, &report(), Some("incomplete"));
        assert!(html.contains("c/top.sdc") && !html.contains("a/top.v"));
        assert!(html.contains("class=\"card stat incomplete on\""));
        assert!(html.contains("Only <b>incomplete</b> files."));
    }
}
