// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The Tcl frontend: SDC, QSF, QIP and `_hw.tcl` files evaluated in the
//! sandbox, turned into constraint references.
//!
//! Every recorded Quartus command that names design objects (through a
//! collection query such as `[get_ports {clk}]`, or through `-to`/`-from`
//! in QSF assignments) yields one [`ReferenceKind::Constraint`] per name,
//! located at the command's source line and carrying the fully substituted
//! command as detail. Names are reported as written after substitution;
//! linking them to declarations is left to a later pass, so the target is
//! [`ReferenceTarget::Unresolved`] with that name.
//!
//! Coverage: `indexed` when the file evaluated without unknown commands or
//! errors, `partial` with the unknown commands and errors otherwise, and
//! `failed` when a limit stopped the evaluation.

use std::fmt::Write as _;

use lutshark_model::{
    Confidence, CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput,
    FrontendOutput, Language, Reference, ReferenceKind, ReferenceTarget, RepoPath,
};

use crate::interp::list;
use crate::{
    CommandRecord, Dialect, Evaluation, SandboxEvaluator, SandboxPolicy, SubstituteCommand,
    TclError, TclEvaluator, TclScript,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "tcl";

/// Detail of the reference a QSF emits for its `TOP_LEVEL_ENTITY`.
pub const TOP_LEVEL_DETAIL: &str = "top-level entity";

/// Options of collection queries that take no value.
const FLAG_OPTIONS: &[&str] = &[
    "-nocase",
    "-nowarn",
    "-compatibility_mode",
    "-hierarchical",
    "-no_duplicates",
];

/// QSF options whose value names a design object.
const OBJECT_OPTIONS: &[&str] = &["-to", "-from"];

/// The Tcl dialect of a language, if this frontend handles it.
#[must_use]
pub fn dialect(lang: Language) -> Option<Dialect> {
    match lang {
        Language::Sdc => Some(Dialect::Sdc),
        Language::Qsf => Some(Dialect::Qsf),
        Language::Qip => Some(Dialect::Qip),
        Language::HwTcl => Some(Dialect::HwTcl),
        _ => None,
    }
}

/// Evaluates one Tcl-based file with the default policy.
///
/// # Errors
///
/// [`TclError`] if a limit stops the evaluation or the language is not a
/// Quartus Tcl dialect.
pub fn evaluate_file(
    path: &RepoPath,
    lang: Language,
    source: &str,
) -> Result<Evaluation, TclError> {
    let Some(dialect) = dialect(lang) else {
        return Err(TclError::Internal(format!(
            "{path} is not an SDC, QSF, QIP or _hw.tcl file"
        )));
    };
    SandboxEvaluator.evaluate(
        &TclScript {
            path: path.clone(),
            dialect,
            source: source.to_owned(),
        },
        &SandboxPolicy::default(),
    )
}

/// The recorded command as Quartus would see it, as a Tcl command line.
#[must_use]
pub fn render(record: &CommandRecord) -> String {
    let mut out = list::quote_element(&record.command, true);
    for a in &record.args {
        out.push(' ');
        // Collection queries are shown as the command substitution they
        // stand for, not as a braced list element.
        if collection(a).is_some() {
            out.push_str(a);
        } else {
            out.push_str(&list::quote_element(a, false));
        }
    }
    out
}

/// Splits a collection string such as `[get_ports {a b}]` into the query
/// command and its object patterns.
fn collection(arg: &str) -> Option<(String, Vec<String>)> {
    let inner = arg.strip_prefix('[')?.strip_suffix(']')?;
    let words = list::parse_list(inner).ok()?;
    let (cmd, rest) = words.split_first()?;
    let sc = SubstituteCommand::find(cmd)?;
    if !sc.returns_collection {
        return None;
    }
    let mut patterns = Vec::new();
    for w in rest {
        if FLAG_OPTIONS.contains(&w.as_str()) || w.starts_with('-') {
            continue;
        }
        // A single argument may hold several patterns: {a b c}.
        match list::parse_list(w) {
            Ok(items) => patterns.extend(items),
            Err(_) => patterns.push(w.clone()),
        }
    }
    Some((cmd.clone(), patterns))
}

/// Base name of an object pattern: the bus index is dropped (`led[3]` ->
/// `led`, `key[*]` -> `key`); hierarchy and wildcards are kept.
#[must_use]
pub fn base_name(pattern: &str) -> &str {
    match pattern.find('[') {
        Some(i) if pattern.ends_with(']') && i > 0 => &pattern[..i],
        _ => pattern,
    }
}

/// Design-object names a recorded command refers to, with the query or
/// option they came from.
#[must_use]
pub fn objects(record: &CommandRecord) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if SubstituteCommand::find(&record.command).is_some_and(|c| c.returns_collection) {
        // The query itself; its result is attributed to the command that
        // uses it.
        return out;
    }
    let mut args = record.args.iter().peekable();
    while let Some(a) = args.next() {
        if let Some((query, patterns)) = collection(a) {
            out.extend(patterns.into_iter().map(|p| (p, query.clone())));
        } else if OBJECT_OPTIONS.contains(&a.as_str())
            && let Some(value) = args.next()
        {
            if let Some((query, patterns)) = collection(value) {
                out.extend(patterns.into_iter().map(|p| (p, query.clone())));
            } else {
                out.push((value.clone(), a.clone()));
            }
        }
    }
    out
}

/// The Tcl frontend.
#[derive(Debug, Clone, Default)]
pub struct TclFrontend {
    policy: SandboxPolicy,
}

impl TclFrontend {
    /// Creates the frontend with the default sandbox policy.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Frontend for TclFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        Language::from_path(path).and_then(dialect).is_some()
    }

    #[allow(clippy::too_many_lines)] // evaluate, emit references, then coverage, per file
    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        let info = self.info();
        let prov = info.provenance(&input.commit);
        let mut out = FrontendOutput::empty(info, input.commit.clone());
        for f in &input.files {
            let lang = Language::from_path(&f.path);
            let Some(dialect) = lang.and_then(dialect) else {
                out.coverage.record(
                    f.path.clone(),
                    lang,
                    CoverageStatus::Skipped {
                        reason: "not a Quartus Tcl file".to_owned(),
                    },
                );
                continue;
            };
            let script = TclScript {
                path: f.path.clone(),
                dialect,
                source: String::from_utf8_lossy(&f.content).into_owned(),
            };
            let eval = match SandboxEvaluator.evaluate(&script, &self.policy) {
                Ok(e) => e,
                Err(e) => {
                    out.coverage.record(
                        f.path.clone(),
                        lang,
                        CoverageStatus::Failed {
                            reason: format!("Tcl sandbox: {e}"),
                        },
                    );
                    continue;
                }
            };
            for rec in &eval.records {
                let command = render(rec);
                // set_global_assignment -name TOP_LEVEL_ENTITY <name>
                if rec.command == "set_global_assignment" {
                    let mut it = rec.args.iter();
                    while let Some(a) = it.next() {
                        if a == "-name"
                            && it
                                .next()
                                .is_some_and(|n| n.eq_ignore_ascii_case("TOP_LEVEL_ENTITY"))
                            && let Some(top) = it.next()
                        {
                            out.references.push(Reference {
                                kind: ReferenceKind::Use,
                                location: rec.location.clone(),
                                target: ReferenceTarget::Unresolved { name: top.clone() },
                                confidence: Confidence::Unresolved,
                                detail: Some(TOP_LEVEL_DETAIL.to_owned()),
                                provenance: prov.clone(),
                            });
                        }
                    }
                }
                for (pattern, via) in objects(rec) {
                    let mut detail = format!("{command}  [{via}]");
                    if let Some(call) = rec.via.last() {
                        let _ = write!(detail, " (via proc call at line {})", call.start.line());
                    }
                    out.references.push(Reference {
                        kind: ReferenceKind::Constraint,
                        location: rec.location.clone(),
                        target: ReferenceTarget::Unresolved {
                            name: base_name(&pattern).to_owned(),
                        },
                        confidence: Confidence::Unresolved,
                        detail: Some(detail),
                        provenance: prov.clone(),
                    });
                }
            }
            let status = if eval.unknown_commands.is_empty() && eval.errors.is_empty() {
                CoverageStatus::Indexed
            } else {
                let mut unknown: Vec<&str> = eval
                    .unknown_commands
                    .iter()
                    .map(|(c, _)| c.as_str())
                    .collect();
                unknown.sort_unstable();
                unknown.dedup();
                let mut parts = Vec::new();
                if !unknown.is_empty() {
                    parts.push(format!(
                        "{} call(s) of unknown command(s) not executed: {}",
                        eval.unknown_commands.len(),
                        unknown.join(", ")
                    ));
                }
                if let Some((msg, loc)) = eval.errors.first() {
                    parts.push(format!(
                        "{} Tcl error(s), first at line {}: {msg}",
                        eval.errors.len(),
                        loc.start.line()
                    ));
                }
                CoverageStatus::Partial {
                    reason: parts.join("; "),
                }
            };
            out.coverage.record(f.path.clone(), lang, status);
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
    fn sdc_loops_become_one_constraint_per_port() {
        let src = "set p 20.0\ncreate_clock -name c -period $p [get_ports clk]\n\
                   foreach k {key[0] key[1]} { set_input_delay -clock c 2 [get_ports $k] }\n";
        let input = input(&[("top.sdc", src)]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let refs: Vec<_> = out
            .references
            .iter()
            .map(|r| match &r.target {
                ReferenceTarget::Unresolved { name } => (name.as_str(), r.location.start.line()),
                ReferenceTarget::Symbol { .. } => ("?", 0),
            })
            .collect();
        assert_eq!(refs, [("clk", 2), ("key", 3), ("key", 3)]);
        let d = out.references[0].detail.as_deref().unwrap();
        assert!(
            d.starts_with("create_clock -name c -period 20.0 [get_ports clk]"),
            "{d}"
        );
        assert_eq!(out.coverage.entries[0].status, CoverageStatus::Indexed);
    }

    #[test]
    fn qsf_to_options_are_objects_and_name_values_are_not() {
        let src = "set_location_assignment PIN_A1 -to led[0]\n\
                   set_instance_assignment -name IO_STANDARD \"3.3-V LVTTL\" -to key[*]\n";
        let input = input(&[("top.qsf", src)]);
        let out = TclFrontend::new().index(&input).unwrap();
        let names: Vec<_> = out
            .references
            .iter()
            .filter_map(|r| match &r.target {
                ReferenceTarget::Unresolved { name } => Some(name.as_str()),
                ReferenceTarget::Symbol { .. } => None,
            })
            .collect();
        assert_eq!(names, ["led", "key"]);
        let top = input_top();
        let out = TclFrontend::new().index(&top).unwrap();
        assert!(
            out.references
                .iter()
                .any(|r| r.detail.as_deref() == Some(TOP_LEVEL_DETAIL)
                    && r.target
                        == ReferenceTarget::Unresolved {
                            name: "blinky_top".into()
                        })
        );
    }

    fn input_top() -> FrontendInput {
        input(&[(
            "p.qsf",
            "set_global_assignment -name TOP_LEVEL_ENTITY blinky_top\n",
        )])
    }

    #[test]
    fn unknown_commands_make_the_file_partial() {
        let input = input(&[(
            "x.sdc",
            "exec rm -rf /\ncreate_clock -period 1 [get_ports a]\n",
        )]);
        let out = TclFrontend::new().index(&input).unwrap();
        match &out.coverage.entries[0].status {
            CoverageStatus::Partial { reason } => assert!(reason.contains("exec"), "{reason}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(out.references.len(), 1, "evaluation continued after exec");
    }

    #[test]
    fn base_names_drop_bus_indices_only() {
        assert_eq!(base_name("led[3]"), "led");
        assert_eq!(base_name("key[*]"), "key");
        assert_eq!(base_name("u_sync|q"), "u_sync|q");
        assert_eq!(base_name("*rx*"), "*rx*");
    }
}
