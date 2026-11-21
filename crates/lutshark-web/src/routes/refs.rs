// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! References on an identifier page, readable as evidence.
//!
//! Every reference is a row: line, confidence level as a word and a
//! symbol, kind of relation, and the reason or command the frontend
//! recorded, with the frontend that produced it. The reason used to be a
//! hover tooltip on a line chip, which an evaluator cannot scan, compare
//! or print; the chips remain as a compact view (`?view=compact`).
//!
//! The four confidence levels look different from each other, and
//! `unresolved`, the level an auditor must notice, is amber rather than
//! the faintest.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use lutshark_model::{Confidence, Reference, ReferenceKind};

use crate::html::escape;

/// Rows shown per file before the rest is folded away.
const ROWS_SHOWN: usize = 20;

/// Symbol of a level, so that it reads without colour too.
fn symbol(c: Confidence) -> &'static str {
    match c {
        Confidence::Exact => "=",
        Confidence::Resolved => "\u{2713}",
        Confidence::Heuristic => "~",
        Confidence::Unresolved => "?",
    }
}

/// A level as a badge: symbol and word.
pub(super) fn level(c: Confidence) -> String {
    format!(
        "<span class=\"lvl {0}\">{1} {0}</span>",
        c.as_str(),
        symbol(c)
    )
}

/// What a level means, for the legend.
fn meaning(c: Confidence) -> &'static str {
    match c {
        Confidence::Exact => {
            "The relation is written literally at this line, for example \
             set_location_assignment \u{2026} -to clk, or a connection in a .qsys file."
        }
        Confidence::Resolved => {
            "Found by resolution the tool fully understood, for example a constraint matched \
             to a port of the top-level entity named by the QSF."
        }
        Confidence::Heuristic => {
            "Chosen by name without elaboration (the lexical index, or a unique name in the \
             repository). Plausible, but may be wrong: check it."
        }
        Confidence::Unresolved => {
            "No single target could be determined; the reason says why. Reported, never \
             hidden: decide yourself what it refers to."
        }
    }
}

/// Human name of a relation.
fn kind_label(k: ReferenceKind) -> &'static str {
    match k {
        ReferenceKind::Instantiation => "instantiation",
        ReferenceKind::Drive => "driven here",
        ReferenceKind::Read => "read here",
        ReferenceKind::PortConnection => "port connection",
        ReferenceKind::Include => "include",
        ReferenceKind::Constraint => "constraint",
        ReferenceKind::Export => "export",
        _ => "mention",
    }
}

/// The reason shown for a reference.
fn reason(r: &Reference) -> String {
    match &r.detail {
        Some(d) if !d.is_empty() => d.clone(),
        _ if r.provenance.frontend == lutshark_lexical::NAME => {
            "same name, found by the lexical index (no elaboration)".to_owned()
        }
        _ => String::new(),
    }
}

/// Counts per level, most trusted first, e.g. "2 exact · 5 resolved".
pub(super) fn totals(refs: &[Reference]) -> String {
    Confidence::ALL
        .iter()
        .rev()
        .filter_map(|c| {
            let n = refs.iter().filter(|r| r.confidence == *c).count();
            (n > 0).then(|| format!("{n} {}", level(*c)))
        })
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The legend of the four levels, folded.
pub(super) fn legend() -> String {
    let mut s = String::from(
        "<details class=\"levels\"><summary>What the confidence levels mean</summary><dl>",
    );
    for c in Confidence::ALL.iter().rev() {
        let _ = write!(s, "<dt>{}</dt><dd>{}</dd>", level(*c), escape(meaning(*c)));
    }
    s.push_str("</dl></details>");
    s
}

fn row(r: &Reference, href: &str) -> String {
    format!(
        "<tr><td class=\"ln\"><a href=\"{href}\">{line}</a></td><td>{lvl}</td>\
         <td class=\"kind\">{kind}</td><td class=\"why\">{why}<span class=\"prov\">{fe} {ver}</span></td></tr>",
        href = escape(href),
        line = r.location.start.line(),
        lvl = level(r.confidence),
        kind = kind_label(r.kind),
        why = escape(&reason(r)),
        fe = escape(&r.provenance.frontend),
        ver = escape(&r.provenance.frontend_version),
    )
}

/// The references of one file as rows, the first [`ROWS_SHOWN`] open.
pub(super) fn file_rows(refs: &[&Reference], href: &dyn Fn(u32) -> String) -> String {
    let mut sorted: Vec<&&Reference> = refs.iter().collect();
    sorted.sort_by_key(|r| (r.location.start, std::cmp::Reverse(r.confidence)));
    let table = |rows: &[&&Reference]| {
        let mut s = String::from("<table class=\"reflist\"><tbody>");
        for r in rows {
            s.push_str(&row(r, &href(r.location.start.line())));
        }
        s.push_str("</tbody></table>");
        s
    };
    if sorted.len() <= ROWS_SHOWN {
        return table(&sorted);
    }
    let (shown, rest) = sorted.split_at(ROWS_SHOWN);
    format!(
        "{}<details class=\"more\"><summary>{} more in this file</summary>{}</details>",
        table(shown),
        rest.len(),
        table(rest)
    )
}

/// The compact view of one file: one chip per line, the strongest level of
/// the line, the reasons in the tooltip.
pub(super) fn file_chips(refs: &[&Reference], href: &dyn Fn(u32) -> String) -> String {
    let mut lines: BTreeMap<u32, (bool, Confidence, Vec<String>)> = BTreeMap::new();
    for r in refs {
        let e = lines.entry(r.location.start.line()).or_insert((
            false,
            Confidence::Unresolved,
            Vec::new(),
        ));
        e.0 |= r.kind == ReferenceKind::Instantiation;
        e.1 = e.1.max(r.confidence);
        let why = reason(r);
        e.2.push(if why.is_empty() {
            format!("{}, {}", kind_label(r.kind), r.confidence)
        } else {
            format!("{}, {}: {why}", kind_label(r.kind), r.confidence)
        });
    }
    let mut s = String::from("<span class=\"lines\">");
    for (line, (inst, conf, titles)) in &lines {
        let _ = write!(
            s,
            "<a class=\"ref {}{}\" href=\"{}\" title=\"{}\">{line}</a>",
            conf.as_str(),
            if *inst { " instantiation" } else { "" },
            escape(&href(*line)),
            escape(&titles.join("; "))
        );
    }
    s.push_str("</span>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{
        CommitId, Location, Position, Provenance, ReferenceTarget, RepoPath, SymbolId,
    };

    fn r(line: u32, c: Confidence, detail: Option<&str>, fe: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Constraint,
            location: Location::new(
                RepoPath::new("a.qsf").unwrap(),
                Position::new(line, 1).unwrap(),
            ),
            target: if c == Confidence::Unresolved {
                ReferenceTarget::Unresolved { name: "led".into() }
            } else {
                ReferenceTarget::Symbol {
                    id: SymbolId::new("x").unwrap(),
                }
            },
            confidence: c,
            detail: detail.map(str::to_owned),
            provenance: Provenance {
                frontend: fe.into(),
                frontend_version: "0.1.0".into(),
                commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            },
        }
    }

    #[test]
    fn reasons_are_text_not_tooltips() {
        let refs = [
            r(
                33,
                Confidence::Unresolved,
                Some("set_location_assignment PIN_A8 -to led[0] \u{2014} 2 top-level ports match"),
                "tcl",
            ),
            r(12, Confidence::Heuristic, None, "lexical"),
        ];
        let refs: Vec<&Reference> = refs.iter().collect();
        let html = file_rows(&refs, &|l| format!("#L{l}"));
        assert!(html.contains("<td class=\"why\">set_location_assignment PIN_A8 -to led[0] \u{2014} 2 top-level ports match"));
        assert!(html.contains("same name, found by the lexical index"));
        assert!(html.contains("<span class=\"prov\">tcl 0.1.0</span>"));
        assert!(html.contains("<span class=\"lvl unresolved\">? unresolved</span>"));
        // Sorted by line.
        assert!(html.find("#L12").unwrap() < html.find("#L33").unwrap());
        assert!(!html.contains("title="));
    }

    #[test]
    fn long_files_fold_after_the_first_rows() {
        let refs: Vec<Reference> = (1..=25)
            .map(|l| r(l, Confidence::Exact, Some("x"), "tcl"))
            .collect();
        let refs: Vec<&Reference> = refs.iter().collect();
        let html = file_rows(&refs, &|l| format!("#L{l}"));
        assert!(html.contains("<summary>5 more in this file</summary>"));
    }

    #[test]
    fn totals_and_legend_name_every_level() {
        let refs = [
            r(1, Confidence::Exact, None, "qsys"),
            r(2, Confidence::Unresolved, None, "tcl"),
            r(3, Confidence::Unresolved, None, "tcl"),
        ];
        let t = totals(&refs);
        assert!(
            t.starts_with("1 <span class=\"lvl exact\">= exact</span>"),
            "{t}"
        );
        assert!(t.contains("2 <span class=\"lvl unresolved\">? unresolved</span>"));
        let l = legend();
        for c in Confidence::ALL {
            assert!(l.contains(&level(c)), "{c}");
        }
    }
}
