// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The *Evaluated* view of a Quartus Tcl file: under every source line
//! that did something in the sandbox, the commands as Quartus would see
//! them, unknown commands (not executed) and Tcl errors.
//!
//! On real constraint files a few unknown commands inside loops produced
//! dozens of identical "not executed" rows, the one Tcl error got lost
//! among them, and the summary still said "evaluated exactly as
//! written". Now the summary says *partially evaluated* when anything was
//! not executed or failed, names each unknown command with its count and
//! first line, links the first error, and offers a filter to the lines
//! with problems; identical rows on one line are counted, not repeated.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use lutshark_model::{Language, RepoPath};

use super::browse::{code_lines, ident_url, path_url};
use super::empty_state;
use crate::html::{escape, icon};

/// Kind of row under a source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Command,
    Query,
    Unknown,
    Error,
}

impl Row {
    fn class(self) -> &'static str {
        match self {
            Self::Command => "cmd",
            Self::Query => "query",
            Self::Unknown => "unknown",
            Self::Error => "error",
        }
    }

    fn problem(self) -> bool {
        matches!(self, Self::Unknown | Self::Error)
    }
}

/// The summary above the lines.
fn summary(
    commands: usize,
    unknown: &BTreeMap<&str, (usize, u32)>,
    errors: &[(String, u32)],
    file: &str,
    problems_only: bool,
) -> String {
    let calls: usize = unknown.values().map(|(n, _)| n).sum();
    let mut s = format!(
        "<p class=\"subtitle\">{commands} command{} recorded &middot; {calls} call{} not executed &middot; \
         {} Tcl error{}</p>",
        if commands == 1 { "" } else { "s" },
        if calls == 1 { "" } else { "s" },
        errors.len(),
        if errors.len() == 1 { "" } else { "s" },
    );
    if calls == 0 && errors.is_empty() {
        s.push_str(
            "<p class=\"muted\">Evaluated in the sandbox exactly as written, with variables, loops \
             and procs expanded.</p>",
        );
        return s;
    }
    let mut parts = Vec::new();
    if calls > 0 {
        let list: Vec<String> = unknown
            .iter()
            .map(|(name, (n, line))| {
                format!(
                    "<code>{}</code> \u{d7}{n} (first at <a href=\"#L{line}\">line {line}</a>)",
                    escape(name)
                )
            })
            .collect();
        parts.push(format!(
            "{calls} call{} of commands the sandbox does not know {} not executed: {}",
            if calls == 1 { "" } else { "s" },
            if calls == 1 { "was" } else { "were" },
            list.join(", ")
        ));
    }
    if let Some((msg, line)) = errors.first() {
        parts.push(format!(
            "{} Tcl error{} stopped parts of the evaluation, the first at <a href=\"#L{line}\">line \
             {line}</a>: {}",
            errors.len(),
            if errors.len() == 1 { "" } else { "s" },
            escape(msg)
        ));
    }
    let filter = if problems_only {
        format!(
            "<a href=\"{}?view=evaluated\">Show all lines</a>",
            escape(file)
        )
    } else {
        format!(
            "<a href=\"{}?view=evaluated&amp;only=problems\">Show only the lines with problems</a>",
            escape(file)
        )
    };
    let _ = write!(
        s,
        "<div class=\"alert note\" role=\"note\"><b>Partially evaluated.</b> {}. Constraints those \
         calls would have set are missing from the index. {filter}</div>",
        parts.join("; ")
    );
    s
}

/// Rows for calls of unknown commands, counted per line (loops repeat
/// them); returns the count and first line per command for the summary.
fn unknown_rows<'a>(
    calls: &'a [(String, lutshark_model::Location)],
    by_line: &mut BTreeMap<u32, Vec<(Row, String)>>,
) -> BTreeMap<&'a str, (usize, u32)> {
    let mut unknown: BTreeMap<&str, (usize, u32)> = BTreeMap::new();
    let mut per_line: BTreeMap<(u32, &str), usize> = BTreeMap::new();
    for (name, loc) in calls {
        let line = loc.start.line();
        let e = unknown.entry(name.as_str()).or_insert((0, line));
        e.0 += 1;
        e.1 = e.1.min(line);
        *per_line.entry((line, name.as_str())).or_default() += 1;
    }
    for ((line, name), n) in &per_line {
        let times = if *n > 1 {
            format!(" (\u{d7}{n} on this line)")
        } else {
            String::new()
        };
        by_line.entry(*line).or_default().push((
            Row::Unknown,
            format!(
                "not executed, unknown command: <code>{}</code>{times}",
                escape(name)
            ),
        ));
    }
    unknown
}

/// The *Evaluated* view; `problems_only` keeps the lines with unknown
/// commands or errors.
pub(super) fn render(
    project: &str,
    version: &str,
    path: &RepoPath,
    lang: Language,
    text: &str,
    problems_only: bool,
) -> String {
    let eval = match lutshark_tcl::evaluate_file(path, lang, text) {
        Ok(e) => e,
        Err(e) => return empty_state(icon::FILE, &format!("The Tcl sandbox stopped: {e}")),
    };
    let ident_link = |name: &str| ident_url(project, version, name);
    let src = code_lines(Some(lang), text, &ident_link);
    let mut by_line: BTreeMap<u32, Vec<(Row, String)>> = BTreeMap::new();
    let mut commands = 0usize;
    for r in &eval.records {
        let query =
            lutshark_tcl::SubstituteCommand::find(&r.command).is_some_and(|c| c.returns_collection);
        if !query {
            commands += 1;
        }
        let rendered = lutshark_tcl::render(r);
        let html = code_lines(Some(lang), &rendered, &ident_link).concat();
        let via = r.via.last().map_or(String::new(), |c| {
            format!(
                " <a class=\"via\" href=\"#L{0}\">via proc call, line {0}</a>",
                c.start.line()
            )
        });
        by_line.entry(r.location.start.line()).or_default().push((
            if query { Row::Query } else { Row::Command },
            format!("<code>{html}</code>{via}"),
        ));
    }
    // A query is shown only where no command on the same line uses it.
    for rows in by_line.values_mut() {
        if rows.iter().any(|(k, _)| *k == Row::Command) {
            rows.retain(|(k, _)| *k != Row::Query);
        }
    }
    let unknown = unknown_rows(&eval.unknown_commands, &mut by_line);
    let errors: Vec<(String, u32)> = eval
        .errors
        .iter()
        .map(|(msg, loc)| (msg.clone(), loc.start.line()))
        .collect();
    for (msg, line) in &errors {
        by_line
            .entry(*line)
            .or_default()
            .push((Row::Error, format!("Tcl error: {}", escape(msg))));
    }
    let file = path_url(project, version, path.as_str());
    let mut s = summary(commands, &unknown, &errors, &file, problems_only);
    if problems_only {
        by_line.retain(|_, rows| rows.iter().any(|(k, _)| k.problem()));
    }
    if by_line.is_empty() {
        s.push_str(&empty_state(
            icon::FILE,
            if problems_only {
                "No line has problems."
            } else {
                "This file issues no Quartus commands."
            },
        ));
        return s;
    }
    s.push_str("<div class=\"card code evaluated\"><table><tbody>");
    for (line, rows) in &by_line {
        let idx = usize::try_from(*line).unwrap_or(1).saturating_sub(1);
        let _ = write!(
            s,
            "<tr id=\"L{line}\" class=\"srcline\"><td class=\"ln\"><a href=\"{}#L{line}\">{line}</a></td><td class=\"src\">{}</td></tr>",
            escape(&file),
            src.get(idx).map_or("", String::as_str)
        );
        for (kind, html) in rows {
            let _ = write!(
                s,
                "<tr class=\"exp {}\"><td class=\"ln\"></td><td class=\"src\"><span class=\"arrow\">&#8627;</span>{html}</td></tr>",
                kind.class()
            );
        }
    }
    s.push_str("</tbody></table></div>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDC: &str = "create_clock -name c -period 10 [get_ports clk]\n\
        foreach p {a b c} { query_collection $p }\n\
        query_collection x\n\
        set_false_path -from [get_ports a] -to [get_ports b]\n";

    fn html(only: bool) -> String {
        render(
            "p",
            "latest",
            &RepoPath::new("t.sdc").unwrap(),
            Language::Sdc,
            SDC,
            only,
        )
    }

    #[test]
    fn unknown_commands_are_counted_not_repeated() {
        let h = html(false);
        assert!(h.contains("Partially evaluated."), "{h}");
        assert!(
            h.contains(
                "<code>query_collection</code> \u{d7}4 (first at <a href=\"#L2\">line 2</a>)"
            ),
            "{h}"
        );
        assert!(h.contains("(\u{d7}3 on this line)"), "{h}");
        assert_eq!(h.matches("not executed, unknown command").count(), 2);
        assert!(!h.contains("exactly as written"));
    }

    #[test]
    fn the_filter_keeps_the_lines_with_problems() {
        let h = html(true);
        assert!(h.contains("id=\"L2\"") && h.contains("id=\"L3\""));
        assert!(!h.contains("id=\"L1\"") && !h.contains("id=\"L4\""), "{h}");
        assert!(h.contains("Show all lines"));
    }

    #[test]
    fn clean_files_say_so() {
        let h = render(
            "p",
            "latest",
            &RepoPath::new("t.sdc").unwrap(),
            Language::Sdc,
            "create_clock -period 10 [get_ports clk]\n",
            false,
        );
        assert!(
            h.contains("exactly as written") && !h.contains("Partially"),
            "{h}"
        );
    }
}
