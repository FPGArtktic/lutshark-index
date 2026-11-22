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
//! `_hw.tcl` files also declare the Platform Designer component they
//! describe (`set_module_property NAME`) and its interfaces
//! (`add_interface`); every `add_interface_port` refers to its interface in
//! the same file (`exact`) and to the HDL port it maps (unresolved, linked
//! later to a port of the module named by `set_fileset_property ...
//! TOP_LEVEL`, see [`HW_TOP_LEVEL_DETAIL`] and [`HW_PORT_DETAIL`]).
//!
//! Coverage: `indexed` when the file evaluated without unknown commands or
//! errors, `partial` with the unknown commands and errors otherwise, and
//! `failed` when a limit stopped the evaluation.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use lutshark_model::{
    Confidence, CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput,
    FrontendOutput, Language, Provenance, Reference, ReferenceKind, ReferenceTarget, RepoPath,
    Symbol, SymbolId, SymbolKind,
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

/// Start of the detail of the reference a `_hw.tcl` emits for the
/// top-level HDL module of a fileset (`set_fileset_property <fileset>
/// TOP_LEVEL <module>`); the target is the module name, unresolved.
pub const HW_TOP_LEVEL_DETAIL: &str = "component top-level module";

/// Start of the detail of the reference from `add_interface_port` to the
/// HDL port it maps; the target is the port name, unresolved.
pub const HW_PORT_DETAIL: &str = "HDL port";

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

/// Options whose value names a clock.
const CLOCK_OPTIONS: &[&str] = &["-clock", "-master_clock", "-reference_clock"];

/// The clock a `create_clock` / `create_generated_clock` call declares:
/// its `-name`, or (as Quartus does) the name of its first target.
#[must_use]
pub fn clock_declared(record: &CommandRecord) -> Option<String> {
    if !matches!(
        record.command.as_str(),
        "create_clock" | "create_generated_clock"
    ) {
        return None;
    }
    let mut args = record.args.iter();
    while let Some(a) = args.next() {
        if a == "-name" {
            return args.next().cloned();
        }
    }
    objects(record).into_iter().next().map(|(p, _)| p)
}

/// Names of clocks a recorded command refers to: values of `-clock`,
/// `-master_clock`, `[get_clocks ...]` queries anywhere, and the clocks in
/// `-group` lists of `set_clock_groups`.
#[must_use]
pub fn clock_refs(record: &CommandRecord) -> Vec<String> {
    let mut out = Vec::new();
    let push_value = |v: &str, out: &mut Vec<String>| {
        if let Some((q, patterns)) = collection(v) {
            if q == "get_clocks" {
                out.extend(patterns);
            }
        } else {
            match list::parse_list(v) {
                Ok(items) => out.extend(items.into_iter().filter(|i| !i.starts_with('-'))),
                Err(_) => out.push(v.to_owned()),
            }
        }
    };
    let mut args = record.args.iter();
    while let Some(a) = args.next() {
        if CLOCK_OPTIONS.contains(&a.as_str())
            || (record.command == "set_clock_groups" && a == "-group")
        {
            if let Some(v) = args.next() {
                if a == "-group" {
                    // A group is a list of clock names or queries.
                    match list::parse_list(v) {
                        Ok(items) => {
                            for i in items {
                                push_value(&i, &mut out);
                            }
                        }
                        Err(_) => push_value(v, &mut out),
                    }
                } else {
                    push_value(v, &mut out);
                }
            }
        } else if let Some((q, patterns)) = collection(a)
            && q == "get_clocks"
        {
            out.extend(patterns);
        }
    }
    out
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
        if CLOCK_OPTIONS.contains(&a.as_str()) {
            // A clock, not a design object (see clock_refs).
            args.next();
        } else if let Some((query, patterns)) = collection(a) {
            if query != "get_clocks" {
                out.extend(patterns.into_iter().map(|p| (p, query.clone())));
            }
        } else if OBJECT_OPTIONS.contains(&a.as_str())
            && let Some(value) = args.next()
        {
            if let Some((query, patterns)) = collection(value) {
                if query != "get_clocks" {
                    out.extend(patterns.into_iter().map(|p| (p, query.clone())));
                }
            } else {
                out.push((value.clone(), a.clone()));
            }
        }
    }
    out
}

fn record_id(tag: &str, rec: &CommandRecord, name: &str) -> Result<SymbolId, FrontendError> {
    let loc = &rec.location;
    SymbolId::new(format!(
        "tcl:{tag}:{}:{}:{}:{name}",
        loc.path,
        loc.start.line(),
        loc.start.column()
    ))
    .map_err(|e| FrontendError::Backend(e.to_string()))
}

fn reference(
    kind: ReferenceKind,
    rec: &CommandRecord,
    target: Result<SymbolId, String>,
    detail: String,
    prov: &Provenance,
) -> Reference {
    let (target, confidence) = match target {
        Ok(id) => (ReferenceTarget::Symbol { id }, Confidence::Exact),
        Err(name) => (ReferenceTarget::Unresolved { name }, Confidence::Unresolved),
    };
    Reference {
        kind,
        location: rec.location.clone(),
        target,
        confidence,
        detail: Some(detail),
        provenance: prov.clone(),
    }
}

/// Options of `set_location_assignment` that take a value.
const LOCATION_OPTIONS: &[&str] = &["-to", "-from", "-comment", "-tag", "-section_id", "-entity"];

/// The device pin a `set_location_assignment` names (`PIN_A8`), if any.
#[must_use]
pub fn location_pin(record: &CommandRecord) -> Option<&str> {
    if record.command != "set_location_assignment" {
        return None;
    }
    let mut args = record.args.iter();
    while let Some(a) = args.next() {
        if LOCATION_OPTIONS.contains(&a.as_str()) {
            args.next();
        } else if !a.starts_with('-') {
            return Some(a);
        }
    }
    None
}

/// The component a `_hw.tcl` file describes: symbols for the component and
/// its interfaces, references from interface ports to their interface and
/// to the HDL port, and the fileset top-level modules.
fn hw_component(
    lang: Language,
    eval: &Evaluation,
    prov: &Provenance,
    out: &mut FrontendOutput,
) -> Result<(), FrontendError> {
    let is = |r: &CommandRecord, cmd: &str| r.command == cmd;
    // The last NAME wins, as in Platform Designer.
    let component = eval
        .records
        .iter()
        .filter(|r| is(r, "set_module_property"))
        .filter(|r| {
            r.args
                .first()
                .is_some_and(|a| a.eq_ignore_ascii_case("NAME"))
        })
        .filter_map(|r| r.args.get(1).map(|n| (r, n)))
        .next_back();
    let component = match component {
        Some((rec, name)) => {
            let id = record_id("qsys-component", rec, name)?;
            out.symbols.push(Symbol {
                id: id.clone(),
                name: name.clone(),
                kind: SymbolKind::QsysComponent,
                language: lang,
                location: rec.location.clone(),
                parent: None,
                provenance: prov.clone(),
            });
            Some(id)
        }
        None => None,
    };
    let mut interfaces: BTreeMap<&str, Vec<SymbolId>> = BTreeMap::new();
    for rec in eval.records.iter().filter(|r| is(r, "add_interface")) {
        let Some(name) = rec.args.first() else {
            continue;
        };
        let id = record_id("qsys-interface", rec, name)?;
        if out.symbols.iter().any(|s| s.id == id) {
            // The same call twice in a loop: one declaration.
            continue;
        }
        out.symbols.push(Symbol {
            id: id.clone(),
            name: name.clone(),
            kind: SymbolKind::QsysInterface,
            language: lang,
            location: rec.location.clone(),
            parent: component.clone(),
            provenance: prov.clone(),
        });
        interfaces.entry(name).or_default().push(id);
    }
    for rec in &eval.records {
        let command = render(rec);
        if is(rec, "add_interface_port")
            && let [iface, port, rest @ ..] = rec.args.as_slice()
        {
            let iface_ref = match interfaces.get(iface.as_str()).map(Vec::as_slice) {
                Some([one]) => Ok(one.clone()),
                Some(many) => Err(format!("{} interfaces named {iface}", many.len())),
                None => Err(format!("no add_interface {iface} in this file")),
            };
            out.references.push(match iface_ref {
                Ok(id) => reference(ReferenceKind::Use, rec, Ok(id), command.clone(), prov),
                Err(why) => reference(
                    ReferenceKind::Use,
                    rec,
                    Err(iface.clone()),
                    format!("{command} \u{2014} {why}"),
                    prov,
                ),
            });
            let mut what = format!("{HW_PORT_DETAIL} of interface {iface}");
            match rest {
                [role, dir, ..] => {
                    let _ = write!(what, " (role {role}, {dir})");
                }
                [role] => {
                    let _ = write!(what, " (role {role})");
                }
                [] => {}
            }
            out.references.push(reference(
                ReferenceKind::PortConnection,
                rec,
                Err(port.clone()),
                format!("{what}: {command}"),
                prov,
            ));
        } else if is(rec, "set_fileset_property")
            && let [fileset, property, module, ..] = rec.args.as_slice()
            && property.eq_ignore_ascii_case("TOP_LEVEL")
        {
            out.references.push(reference(
                ReferenceKind::Use,
                rec,
                Err(module.clone()),
                format!("{HW_TOP_LEVEL_DETAIL} of fileset {fileset}: {command}"),
                prov,
            ));
        }
    }
    Ok(())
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
        let mut evaluated = Vec::new();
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
            if let Some(l) = lang {
                evaluated.push((f.path.clone(), l, eval));
            }
        }

        // Clock declarations across all files of the commit (Quartus has one
        // clock namespace per project).
        let mut clocks: std::collections::BTreeMap<String, Vec<lutshark_model::SymbolId>> =
            std::collections::BTreeMap::new();
        for (_, lang, eval) in &evaluated {
            for rec in &eval.records {
                let Some(name) = clock_declared(rec) else {
                    continue;
                };
                let loc = &rec.location;
                let id = lutshark_model::SymbolId::new(format!(
                    "tcl:clock:{}:{}:{}:{name}",
                    loc.path,
                    loc.start.line(),
                    loc.start.column()
                ))
                .map_err(|e| FrontendError::Backend(e.to_string()))?;
                if out.symbols.iter().any(|s| s.id == id) {
                    continue;
                }
                clocks.entry(name.clone()).or_default().push(id.clone());
                out.symbols.push(lutshark_model::Symbol {
                    id,
                    name,
                    kind: lutshark_model::SymbolKind::Clock,
                    language: *lang,
                    location: loc.clone(),
                    parent: None,
                    provenance: prov.clone(),
                });
            }
        }

        for (_, lang, eval) in &evaluated {
            if *lang == Language::HwTcl {
                hw_component(*lang, eval, &prov, &mut out)?;
            }
            // Device pins, so that a search for PIN_A8 finds its assignment.
            for rec in &eval.records {
                let Some(pin) = location_pin(rec) else {
                    continue;
                };
                let id = record_id("pin", rec, pin)?;
                if out.symbols.iter().any(|s| s.id == id) {
                    continue;
                }
                out.symbols.push(Symbol {
                    id,
                    name: pin.to_owned(),
                    kind: SymbolKind::Pin,
                    language: *lang,
                    location: rec.location.clone(),
                    parent: None,
                    provenance: prov.clone(),
                });
            }
        }

        for (_, _, eval) in &evaluated {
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
                for clock in clock_refs(rec) {
                    let (target, confidence, note) = match clocks.get(&clock).map(Vec::as_slice) {
                        Some([id]) => (
                            ReferenceTarget::Symbol { id: id.clone() },
                            Confidence::Resolved,
                            "clock defined by create_clock".to_owned(),
                        ),
                        Some(many) => (
                            ReferenceTarget::Unresolved { name: clock.clone() },
                            Confidence::Unresolved,
                            format!("{} clocks with this name", many.len()),
                        ),
                        None => (
                            ReferenceTarget::Unresolved { name: clock.clone() },
                            Confidence::Unresolved,
                            "no create_clock with this name (derived PLL clocks are not modelled yet)"
                                .to_owned(),
                        ),
                    };
                    out.references.push(Reference {
                        kind: ReferenceKind::Use,
                        location: rec.location.clone(),
                        target,
                        confidence,
                        detail: Some(format!("{command} \u{2014} {note}")),
                        provenance: prov.clone(),
                    });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_assignments_declare_their_pin() {
        let input = input(&[(
            "top.qsf",
            "set_location_assignment PIN_A8 -to led[0]\nset_location_assignment -to led[1] PIN_A9\nset_instance_assignment -name IO_STANDARD \"3.3-V LVTTL\" -to led[0]\n",
        )]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let pins: Vec<(&str, u32)> = out
            .symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Pin)
            .map(|s| (s.name.as_str(), s.location.start.line()))
            .collect();
        assert_eq!(pins, [("PIN_A8", 1), ("PIN_A9", 2)]);
    }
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
    fn sdc_loops_become_one_constraint_per_port() {
        let src = "set p 20.0\ncreate_clock -name c -period $p [get_ports clk]\n\
                   foreach k {key[0] key[1]} { set_input_delay -clock c 2 [get_ports $k] }\n";
        let input = input(&[("top.sdc", src)]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let refs: Vec<_> = out
            .references
            .iter()
            .filter(|r| r.kind == ReferenceKind::Constraint)
            .map(|r| match &r.target {
                ReferenceTarget::Unresolved { name } => (name.as_str(), r.location.start.line()),
                ReferenceTarget::Symbol { .. } => ("?", 0),
            })
            .collect();
        assert_eq!(refs, [("clk", 2), ("key", 3), ("key", 3)]);
        // Both delays name the clock `c`, which create_clock declares.
        let clock_uses = out
            .references
            .iter()
            .filter(|r| r.kind == ReferenceKind::Use && r.confidence == Confidence::Resolved)
            .count();
        assert_eq!(clock_uses, 2);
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
    fn clocks_are_declared_and_referenced() {
        let src = "create_clock -name clk_50 -period 20 [get_ports clk]\n\
                   create_clock -period 10 [get_ports aux_clk]\n\
                   set_input_delay -clock clk_50 1 [get_ports rst_n]\n\
                   set_clock_groups -asynchronous -group {clk_50} -group [get_clocks aux_clk]\n\
                   set_false_path -from [get_clocks clk_50] -to [get_ports led]\n";
        let input = input(&[("t.sdc", src)]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        let clocks: Vec<_> = out
            .symbols
            .iter()
            .filter(|s| s.kind == lutshark_model::SymbolKind::Clock)
            .map(|s| (s.name.as_str(), s.location.start.line()))
            .collect();
        assert_eq!(clocks, [("clk_50", 1), ("aux_clk", 2)]);
        let clk50 = &out.symbols[0].id;
        let uses: Vec<u32> = out
            .references
            .iter()
            .filter(|r| r.target == ReferenceTarget::Symbol { id: clk50.clone() })
            .map(|r| r.location.start.line())
            .collect();
        assert_eq!(uses, [3, 4, 5]);
        assert!(out.references.iter().all(|r| match &r.target {
            ReferenceTarget::Unresolved { name } => name != "clk_50",
            ReferenceTarget::Symbol { .. } => true,
        }));
        // Ports stay ports: rst_n, led and the clock targets are objects.
        let ports: Vec<_> = out
            .references
            .iter()
            .filter(|r| r.kind == ReferenceKind::Constraint)
            .filter_map(|r| match &r.target {
                ReferenceTarget::Unresolved { name } => Some(name.as_str()),
                ReferenceTarget::Symbol { .. } => None,
            })
            .collect();
        assert_eq!(ports, ["clk", "aux_clk", "rst_n", "led"]);
    }

    #[test]
    fn all_registers_and_fileset_properties_are_recorded_not_unknown() {
        let sdc = "create_clock -name c -period 10 [get_ports clk]\n\
                   set_false_path -from [all_registers] -to [get_ports led]\n";
        let hw = "package require -exact qsys 16.1\n\
                  add_fileset QUARTUS_SYNTH QUARTUS_SYNTH \"\" \"\"\n\
                  set_fileset_property QUARTUS_SYNTH TOP_LEVEL led_ctrl\n";
        let input = input(&[("t.sdc", sdc), ("led_ctrl_hw.tcl", hw)]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        for e in &out.coverage.entries {
            assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
        }
        // all_registers names no port; the port of the same command still
        // becomes a constraint.
        let names: Vec<_> = out
            .references
            .iter()
            .filter(|r| r.kind == ReferenceKind::Constraint)
            .filter_map(|r| match &r.target {
                ReferenceTarget::Unresolved { name } => Some(name.as_str()),
                ReferenceTarget::Symbol { .. } => None,
            })
            .collect();
        assert_eq!(names, ["clk", "led"]);
    }

    #[test]
    fn interface_assignments_and_port_properties_are_recorded_not_unknown() {
        let hw = "package require -exact qsys 16.1\n\
                  add_interface s0 avalon end\n\
                  set_interface_assignment s0 embeddedsw.configuration.isFlash 0\n\
                  add_interface_port s0 s0_address address Input 4\n\
                  set_port_property s0_address VHDL_TYPE STD_LOGIC_VECTOR\n";
        let input = input(&[("mem_hw.tcl", hw)]);
        let out = TclFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        assert_eq!(out.coverage.entries[0].status, CoverageStatus::Indexed);
        let eval =
            evaluate_file(&RepoPath::new("mem_hw.tcl").unwrap(), Language::HwTcl, hw).unwrap();
        assert!(
            eval.unknown_commands.is_empty(),
            "{:?}",
            eval.unknown_commands
        );
        let rendered: Vec<String> = eval.records.iter().map(render).collect();
        assert!(rendered.contains(
            &"set_interface_assignment s0 embeddedsw.configuration.isFlash 0".to_owned()
        ));
        assert!(
            rendered
                .contains(&"set_port_property s0_address VHDL_TYPE STD_LOGIC_VECTOR".to_owned())
        );
    }

    #[test]
    fn base_names_drop_bus_indices_only() {
        assert_eq!(base_name("led[3]"), "led");
        assert_eq!(base_name("key[*]"), "key");
        assert_eq!(base_name("u_sync|q"), "u_sync|q");
        assert_eq!(base_name("*rx*"), "*rx*");
    }
}
