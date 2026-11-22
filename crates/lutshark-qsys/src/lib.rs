// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Platform Designer frontend: `.qsys` system files (the `<system>` format
//! and the IP-XACT design format of newer Quartus Pro releases) and the
//! IP-XACT `.ip` files of Quartus Pro, read as XML.
//!
//! A system file declares the system, its instances (`<module>`) and the
//! interfaces it exports (`<interface>`), and connects interfaces of its
//! instances (`<connection>`). This crate turns one file into:
//!
//! * symbols: the system ([`SymbolKind::QsysSystem`]; Quartus writes
//!   `$${FILENAME}` as its name, which stands for the file name), every
//!   instance ([`SymbolKind::Instance`]) and every exported interface
//!   ([`SymbolKind::QsysInterface`]), all with the system as parent;
//! * per instance an [`ReferenceKind::Instantiation`] of its component type
//!   (`kind`), or in Quartus Pro of the `.ip` file that defines it (its
//!   `logicalView`, a path relative to the system file), located exactly
//!   where the instance symbol is, unresolved;
//! * per connection end point and per export, a [`ReferenceKind::Use`] of
//!   the instance (`exact`: the file names it, and instance names are
//!   unique within a system) and a reference to the instance's interface
//!   ([`ReferenceKind::PortConnection`] or [`ReferenceKind::Export`]),
//!   unresolved, with the end point as written (`inst.iface`) as its name.
//!
//! An IP-XACT `.ip` file declares its component ([`SymbolKind::QsysComponent`],
//! the IP variation: the VLNV library, which Quartus Pro sets to the
//! variation name, else the VLNV name, else the file name) and the
//! component's bus interfaces.
//!
//! Which `_hw.tcl` component or which other system a component type names,
//! and so which interface an end point is, can only be decided with every
//! frontend's output; a later pass links them (lutshark-web). The
//! instantiation sits at the instance's location so that pass can pair the
//! two.
//!
//! # Invariants
//!
//! * Nothing outside the given text is read or resolved: no DTD, no
//!   external entity; only the predefined XML entities and character
//!   references are decoded.
//! * Every input file gets a coverage entry: `indexed` for a system or an
//!   IP-XACT component, `skipped` for another root element, `failed` for
//!   malformed XML or text that is not UTF-8.

pub mod parse;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use lutshark_model::{
    Confidence, CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput,
    FrontendOutput, Language, Location, Position, Provenance, Reference, ReferenceKind,
    ReferenceTarget, RepoPath, Symbol, SymbolId, SymbolKind,
};

pub use parse::{IpComponent, Parsed, SystemFile, XmlError, parse};

use parse::Attr;

/// Name under which this frontend records provenance.
pub const NAME: &str = "qsys";

/// Whether this frontend reads files of `lang`.
#[must_use]
pub fn handles(lang: Language) -> bool {
    matches!(lang, Language::Qsys | Language::Ip)
}

/// The system name of a file: the `name` attribute, or the file name
/// without extension when Quartus wrote the `$${FILENAME}` placeholder (or
/// nothing).
#[must_use]
pub fn system_name(file: &SystemFile, path: &RepoPath) -> String {
    match &file.name {
        Some(a) if !a.value.is_empty() && !a.value.contains("${FILENAME}") => a.value.clone(),
        _ => {
            let name = path.file_name();
            name.rsplit_once('.')
                .map_or(name, |(stem, _)| stem)
                .to_owned()
        }
    }
}

/// The Platform Designer frontend.
#[derive(Debug, Clone, Default)]
pub struct QsysFrontend;

impl QsysFrontend {
    /// Creates the frontend.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

/// Line starts of one file.
struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self { text, starts }
    }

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

/// Emits the symbols and references of one system file.
struct Emitter<'a> {
    path: &'a RepoPath,
    lang: Language,
    lines: Lines<'a>,
    prov: &'a Provenance,
    out: &'a mut FrontendOutput,
}

fn id(s: String) -> Result<SymbolId, FrontendError> {
    SymbolId::new(s).map_err(|e| FrontendError::Backend(e.to_string()))
}

impl Emitter<'_> {
    fn loc(&self, offset: usize) -> Location {
        Location::new(self.path.clone(), self.lines.position(offset))
    }

    fn symbol(
        &mut self,
        tag: &str,
        name: &str,
        kind: SymbolKind,
        offset: usize,
        parent: Option<&SymbolId>,
    ) -> Result<SymbolId, FrontendError> {
        let pos = self.lines.position(offset);
        let id = id(format!(
            "qsys:{tag}:{}:{}:{}:{name}",
            self.path,
            pos.line(),
            pos.column()
        ))?;
        // Two names cannot start at the same byte; the check only keeps a
        // hostile file from breaking the uniqueness invariant.
        if !self.out.symbols.iter().any(|s| s.id == id) {
            self.out.symbols.push(Symbol {
                id: id.clone(),
                name: name.to_owned(),
                kind,
                language: self.lang,
                location: self.loc(offset),
                parent: parent.cloned(),
                provenance: self.prov.clone(),
            });
        }
        Ok(id)
    }

    fn reference(
        &mut self,
        kind: ReferenceKind,
        offset: usize,
        target: Result<SymbolId, String>,
        detail: String,
    ) {
        let (target, confidence) = match target {
            Ok(id) => (ReferenceTarget::Symbol { id }, Confidence::Exact),
            Err(name) => (ReferenceTarget::Unresolved { name }, Confidence::Unresolved),
        };
        self.out.references.push(Reference {
            kind,
            location: self.loc(offset),
            target,
            confidence,
            detail: Some(detail),
            provenance: self.prov.clone(),
        });
    }

    /// The two references of an end point `inst.iface`: the instance in this
    /// file and the instance's interface (left for the linking pass).
    fn end_point(
        &mut self,
        point: &Attr,
        kind: ReferenceKind,
        what: &str,
        instances: &BTreeMap<String, Vec<SymbolId>>,
    ) {
        let Some((inst, _)) = point.value.split_once('.') else {
            self.reference(
                ReferenceKind::Use,
                point.offset,
                Err(point.value.clone()),
                format!("{what} \u{2014} not of the form instance.interface"),
            );
            return;
        };
        match instances.get(inst).map(Vec::as_slice) {
            Some([one]) => {
                self.reference(
                    ReferenceKind::Use,
                    point.offset,
                    Ok(one.clone()),
                    what.to_owned(),
                );
            }
            found => {
                let why = match found {
                    Some(many) => format!("{} instances named {inst}", many.len()),
                    None => format!("no instance {inst} in this system"),
                };
                self.reference(
                    ReferenceKind::Use,
                    point.offset,
                    Err(inst.to_owned()),
                    format!("{what} \u{2014} {why}"),
                );
            }
        }
        self.reference(
            kind,
            point.offset_of(inst.len() + 1),
            Err(point.value.clone()),
            what.to_owned(),
        );
    }

    fn system(&mut self, sys: &SystemFile) -> Result<(), FrontendError> {
        let name = system_name(sys, self.path);
        let at = sys.name.as_ref().map_or(sys.offset, |a| a.offset);
        let system = self.symbol("system", &name, SymbolKind::QsysSystem, at, None)?;

        let mut instances: BTreeMap<String, Vec<SymbolId>> = BTreeMap::new();
        for inst in &sys.instances {
            let n = &inst.name;
            let iid = self.symbol(
                "instance",
                &n.value,
                SymbolKind::Instance,
                n.offset,
                Some(&system),
            )?;
            instances.entry(n.value.clone()).or_default().push(iid);
            let kind = inst.kind.as_ref().map(|k| k.value.as_str());
            let target = inst.view.as_ref().map(|v| v.value.as_str()).or(kind);
            if let Some(target) = target {
                let mut detail = format!("instance {} of {}", n.value, kind.unwrap_or("?"));
                if let Some(v) = &inst.version {
                    detail.push(' ');
                    detail.push_str(v);
                }
                if let Some(view) = &inst.view {
                    let _ = write!(detail, ", defined by {}", view.value);
                }
                if !inst.enabled {
                    detail.push_str(" (disabled)");
                }
                self.reference(
                    ReferenceKind::Instantiation,
                    n.offset,
                    Err(target.to_owned()),
                    detail,
                );
            }
        }

        for e in &sys.exports {
            self.symbol(
                "interface",
                &e.name.value,
                SymbolKind::QsysInterface,
                e.name.offset,
                Some(&system),
            )?;
            if let Some(internal) = &e.internal {
                let mut what = format!("{} exported as {}", internal.value, e.name.value);
                if let Some(k) = &e.kind {
                    let _ = write!(what, " ({k})");
                }
                self.end_point(internal, ReferenceKind::Export, &what, &instances);
            }
        }

        for c in &sys.connections {
            let (Some(start), Some(end)) = (&c.start, &c.end) else {
                continue;
            };
            let mut what = format!(
                "{} connection {} \u{2192} {}",
                c.kind.as_deref().unwrap_or("unknown"),
                start.value,
                end.value
            );
            if let Some(base) = &c.base_address {
                let _ = write!(what, ", base address {base}");
            }
            self.end_point(start, ReferenceKind::PortConnection, &what, &instances);
            self.end_point(end, ReferenceKind::PortConnection, &what, &instances);
        }
        Ok(())
    }
}

impl Emitter<'_> {
    fn component(&mut self, ip: &IpComponent) -> Result<(), FrontendError> {
        let named = ip.library.as_ref().or(ip.name.as_ref());
        let name = named.map_or_else(
            || {
                let file = self.path.file_name();
                file.rsplit_once('.')
                    .map_or(file, |(stem, _)| stem)
                    .to_owned()
            },
            |n| n.value.clone(),
        );
        let at = named.map_or(ip.offset, |n| n.offset);
        let component = self.symbol("component", &name, SymbolKind::QsysComponent, at, None)?;
        for i in &ip.interfaces {
            self.symbol(
                "interface",
                &i.name.value,
                SymbolKind::QsysInterface,
                i.name.offset,
                Some(&component),
            )?;
        }
        Ok(())
    }
}

impl Frontend for QsysFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        Language::from_path(path).is_some_and(handles)
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        let info = self.info();
        let prov = info.provenance(&input.commit);
        let mut out = FrontendOutput::empty(info, input.commit.clone());
        for f in &input.files {
            let lang = Language::from_path(&f.path).filter(|l| handles(*l));
            let Some(lang) = lang else {
                out.coverage.record(
                    f.path.clone(),
                    Language::from_path(&f.path),
                    CoverageStatus::Skipped {
                        reason: "not a Platform Designer file".to_owned(),
                    },
                );
                continue;
            };
            let status = match std::str::from_utf8(&f.content) {
                Err(e) => CoverageStatus::Failed {
                    reason: format!("not UTF-8 (byte {})", e.valid_up_to()),
                },
                Ok(text) => match parse(text) {
                    Err(e) => CoverageStatus::Failed {
                        reason: format!(
                            "malformed XML at line {}: {}",
                            Lines::new(text).position(e.offset).line(),
                            e.message
                        ),
                    },
                    Ok(Parsed::Other { root }) => CoverageStatus::Skipped {
                        reason: format!(
                            "root element <{root}> is neither a Platform Designer system \
                             nor an IP-XACT component"
                        ),
                    },
                    Ok(Parsed::Component(ip)) => {
                        Emitter {
                            path: &f.path,
                            lang,
                            lines: Lines::new(text),
                            prov: &prov,
                            out: &mut out,
                        }
                        .component(&ip)?;
                        CoverageStatus::Indexed
                    }
                    Ok(Parsed::System(sys)) => {
                        Emitter {
                            path: &f.path,
                            lang,
                            lines: Lines::new(text),
                            prov: &prov,
                            out: &mut out,
                        }
                        .system(&sys)?;
                        CoverageStatus::Indexed
                    }
                },
            };
            out.coverage.record(f.path.clone(), Some(lang), status);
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

    const SYS: &str = "<system name=\"$${FILENAME}\">\n\
        <interface name=\"leds\" internal=\"led_ctrl_0.leds\" type=\"conduit\" dir=\"end\" />\n\
        <module name=\"led_ctrl_0\" kind=\"led_ctrl\" version=\"1.0\" enabled=\"1\" />\n\
        <module name=\"m\" kind=\"altera_jtag_avalon_master\" />\n\
        <connection kind=\"avalon\" start=\"m.master\" end=\"led_ctrl_0.avs\">\n\
        <parameter name=\"baseAddress\" value=\"0x00020000\" />\n</connection>\n\
        <connection kind=\"clock\" start=\"nope.clk\" end=\"m.clk\" />\n\
        </system>\n";

    fn run(files: &[(&str, &str)]) -> FrontendOutput {
        let input = input(files);
        let out = QsysFrontend::new().index(&input).unwrap();
        assert_eq!(out.validate(&input), vec![]);
        out
    }

    #[test]
    fn system_instances_and_exports_become_symbols() {
        let out = run(&[("hw/top_sys.qsys", SYS)]);
        let names: Vec<(&str, SymbolKind, u32)> = out
            .symbols
            .iter()
            .map(|s| (s.name.as_str(), s.kind, s.location.start.line()))
            .collect();
        assert_eq!(
            names,
            [
                ("top_sys", SymbolKind::QsysSystem, 1),
                ("led_ctrl_0", SymbolKind::Instance, 3),
                ("m", SymbolKind::Instance, 4),
                ("leds", SymbolKind::QsysInterface, 2),
            ]
        );
        assert!(
            out.symbols[1..]
                .iter()
                .all(|s| s.parent.as_ref() == Some(&out.symbols[0].id))
        );
        assert_eq!(out.coverage.entries[0].status, CoverageStatus::Indexed);
    }

    #[test]
    fn instantiations_sit_on_the_instance_and_name_the_component_type() {
        let out = run(&[("top_sys.qsys", SYS)]);
        let inst: Vec<&Reference> = out
            .references
            .iter()
            .filter(|r| r.kind == ReferenceKind::Instantiation)
            .collect();
        assert_eq!(inst.len(), 2);
        assert_eq!(inst[0].location, out.symbols[1].location);
        assert_eq!(
            inst[0].target,
            ReferenceTarget::Unresolved {
                name: "led_ctrl".into()
            }
        );
        assert_eq!(
            inst[0].detail.as_deref(),
            Some("instance led_ctrl_0 of led_ctrl 1.0")
        );
    }

    #[test]
    fn end_points_name_the_instance_exactly_and_leave_the_interface_open() {
        let out = run(&[("top_sys.qsys", SYS)]);
        let on_line = |l: u32| -> Vec<(ReferenceKind, Confidence, String, u32)> {
            out.references
                .iter()
                .filter(|r| r.location.start.line() == l)
                .map(|r| {
                    let t = match &r.target {
                        ReferenceTarget::Symbol { id } => id.to_string(),
                        ReferenceTarget::Unresolved { name } => name.clone(),
                    };
                    (r.kind, r.confidence, t, r.location.start.column())
                })
                .collect()
        };
        let led = out.symbols[1].id.to_string();
        let m = out.symbols[2].id.to_string();
        // Export on line 2: internal="led_ctrl_0.leds" starts at column 34.
        assert_eq!(
            on_line(2),
            [
                (ReferenceKind::Use, Confidence::Exact, led.clone(), 34),
                (
                    ReferenceKind::Export,
                    Confidence::Unresolved,
                    "led_ctrl_0.leds".to_owned(),
                    45
                ),
            ]
        );
        let conn = on_line(5);
        assert_eq!(conn.len(), 4);
        assert_eq!(conn[0].2, m);
        assert_eq!(conn[2].2, led);
        assert_eq!(conn[3].2, "led_ctrl_0.avs");
        let detail = out
            .references
            .iter()
            .find(|r| r.location.start.line() == 5)
            .and_then(|r| r.detail.clone())
            .unwrap();
        assert_eq!(
            detail,
            "avalon connection m.master \u{2192} led_ctrl_0.avs, base address 0x00020000"
        );
        // An unknown instance is reported, not dropped.
        let nope = on_line(8);
        assert_eq!(nope[0].1, Confidence::Unresolved);
        assert_eq!(nope[0].2, "nope");
    }

    #[test]
    fn coverage_tells_failed_skipped_and_indexed_apart() {
        let out = run(&[
            ("a.qsys", SYS),
            ("b.qsys", "<system><module name=\"x\"></system>"),
            ("c.ip", "<?xml version=\"1.0\"?>\n<project/>"),
            ("d.qsys", "\u{0}\u{1}"),
        ]);
        let status: Vec<&str> = out
            .coverage
            .entries
            .iter()
            .map(|e| match &e.status {
                CoverageStatus::Indexed => "indexed",
                CoverageStatus::Skipped { .. } => "skipped",
                CoverageStatus::Failed { .. } => "failed",
                CoverageStatus::Partial { .. } => "partial",
            })
            .collect();
        assert_eq!(status, ["indexed", "failed", "skipped", "failed"]);
        assert!(
            out.symbols
                .iter()
                .all(|s| s.location.path.as_str() == "a.qsys")
        );
    }

    #[test]
    fn ip_xact_files_declare_the_component_and_its_interfaces() {
        let out = run(&[(
            "ip/sys/sys_bridge.ip",
            "<spirit:component xmlns:spirit=\"x\">\n<spirit:library>sys_bridge</spirit:library>\n\
             <spirit:name>mm_bridge</spirit:name>\n\
             <spirit:busInterfaces><spirit:busInterface><spirit:name>s0</spirit:name>\
             </spirit:busInterface></spirit:busInterfaces></spirit:component>",
        )]);
        let s: Vec<(&str, SymbolKind, u32)> = out
            .symbols
            .iter()
            .map(|s| (s.name.as_str(), s.kind, s.location.start.line()))
            .collect();
        assert_eq!(
            s,
            [
                ("sys_bridge", SymbolKind::QsysComponent, 2),
                ("s0", SymbolKind::QsysInterface, 4)
            ]
        );
        assert_eq!(out.symbols[1].parent.as_ref(), Some(&out.symbols[0].id));
        assert_eq!(out.coverage.entries[0].status, CoverageStatus::Indexed);
    }

    #[test]
    fn pro_instances_instantiate_their_ip_file() {
        let out = run(&[(
            "sys.qsys",
            "<system name=\"sys\"><module name=\"b\" kind=\"altera_generic_component\" version=\"1.0\">\
             <parameter name=\"logicalView\">ip/sys/sys_bridge.ip</parameter></module></system>",
        )]);
        let r = &out.references[0];
        assert_eq!(r.kind, ReferenceKind::Instantiation);
        assert_eq!(
            r.target,
            ReferenceTarget::Unresolved {
                name: "ip/sys/sys_bridge.ip".into()
            }
        );
        assert_eq!(
            r.detail.as_deref(),
            Some("instance b of altera_generic_component 1.0, defined by ip/sys/sys_bridge.ip")
        );
    }

    #[test]
    fn explicit_system_names_are_kept() {
        let out = run(&[("x.qsys", "<system name=\"soc\"/>")]);
        assert_eq!(out.symbols[0].name, "soc");
    }
}
