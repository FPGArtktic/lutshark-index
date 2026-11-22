// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Linking Platform Designer facts across frontends (reference scenario
//! 4: component -> interface -> exported signal -> HDL port).
//!
//! Each frontend sees only its own files: `lutshark-qsys` the systems,
//! the Tcl sandbox the `_hw.tcl` components, the lexical index the HDL.
//! This pass joins them after all have run:
//!
//! 1. Instance in a system -> component type: the only `_hw.tcl` component
//!    or system with that name in the repository, `heuristic` (Platform
//!    Designer's IP search paths are not evaluated, and the Quartus IP
//!    library is not in the repository).
//! 2. Connection end point or export `inst.iface` -> the interface `iface`
//!    of that component; as trustworthy as step 1.
//! 3. `_hw.tcl` fileset top level -> HDL module: `resolved` when exactly
//!    one module of that name lies in the component's directory tree (file
//!    paths of a `_hw.tcl` are relative to it), `heuristic` when the only
//!    one lies elsewhere.
//! 4. `add_interface_port` -> port of that module, as trustworthy as
//!    step 3.
//! 5. HDL instantiation of a system name (lexical, no declaration found)
//!    -> the system, `heuristic`: Quartus generates that module.
//! 6. In a file with such an instantiation, an undeclared name
//!    `<export>_<signal>` -> the exported interface, `heuristic`
//!    (Platform Designer names the ports of the generated module that
//!    way; the longest matching export wins).
//! 7. Any other mention without a declaration (lexical, not C/C++) of the
//!    name of exactly one system or component, for example in the
//!    `qsys-script` that generates a system, -> it, `heuristic`.
//!
//! Nothing is linked when the candidate is not unique; the reference then
//! stays `unresolved` and its detail says why.

use std::collections::{BTreeMap, BTreeSet};

use lutshark_model::{
    Confidence, Frontend as _, FrontendOutput, Location, ReferenceKind, ReferenceTarget, RepoPath,
    SymbolId, SymbolKind,
};

fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Directory of a path, with a trailing slash ("" for the root).
fn dir_of(path: &RepoPath) -> &str {
    let p = path.as_str();
    p.rfind('/').map_or("", |i| &p[..=i])
}

/// Whether an instantiation target is a file path (a Quartus Pro
/// `logicalView`) rather than a component type name.
fn is_path(name: &str) -> bool {
    name.contains(['/', '\\']) || name.to_ascii_lowercase().ends_with(".ip")
}

/// `rel` relative to `dir`, normalised; `None` if it leaves the repository
/// or is absolute.
pub(crate) fn join(dir: &str, rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || rel.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// Appends a note to a reference detail.
fn noted(detail: Option<&String>, note: &str) -> String {
    match detail {
        Some(d) if !d.is_empty() => format!("{d} \u{2014} {note}"),
        _ => note.to_owned(),
    }
}

/// What the symbols of all outputs say, by the keys the steps need.
#[derive(Default)]
struct Symbols {
    names: BTreeMap<SymbolId, String>,
    paths: BTreeMap<SymbolId, RepoPath>,
    /// `_hw.tcl` components and systems by exact name.
    components: BTreeMap<String, Vec<SymbolId>>,
    /// `_hw.tcl` components and systems by the file declaring them.
    files: BTreeMap<String, Vec<SymbolId>>,
    /// Systems by lowercase name (HDL names are matched without case).
    systems: BTreeMap<String, Vec<SymbolId>>,
    /// Components and systems by lowercase name.
    named: BTreeMap<String, Vec<SymbolId>>,
    /// Interfaces by (component or system, name).
    interfaces: BTreeMap<(SymbolId, String), Vec<SymbolId>>,
    /// Exported interfaces of each system.
    exports: BTreeMap<SymbolId, Vec<(String, SymbolId)>>,
    /// Instances in system files by (file, name).
    instances: BTreeMap<(RepoPath, String), Vec<Location>>,
    /// HDL modules and entities by lowercase name.
    modules: BTreeMap<String, Vec<SymbolId>>,
    /// Ports by (module, lowercase name).
    ports: BTreeMap<(SymbolId, String), Vec<SymbolId>>,
}

impl Symbols {
    fn collect(outputs: &[FrontendOutput]) -> Self {
        let mut s = Self::default();
        let all: Vec<_> = outputs.iter().flat_map(|o| o.symbols.iter()).collect();
        let kinds: BTreeMap<&SymbolId, SymbolKind> = all.iter().map(|x| (&x.id, x.kind)).collect();
        for x in &all {
            s.names.insert(x.id.clone(), x.name.clone());
            s.paths.insert(x.id.clone(), x.location.path.clone());
            match x.kind {
                SymbolKind::QsysComponent | SymbolKind::QsysSystem => {
                    s.components
                        .entry(x.name.clone())
                        .or_default()
                        .push(x.id.clone());
                    s.files
                        .entry(x.location.path.to_string())
                        .or_default()
                        .push(x.id.clone());
                    s.named.entry(key(&x.name)).or_default().push(x.id.clone());
                    if x.kind == SymbolKind::QsysSystem {
                        s.systems
                            .entry(key(&x.name))
                            .or_default()
                            .push(x.id.clone());
                    }
                }
                SymbolKind::QsysInterface => {
                    if let Some(p) = &x.parent {
                        s.interfaces
                            .entry((p.clone(), x.name.clone()))
                            .or_default()
                            .push(x.id.clone());
                        if kinds.get(p) == Some(&SymbolKind::QsysSystem) {
                            s.exports
                                .entry(p.clone())
                                .or_default()
                                .push((x.name.clone(), x.id.clone()));
                        }
                    }
                }
                SymbolKind::Instance if lutshark_qsys::handles(x.language) => {
                    s.instances
                        .entry((x.location.path.clone(), x.name.clone()))
                        .or_default()
                        .push(x.location.clone());
                }
                SymbolKind::Module | SymbolKind::Entity => {
                    s.modules
                        .entry(key(&x.name))
                        .or_default()
                        .push(x.id.clone());
                }
                SymbolKind::Port => {
                    if let Some(p) = &x.parent {
                        s.ports
                            .entry((p.clone(), key(&x.name)))
                            .or_default()
                            .push(x.id.clone());
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn name(&self, id: &SymbolId) -> &str {
        self.names.get(id).map_or("?", String::as_str)
    }

    fn path(&self, id: &SymbolId) -> &str {
        self.paths.get(id).map_or("?", RepoPath::as_str)
    }
}

/// A link decision: the target and its confidence, or why there is none.
type Link = Result<(SymbolId, Confidence), String>;

/// Runs all steps over the outputs of one commit.
pub(crate) fn link(outputs: &mut [FrontendOutput]) {
    let s = Symbols::collect(outputs);
    systems(outputs, &s);
    components(outputs, &s);
    hdl(outputs, &s);
    mentions(outputs, &s);
}

/// Steps 1 and 2: instances and end points in system files.
fn systems(outputs: &mut [FrontendOutput], s: &Symbols) {
    let qsys = lutshark_qsys::NAME;
    let mut kinds: BTreeMap<Location, (String, Link)> = BTreeMap::new();
    for o in outputs.iter_mut().filter(|o| o.frontend.name == qsys) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if r.kind != ReferenceKind::Instantiation {
                continue;
            }
            let name = name.clone();
            if is_path(&name) {
                // Quartus Pro: the system names the .ip file that defines
                // the instance, relative to itself.
                let link = match join(dir_of(&r.location.path), &name) {
                    None => Err("path leaves the repository".to_owned()),
                    Some(file) => match s.files.get(&file).map(Vec::as_slice) {
                        Some([one]) => Ok((one.clone(), Confidence::Resolved)),
                        Some(_) => Err(format!("{file} declares several components")),
                        None => Err(format!(
                            "{file} is not an indexed IP-XACT file of this commit"
                        )),
                    },
                };
                apply(r, &link, |id| {
                    format!("component {} of the file the system names", s.name(id))
                });
                kinds.insert(r.location.clone(), (name, link));
                continue;
            }
            let link = match s.components.get(&name).map(Vec::as_slice) {
                Some([one]) => Ok((one.clone(), Confidence::Heuristic)),
                Some(many) => Err(format!("{} components named {name} in the repository", many.len())),
                None => Err(
                    "not defined in the repository (Quartus IP library, or an IP search path outside the repository)"
                        .to_owned(),
                ),
            };
            apply(r, &link, |id| {
                format!(
                    "defined in {}; the only one in the repository (IP search paths are not evaluated)",
                    s.path(id)
                )
            });
            kinds.insert(r.location.clone(), (name, link));
        }
    }
    for o in outputs.iter_mut().filter(|o| o.frontend.name == qsys) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if !matches!(
                r.kind,
                ReferenceKind::PortConnection | ReferenceKind::Export
            ) {
                continue;
            }
            let Some((inst, iface)) = name.split_once('.') else {
                continue;
            };
            let at = (r.location.path.clone(), inst.to_owned());
            let Some([inst_at]) = s.instances.get(&at).map(Vec::as_slice) else {
                // The reference to the instance already says why.
                continue;
            };
            let link = match kinds.get(inst_at) {
                None => Err(format!("instance {inst} has no component type")),
                Some((kind, Err(_))) => Err(format!("component {kind} is not linked")),
                Some((kind, Ok((comp, conf)))) => {
                    match s
                        .interfaces
                        .get(&(comp.clone(), iface.to_owned()))
                        .map(Vec::as_slice)
                    {
                        Some([one]) => Ok((one.clone(), *conf)),
                        Some(many) => Err(format!("{} interfaces {iface} in {kind}", many.len())),
                        None => Err(format!("component {kind} has no interface {iface}")),
                    }
                }
            };
            let iface = iface.to_owned();
            apply(r, &link, |id| {
                format!("interface {iface} declared in {}", s.path(id))
            });
        }
    }
}

/// Steps 3 and 4: `_hw.tcl` top-level modules and interface ports.
fn components(outputs: &mut [FrontendOutput], s: &Symbols) {
    let tcl = lutshark_tcl::TclFrontend::new().info().name;
    let mut tops: BTreeMap<RepoPath, BTreeSet<(SymbolId, Confidence)>> = BTreeMap::new();
    for o in outputs.iter_mut().filter(|o| o.frontend.name == tcl) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if r.kind != ReferenceKind::Use
                || !r
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.starts_with(lutshark_tcl::HW_TOP_LEVEL_DETAIL))
            {
                continue;
            }
            let all = s.modules.get(&key(name)).map_or(&[][..], Vec::as_slice);
            let dir = dir_of(&r.location.path);
            let near: Vec<&SymbolId> = all
                .iter()
                .filter(|id| s.path(id).starts_with(dir))
                .collect();
            let link = match (near.as_slice(), all) {
                ([one], _) => Ok(((*one).clone(), Confidence::Resolved)),
                ([], [one]) => Ok((one.clone(), Confidence::Heuristic)),
                (_, []) => Err(format!("no module or entity named {name}")),
                (n, _) if n.len() > 1 => {
                    Err(format!("{} modules named {name} under {dir}", n.len()))
                }
                _ => Err(format!(
                    "{} modules named {name}, none under {dir}",
                    all.len()
                )),
            };
            apply(r, &link, |id| format!("declared in {}", s.path(id)));
            if let Ok(t) = link {
                tops.entry(r.location.path.clone()).or_default().insert(t);
            }
        }
    }
    for o in outputs.iter_mut().filter(|o| o.frontend.name == tcl) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if r.kind != ReferenceKind::PortConnection
                || !r
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.starts_with(lutshark_tcl::HW_PORT_DETAIL))
            {
                continue;
            }
            let modules: BTreeSet<&SymbolId> = tops
                .get(&r.location.path)
                .map(|t| t.iter().map(|(id, _)| id).collect())
                .unwrap_or_default();
            let link = match modules.into_iter().collect::<Vec<_>>().as_slice() {
                [] => Err("top-level module of the component not found".to_owned()),
                [m] => {
                    let conf = tops
                        .get(&r.location.path)
                        .and_then(|t| t.iter().filter(|(id, _)| id == *m).map(|(_, c)| *c).min())
                        .unwrap_or(Confidence::Heuristic);
                    match s.ports.get(&((*m).clone(), key(name))).map(Vec::as_slice) {
                        Some([one]) => Ok((one.clone(), conf)),
                        Some(many) => Err(format!("{} ports {name} in {}", many.len(), s.name(m))),
                        None => Err(format!("module {} has no port {name}", s.name(m))),
                    }
                }
                many => Err(format!(
                    "filesets name {} different top-level modules",
                    many.len()
                )),
            };
            apply(r, &link, |id| format!("port declared in {}", s.path(id)));
        }
    }
}

/// Steps 5 and 6: the generated system module and its ports in the HDL.
fn hdl(outputs: &mut [FrontendOutput], s: &Symbols) {
    // The lexical index and the semantic HDL frontends all leave an
    // instance of a generated system module unresolved.
    let hdl_frontend = |name: &str| {
        [
            lutshark_lexical::NAME,
            lutshark_hdl_verilog::NAME,
            lutshark_hdl_vhdl::NAME,
        ]
        .contains(&name)
    };
    let mut instantiated: BTreeMap<RepoPath, BTreeSet<SymbolId>> = BTreeMap::new();
    for o in outputs
        .iter_mut()
        .filter(|o| hdl_frontend(&o.frontend.name))
    {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if r.kind != ReferenceKind::Instantiation {
                continue;
            }
            if let Some([sys]) = s.systems.get(&key(name)).map(Vec::as_slice) {
                let link = Ok((sys.clone(), Confidence::Heuristic));
                // "no declaration found" is no longer true.
                r.detail = None;
                apply(r, &link, |id| {
                    format!(
                        "Platform Designer system in {}; its HDL is generated by Quartus",
                        s.path(id)
                    )
                });
                instantiated
                    .entry(r.location.path.clone())
                    .or_default()
                    .insert(sys.clone());
            }
        }
    }
    for o in outputs
        .iter_mut()
        .filter(|o| hdl_frontend(&o.frontend.name))
    {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            // A name the lexical index found no declaration for, or a port
            // of a module slang does not have (the generated system).
            let unknown_port = r
                .detail
                .as_deref()
                .is_some_and(|d| d == "no declaration found" || d.starts_with("port of module "));
            if r.kind != ReferenceKind::Use || !unknown_port {
                continue;
            }
            let Some(systems) = instantiated.get(&r.location.path) else {
                continue;
            };
            let n = key(name);
            // Longest export that is a prefix followed by '_', per system.
            let mut best: Vec<(usize, &SymbolId, &SymbolId, &str)> = Vec::new();
            for sys in systems {
                for (export, id) in s.exports.get(sys).map_or(&[][..], Vec::as_slice) {
                    let e = key(export);
                    if n.len() > e.len() + 1 && n.starts_with(&e) && n.as_bytes()[e.len()] == b'_' {
                        best.push((e.len(), sys, id, export));
                    }
                }
            }
            let Some(longest) = best.iter().map(|b| b.0).max() else {
                continue;
            };
            best.retain(|b| b.0 == longest);
            if let [(_, sys, id, export)] = best.as_slice() {
                let note = format!(
                    "signal of interface {export} exported by system {} (generated ports are named <export>_<signal>)",
                    s.name(sys)
                );
                r.target = ReferenceTarget::Symbol { id: (*id).clone() };
                r.confidence = Confidence::Heuristic;
                r.detail = Some(note);
            }
        }
    }
}

/// Step 7: other mentions of system and component names.
fn mentions(outputs: &mut [FrontendOutput], s: &Symbols) {
    let lexical = lutshark_lexical::NAME;
    for o in outputs.iter_mut().filter(|o| o.frontend.name == lexical) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            if r.kind != ReferenceKind::Use
                || r.detail.as_deref() != Some("no declaration found")
                || matches!(
                    lutshark_model::Language::from_path(&r.location.path),
                    Some(lutshark_model::Language::C | lutshark_model::Language::Cpp)
                )
            {
                continue;
            }
            if let Some([one]) = s.named.get(&key(name)).map(Vec::as_slice) {
                r.target = ReferenceTarget::Symbol { id: one.clone() };
                r.confidence = Confidence::Heuristic;
                r.detail = Some(format!(
                    "name of the Platform Designer system or component declared in {}",
                    s.path(one)
                ));
            }
        }
    }
}

/// Sets the target of an unresolved reference, or notes why it stays
/// unresolved.
fn apply(
    r: &mut lutshark_model::Reference,
    link: &Link,
    describe: impl FnOnce(&SymbolId) -> String,
) {
    match link {
        Ok((id, conf)) => {
            let note = describe(id);
            r.target = ReferenceTarget::Symbol { id: id.clone() };
            r.confidence = *conf;
            r.detail = Some(noted(r.detail.as_ref(), &note));
        }
        Err(why) => r.detail = Some(noted(r.detail.as_ref(), why)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lutshark_model::{CommitId, FrontendInput, Reference, SourceFile, Symbol};

    use super::*;

    /// The `nested_qsys` fixture through the frontends of this build, as
    /// `index_commit` runs them, then linked.
    fn nested() -> Vec<FrontendOutput> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/quartus/nested_qsys");
        let files: Vec<SourceFile> = [
            "top_sys.qsys",
            "periph_sub.qsys",
            "nested_top.v",
            "nested_top.qsf",
            "ip/led_ctrl/led_ctrl_hw.tcl",
            "ip/led_ctrl/led_ctrl.v",
            "scripts/make_top_sys.tcl",
        ]
        .iter()
        .map(|r| SourceFile {
            path: RepoPath::new(format!("nested_qsys/{r}")).unwrap(),
            content: std::fs::read(root.join(r)).unwrap(),
        })
        .collect();
        let commit = CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap();
        let mut taken = vec![false; files.len()];
        let mut outputs = Vec::new();
        for fe in crate::default_frontends() {
            let mut mine = Vec::new();
            for (i, f) in files.iter().enumerate() {
                if !taken[i] && fe.accepts(&f.path) {
                    taken[i] = true;
                    mine.push(f.clone());
                }
            }
            if !mine.is_empty() {
                let input = FrontendInput {
                    projects: Vec::new(),
                    commit: commit.clone(),
                    files: mine,
                };
                let out = fe.index(&input).unwrap();
                assert_eq!(out.validate(&input), vec![]);
                outputs.push(out);
            }
        }
        link(&mut outputs);
        outputs
    }

    fn refs<'a>(
        outputs: &'a [FrontendOutput],
        file: &str,
        kind: ReferenceKind,
        written: &str,
    ) -> Vec<&'a Reference> {
        // The text of the line is not at hand; match on what was written
        // via the detail or the unresolved name instead.
        outputs
            .iter()
            .flat_map(|o| &o.references)
            .filter(|r| r.location.path.as_str().ends_with(file) && r.kind == kind)
            .filter(|r| {
                r.detail.as_deref().is_some_and(|d| d.contains(written))
                    || matches!(&r.target, ReferenceTarget::Unresolved { name } if name == written)
            })
            .collect()
    }

    fn target<'a>(outputs: &'a [FrontendOutput], r: &Reference) -> Option<&'a Symbol> {
        let ReferenceTarget::Symbol { id } = &r.target else {
            return None;
        };
        outputs
            .iter()
            .flat_map(|o| &o.symbols)
            .find(|s| &s.id == id)
    }

    fn one<'a>(
        outputs: &'a [FrontendOutput],
        file: &str,
        kind: ReferenceKind,
        written: &str,
    ) -> (&'a Reference, Option<&'a Symbol>) {
        let found = refs(outputs, file, kind, written);
        assert_eq!(found.len(), 1, "{file} {kind:?} {written}: {found:#?}");
        (found[0], target(outputs, found[0]))
    }

    fn at(s: Option<&Symbol>) -> (String, SymbolKind, String) {
        let s = s.expect("linked");
        (s.name.clone(), s.kind, s.location.path.to_string())
    }

    #[test]
    fn paths_are_joined_inside_the_repository_only() {
        assert_eq!(join("a/b/", "ip/x.ip").as_deref(), Some("a/b/ip/x.ip"));
        assert_eq!(join("a/b/", "../c/./x.ip").as_deref(), Some("a/c/x.ip"));
        assert_eq!(join("", "ip\\x.ip").as_deref(), Some("ip/x.ip"));
        assert_eq!(join("a/", "../../x.ip"), None);
        assert_eq!(join("a/", "/etc/x.ip"), None);
        assert_eq!(join("a/", "C:/x.ip"), None);
        assert!(is_path("ip/x.ip") && is_path("X.IP") && !is_path("altera_avalon_pio"));
    }

    #[test]
    fn pro_instances_link_to_the_ip_file_the_system_names() {
        let commit = CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap();
        let input = FrontendInput { projects: Vec::new(),
            commit,
            files: vec![
                SourceFile {
                    path: RepoPath::new("hw/sys.qsys").unwrap(),
                    content: b"<system name=\"sys\">\n<interface name=\"m\" internal=\"b.s0\"/>\n\
                        <module name=\"b\" kind=\"altera_generic_component\">\n\
                        <parameter name=\"logicalView\">ip/sys/sys_b.ip</parameter></module>\n\
                        <module name=\"c\" kind=\"altera_generic_component\">\n\
                        <parameter name=\"logicalView\">ip/sys/missing.ip</parameter></module></system>"
                        .to_vec(),
                },
                SourceFile {
                    path: RepoPath::new("hw/ip/sys/sys_b.ip").unwrap(),
                    content: b"<ipxact:component xmlns:ipxact=\"x\"><ipxact:name>sys_b</ipxact:name>\
                        <ipxact:busInterfaces><ipxact:busInterface><ipxact:name>s0</ipxact:name>\
                        </ipxact:busInterface></ipxact:busInterfaces></ipxact:component>"
                        .to_vec(),
                },
            ],
        };
        let mut o = vec![lutshark_qsys::QsysFrontend::new().index(&input).unwrap()];
        link(&mut o);
        let (r, t) = one(
            &o,
            "sys.qsys",
            ReferenceKind::Instantiation,
            "instance b of",
        );
        assert_eq!(r.confidence, Confidence::Resolved);
        assert_eq!(
            at(t),
            (
                "sys_b".into(),
                SymbolKind::QsysComponent,
                "hw/ip/sys/sys_b.ip".into()
            )
        );
        let (r, t) = one(&o, "sys.qsys", ReferenceKind::Export, "b.s0 exported as m");
        assert_eq!(r.confidence, Confidence::Resolved);
        assert_eq!(at(t).2, "hw/ip/sys/sys_b.ip");
        let (r, t) = one(
            &o,
            "sys.qsys",
            ReferenceKind::Instantiation,
            "instance c of",
        );
        assert!(t.is_none());
        assert!(
            r.detail
                .as_deref()
                .unwrap()
                .contains("hw/ip/sys/missing.ip is not an indexed")
        );
    }

    #[test]
    fn instances_link_to_hw_tcl_components_and_nested_systems() {
        let o = nested();
        let (r, t) = one(
            &o,
            "top_sys.qsys",
            ReferenceKind::Instantiation,
            "instance led_ctrl_0 of",
        );
        assert_eq!(r.confidence, Confidence::Heuristic);
        assert_eq!(
            at(t),
            (
                "led_ctrl".into(),
                SymbolKind::QsysComponent,
                "nested_qsys/ip/led_ctrl/led_ctrl_hw.tcl".into()
            )
        );
        let (_, t) = one(
            &o,
            "top_sys.qsys",
            ReferenceKind::Instantiation,
            "instance sub_b of",
        );
        assert_eq!(
            at(t),
            (
                "periph_sub".into(),
                SymbolKind::QsysSystem,
                "nested_qsys/periph_sub.qsys".into()
            )
        );
        // Quartus library IP is not in the repository: reported, not hidden.
        let (r, t) = one(
            &o,
            "top_sys.qsys",
            ReferenceKind::Instantiation,
            "instance clk_0 of",
        );
        assert!(t.is_none());
        assert_eq!(r.confidence, Confidence::Unresolved);
        assert!(
            r.detail
                .as_deref()
                .unwrap()
                .contains("not defined in the repository")
        );
    }

    #[test]
    fn end_points_and_exports_link_to_component_interfaces() {
        let o = nested();
        let (r, t) = one(
            &o,
            "top_sys.qsys",
            ReferenceKind::Export,
            "led_ctrl_0.leds exported as leds",
        );
        assert_eq!(r.confidence, Confidence::Heuristic);
        assert_eq!(
            at(t),
            (
                "leds".into(),
                SymbolKind::QsysInterface,
                "nested_qsys/ip/led_ctrl/led_ctrl_hw.tcl".into()
            )
        );
        // Both end points of a connection share its detail; pick the end.
        let found: Vec<_> = refs(
            &o,
            "top_sys.qsys",
            ReferenceKind::PortConnection,
            "\u{2192} sub_a.s0",
        )
        .into_iter()
        .filter(|r| target(&o, r).is_some_and(|s| s.name == "s0"))
        .collect();
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            at(target(&o, found[0])),
            (
                "s0".into(),
                SymbolKind::QsysInterface,
                "nested_qsys/periph_sub.qsys".into()
            )
        );
        assert!(
            found[0]
                .detail
                .as_deref()
                .unwrap()
                .contains("base address 0x0000")
        );
    }

    #[test]
    fn hw_tcl_interface_ports_link_to_the_hdl_port() {
        let o = nested();
        let (r, t) = one(
            &o,
            "led_ctrl_hw.tcl",
            ReferenceKind::PortConnection,
            "coe_leds",
        );
        assert_eq!(r.confidence, Confidence::Resolved);
        assert_eq!(
            at(t),
            (
                "coe_leds".into(),
                SymbolKind::Port,
                "nested_qsys/ip/led_ctrl/led_ctrl.v".into()
            )
        );
        let (r, t) = one(
            &o,
            "led_ctrl_hw.tcl",
            ReferenceKind::Use,
            "of fileset QUARTUS_SYNTH",
        );
        assert_eq!(r.confidence, Confidence::Resolved);
        assert_eq!(
            at(t),
            (
                "led_ctrl".into(),
                SymbolKind::Module,
                "nested_qsys/ip/led_ctrl/led_ctrl.v".into()
            )
        );
        // Every interface port names its interface in the same file.
        let (r, t) = one(
            &o,
            "led_ctrl_hw.tcl",
            ReferenceKind::Use,
            "add_interface_port leds coe_leds",
        );
        assert_eq!(r.confidence, Confidence::Exact);
        assert_eq!(at(t).1, SymbolKind::QsysInterface);
    }

    #[test]
    fn scripts_naming_a_system_link_to_it() {
        let o = nested();
        let found: Vec<_> = o
            .iter()
            .flat_map(|x| &x.references)
            .filter(|r| r.location.path.as_str().ends_with("make_top_sys.tcl"))
            .filter(|r| target(&o, r).is_some_and(|s| s.kind == SymbolKind::QsysSystem))
            .collect();
        let names: BTreeSet<&str> = found
            .iter()
            .filter_map(|r| target(&o, r))
            .map(|s| s.name.as_str())
            .collect();
        assert!(names.contains("top_sys"), "{names:?}");
        assert!(found.iter().all(|r| r.confidence == Confidence::Heuristic));
    }

    #[test]
    fn the_hdl_top_reaches_the_system_and_its_exports() {
        let o = nested();
        let (r, t) = one(&o, "nested_top.v", ReferenceKind::Instantiation, "top_sys");
        assert_eq!(r.confidence, Confidence::Heuristic);
        assert_eq!(
            at(t),
            (
                "top_sys".into(),
                SymbolKind::QsysSystem,
                "nested_qsys/top_sys.qsys".into()
            )
        );
        for (signal, export) in [
            ("leds_export", "leds"),
            ("clk_clk", "clk"),
            ("reset_reset_n", "reset"),
            ("sub_a_gpio_export", "sub_a_gpio"),
        ] {
            let found: Vec<_> = o
                .iter()
                .flat_map(|x| &x.references)
                .filter(|r| r.location.path.as_str().ends_with("nested_top.v"))
                .filter(|r| {
                    r.detail
                        .as_deref()
                        .is_some_and(|d| d.contains("exported by system top_sys"))
                })
                .filter(|r| target(&o, r).is_some_and(|s| s.name == export))
                .collect();
            assert_eq!(found.len(), 1, "{signal}");
            assert_eq!(found[0].confidence, Confidence::Heuristic);
        }
    }
}
