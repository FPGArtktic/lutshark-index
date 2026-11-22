// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! One analysis run: the VHDL files of a commit, analysed together with
//! the standard libraries, converted into symbols, references and
//! coverage.
//!
//! * Every repository file goes into library `work`; designs that map
//!   files into other libraries get unresolved references for those
//!   library names (reported, not guessed).
//! * A declaration in a repository file becomes a symbol; a use of it a
//!   `resolved` reference. Uses of declarations in the standard libraries
//!   (`std_logic`, `rising_edge`) are not listed: they are not part of the
//!   design under evaluation.
//! * A component instance is linked to the entity of the same name in
//!   `work` (VHDL default binding), or left unresolved so that a module of
//!   another language can be linked by name later.
//! * A file with analysis errors is `partial`, with the first error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lutshark_model::{
    Confidence, CoverageStatus, FrontendError, FrontendInfo, FrontendInput, FrontendOutput,
    Language, Location, Position, Provenance, Reference, ReferenceKind, ReferenceTarget, RepoPath,
    Symbol, SymbolId, SymbolKind,
};
use vhdl_lang::ast::{InterfaceType, ObjectClass};
use vhdl_lang::{
    AnyEntKind, Concurrent, Config, Design, EntRef, EntityId, NullDiagnostics, NullMessages,
    Overloaded, Project, Severity, SeverityMap, Source, SrcPos, VHDLParser, VHDLStandard,
};

use crate::roles::{self, Pos, Roles, key};

/// Library mapping of the shipped standard libraries.
const LIBRARIES: &str =
    "[libraries]\nstd.files = ['std/*.vhd']\nieee.files = ['ieee2008/*.vhdl']\n";

/// Prefix of the in-memory paths of repository files; absolute, so that it
/// never meets the library directory.
const ROOT: &str = "/lutshark-repo/";

struct File {
    path: RepoPath,
    source: Source,
    lines: Vec<String>,
}

pub(crate) fn run(
    libraries: &Path,
    input: &FrontendInput,
    info: FrontendInfo,
) -> Result<FrontendOutput, FrontendError> {
    let prov = info.provenance(&input.commit);
    let mut out = FrontendOutput::empty(info, input.commit.clone());
    let config = Config::from_str(LIBRARIES, libraries).map_err(FrontendError::Backend)?;
    let mut project = Project::from_config(config, &mut NullMessages);

    let mut files = Vec::new();
    for f in &input.files {
        if Language::from_path(&f.path) != Some(Language::Vhdl) {
            out.coverage.record(
                f.path.clone(),
                Language::from_path(&f.path),
                CoverageStatus::Skipped {
                    reason: "not a VHDL file".to_owned(),
                },
            );
            continue;
        }
        if is_binary(&f.content) {
            out.coverage.record(
                f.path.clone(),
                Some(Language::Vhdl),
                CoverageStatus::Skipped {
                    reason: "binary or encrypted content (for example encrypted IP), not analysed"
                        .to_owned(),
                },
            );
            continue;
        }
        let text = String::from_utf8_lossy(&f.content).into_owned();
        let source = Source::inline(Path::new(&format!("{ROOT}{}", f.path)), &text);
        project.update_source(&source);
        files.push(File {
            path: f.path.clone(),
            source,
            lines: text.lines().map(str::to_owned).collect(),
        });
    }
    let index: HashMap<PathBuf, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.source.file_name().to_path_buf(), i))
        .collect();
    let file_of = |pos: &SrcPos| index.get(pos.source.file_name()).copied();

    let diagnostics = project.analyse();
    let severities = SeverityMap::default();
    let mut errors: Vec<Vec<(Pos, String)>> = vec![Vec::new(); files.len()];
    for d in &diagnostics {
        if severities[d.code] == Some(Severity::Error)
            && let Some(i) = file_of(&d.pos)
        {
            errors[i].push((key(d.pos.start()), d.message.clone()));
        }
    }
    for list in &mut errors {
        list.sort();
    }

    let parser = VHDLParser::new(VHDLStandard::default());
    let roles: Vec<Roles> = files
        .iter()
        .map(|f| roles::collect(&parser.parse_design_source(&f.source, &mut NullDiagnostics)))
        .collect();
    let found: Vec<Vec<(SrcPos, EntRef<'_>)>> = files
        .iter()
        .map(|f| project.find_all_entity_references(&f.source))
        .collect();

    let ids = symbols(&files, &found, &prov, &mut out)?;
    let entities = entities_by_name(&out.symbols);
    let ctx = Ctx {
        files: &files,
        roles: &roles,
        found: &found,
        ids: &ids,
        entities: &entities,
        prov: &prov,
    };
    for fi in 0..files.len() {
        ctx.references(fi, &mut out)?;
    }
    unresolved(&project, &files, &errors, &file_of, &prov, &mut out)?;

    for (fi, f) in files.iter().enumerate() {
        let status = match errors[fi].first() {
            None => CoverageStatus::Indexed,
            Some(((line, _), msg)) => CoverageStatus::Partial {
                reason: format!(
                    "{} VHDL analysis error{}, the first at line {}: {msg}",
                    errors[fi].len(),
                    if errors[fi].len() == 1 { "" } else { "s" },
                    line + 1
                ),
            },
        };
        out.coverage
            .record(f.path.clone(), Some(Language::Vhdl), status);
    }
    // vhdl_lang analyses in parallel; the output must not depend on it.
    let at = |l: &Location| (l.path.to_string(), l.start.line(), l.start.column());
    out.symbols
        .sort_by(|a, b| (at(&a.location), &a.id).cmp(&(at(&b.location), &b.id)));
    out.references
        .sort_by_cached_key(|r| (at(&r.location), format!("{:?}", r.target)));
    Ok(out)
}

/// Whether `bytes` look like binary data rather than VHDL text: a NUL
/// byte, or more than 1 % control characters other than tab, line feed,
/// form feed and carriage return in the first 8000 bytes. Latin-1 text
/// passes; encrypted IP does not.
fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8000)];
    let control = head
        .iter()
        .filter(|b| matches!(**b, 0..=8 | 11 | 14..=31 | 127))
        .count();
    head.contains(&0) || control * 100 > head.len()
}

/// What kind of symbol a declaration becomes, if it is indexed.
// The closure calls a method of a type vhdl_lang does not export, so the
// method path clippy suggests cannot be written here.
#[allow(clippy::redundant_closure_for_method_calls)]
fn symbol_kind(ent: EntRef<'_>) -> Option<SymbolKind> {
    let in_component = ent
        .parent
        .is_some_and(|p| matches!(p.kind(), AnyEntKind::Component(_)));
    match ent.kind() {
        AnyEntKind::Design(Design::Entity(..)) => Some(SymbolKind::Entity),
        AnyEntKind::Design(Design::Architecture(..)) => Some(SymbolKind::Architecture),
        AnyEntKind::Design(
            Design::Package(..) | Design::UninstPackage(..) | Design::PackageInstance(..),
        ) => Some(SymbolKind::Package),
        AnyEntKind::Object(o) => match o.iface.as_ref().map(|i| i.typ()) {
            // Component ports and generics repeat those of the entity.
            _ if in_component => None,
            Some(InterfaceType::Port) => Some(SymbolKind::Port),
            Some(InterfaceType::Generic) => Some(SymbolKind::Parameter),
            Some(InterfaceType::Parameter) => None,
            None => Some(match o.class {
                ObjectClass::Signal => SymbolKind::Net,
                ObjectClass::Constant => SymbolKind::Parameter,
                ObjectClass::Variable | ObjectClass::SharedVariable => SymbolKind::Variable,
            }),
        },
        AnyEntKind::Type(_) => Some(SymbolKind::Type),
        AnyEntKind::Overloaded(
            Overloaded::Subprogram(_)
            | Overloaded::SubprogramDecl(_)
            | Overloaded::UninstSubprogram(..)
            | Overloaded::UninstSubprogramDecl(..),
        ) => Some(SymbolKind::Function),
        // State names of enumeration types, like C enumerators.
        AnyEntKind::Overloaded(Overloaded::EnumLiteral(_)) => Some(SymbolKind::Parameter),
        AnyEntKind::Concurrent(Some(Concurrent::Instance), _) => Some(SymbolKind::Instance),
        _ => None,
    }
}

fn tag(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Entity => "entity",
        SymbolKind::Architecture => "architecture",
        SymbolKind::Package => "package",
        SymbolKind::Port => "port",
        SymbolKind::Net => "signal",
        SymbolKind::Variable => "variable",
        SymbolKind::Type => "type",
        SymbolKind::Function => "subprogram",
        SymbolKind::Instance => "instance",
        _ => "parameter",
    }
}

/// 1-based position of a `vhdl_lang` position. Columns are UTF-16 code
/// units there; VHDL sources are ASCII or Latin-1 in practice, where both
/// agree.
fn position(pos: &SrcPos) -> Result<Position, FrontendError> {
    let p = pos.start();
    Position::new(p.line + 1, p.character + 1).map_err(|e| FrontendError::Backend(e.to_string()))
}

/// The source text of a single-line position, as written.
fn text_at(lines: &[String], pos: &SrcPos) -> Option<String> {
    let (s, e) = (pos.start(), pos.end());
    if s.line != e.line {
        return None;
    }
    let line = lines.get(usize::try_from(s.line).ok()?)?;
    let units: Vec<u16> = line.encode_utf16().collect();
    let slice =
        units.get(usize::try_from(s.character).ok()?..usize::try_from(e.character).ok()?)?;
    let text = String::from_utf16_lossy(slice);
    (!text.is_empty()).then_some(text)
}

/// Symbols of the declarations in repository files; returns the symbol id
/// of every indexed declaration.
fn symbols(
    files: &[File],
    found: &[Vec<(SrcPos, EntRef<'_>)>],
    prov: &Provenance,
    out: &mut FrontendOutput,
) -> Result<HashMap<EntityId, SymbolId>, FrontendError> {
    let mut ids = HashMap::new();
    let mut decls = Vec::new();
    for (fi, list) in found.iter().enumerate() {
        for (pos, ent) in list {
            if ent.decl_pos() != Some(pos) || ids.contains_key(&ent.id()) {
                continue;
            }
            let Some(kind) = symbol_kind(ent) else {
                continue;
            };
            let file = &files[fi];
            let name = text_at(&file.lines, pos).unwrap_or_else(|| ent.designator().to_string());
            let at = position(pos)?;
            let id = SymbolId::new(format!(
                "vhdl:{}:{}:{}:{}:{name}",
                tag(kind),
                file.path,
                at.line(),
                at.column()
            ))
            .map_err(|e| FrontendError::Backend(e.to_string()))?;
            ids.insert(ent.id(), id.clone());
            decls.push((*ent, kind, name, Location::new(file.path.clone(), at), id));
        }
    }
    for (ent, kind, name, location, id) in decls {
        let mut parent = None;
        let mut up = ent.parent;
        while let Some(p) = up {
            if let Some(pid) = ids.get(&p.id()) {
                parent = Some(pid.clone());
                break;
            }
            up = p.parent;
        }
        out.symbols.push(Symbol {
            id,
            name,
            kind,
            language: Language::Vhdl,
            location,
            parent,
            provenance: prov.clone(),
        });
    }
    Ok(ids)
}

/// Entities by lowercase name, for default binding of components.
fn entities_by_name(symbols: &[Symbol]) -> HashMap<String, Vec<SymbolId>> {
    let mut map: HashMap<String, Vec<SymbolId>> = HashMap::new();
    for s in symbols.iter().filter(|s| s.kind == SymbolKind::Entity) {
        map.entry(s.name.to_ascii_lowercase())
            .or_default()
            .push(s.id.clone());
    }
    map
}

struct Ctx<'a, 'p> {
    files: &'a [File],
    roles: &'a [Roles],
    found: &'a [Vec<(SrcPos, EntRef<'p>)>],
    ids: &'a HashMap<EntityId, SymbolId>,
    entities: &'a HashMap<String, Vec<SymbolId>>,
    prov: &'a Provenance,
}

impl Ctx<'_, '_> {
    fn references(&self, fi: usize, out: &mut FrontendOutput) -> Result<(), FrontendError> {
        let (file, roles) = (&self.files[fi], &self.roles[fi]);
        let by_pos: HashMap<Pos, EntRef<'_>> = self.found[fi]
            .iter()
            .map(|(p, e)| (key(p.start()), *e))
            .collect();
        for (pos, ent) in &self.found[fi] {
            if ent.decl_pos() == Some(pos) {
                continue;
            }
            let at = key(pos.start());
            // Formals name the port of the instantiated unit; their mode
            // classifies the actual instead.
            if roles.actuals.values().any(|a| a.formal == Some(at)) {
                continue;
            }
            if let AnyEntKind::Component(_) = ent.kind() {
                if roles.in_unit_name(at) {
                    out.references.push(self.component(file, pos, ent)?);
                }
                continue;
            }
            let Some(id) = self.ids.get(&ent.id()) else {
                continue;
            };
            let (kind, detail) = Self::classify(roles, &by_pos, at, ent);
            out.references.push(Reference {
                kind,
                location: Location::new(file.path.clone(), position(pos)?),
                target: ReferenceTarget::Symbol { id: id.clone() },
                confidence: Confidence::Resolved,
                detail,
                provenance: self.prov.clone(),
            });
        }
        Ok(())
    }

    /// Kind and detail of a resolved use at `at`.
    fn classify(
        roles: &Roles,
        by_pos: &HashMap<Pos, EntRef<'_>>,
        at: Pos,
        ent: EntRef<'_>,
    ) -> (ReferenceKind, Option<String>) {
        if let AnyEntKind::Design(Design::Entity(..)) = ent.kind()
            && roles.in_unit_name(at)
        {
            return (ReferenceKind::Instantiation, None);
        }
        if !matches!(ent.kind(), AnyEntKind::Object(_)) {
            return (ReferenceKind::Use, None);
        }
        if roles.targets.contains(&at) {
            return (ReferenceKind::Drive, Some("assignment target".to_owned()));
        }
        if let Some(actual) = roles.actuals.get(&at) {
            let port = actual.formal.and_then(|f| by_pos.get(&f));
            let mode = port.and_then(|p| match p.kind() {
                AnyEntKind::Object(o) => o.iface.as_ref().map(|i| i.mode().to_string()),
                _ => None,
            });
            let of = actual
                .instance
                .as_deref()
                .map_or(String::new(), |l| format!(" of {l}"));
            let port_name = port.map_or_else(
                || "a port".to_owned(),
                |p| format!("port {}", p.designator()),
            );
            return match mode.as_deref() {
                Some("out" | "buffer") => (
                    ReferenceKind::Drive,
                    Some(format!("driven by output {port_name}{of}")),
                ),
                Some("in") => (
                    ReferenceKind::Read,
                    Some(format!("read by input {port_name}{of}")),
                ),
                Some(m) => (
                    ReferenceKind::PortConnection,
                    Some(format!("connected to {m} {port_name}{of}")),
                ),
                None => (
                    ReferenceKind::PortConnection,
                    Some(format!("connected to {port_name}{of} (positional)")),
                ),
            };
        }
        (ReferenceKind::Read, None)
    }

    /// A component instance: linked to the entity of the same name in
    /// `work` (default binding), else unresolved by name.
    fn component(
        &self,
        file: &File,
        pos: &SrcPos,
        comp: EntRef<'_>,
    ) -> Result<Reference, FrontendError> {
        let name = comp.designator().to_string();
        let (target, confidence, detail) = match self
            .entities
            .get(&name.to_ascii_lowercase())
            .map(Vec::as_slice)
        {
            Some([one]) => (
                ReferenceTarget::Symbol { id: one.clone() },
                Confidence::Resolved,
                format!("component {name}, bound by default to the entity of that name"),
            ),
            Some(many) => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                format!(
                    "component {name}: {} entities of that name, binding not determined",
                    many.len()
                ),
            ),
            None => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                format!("component {name}: no VHDL entity of that name"),
            ),
        };
        Ok(Reference {
            kind: ReferenceKind::Instantiation,
            location: Location::new(file.path.clone(), position(pos)?),
            target,
            confidence,
            detail: Some(detail),
            provenance: self.prov.clone(),
        })
    }
}

/// Names `vhdl_lang` could not resolve in repository files, with the
/// analyser's message where it gave one.
fn unresolved(
    project: &Project,
    files: &[File],
    errors: &[Vec<(Pos, String)>],
    file_of: &dyn Fn(&SrcPos) -> Option<usize>,
    prov: &Provenance,
    out: &mut FrontendOutput,
) -> Result<(), FrontendError> {
    let (_, positions) = project.find_all_unresolved();
    for pos in positions {
        let Some(fi) = file_of(&pos) else {
            continue;
        };
        let file = &files[fi];
        let Some(name) = text_at(&file.lines, &pos) else {
            continue;
        };
        let at = key(pos.start());
        let detail = errors[fi].iter().find(|(p, _)| *p == at).map_or_else(
            || "not resolved by the VHDL analysis".to_owned(),
            |(_, m)| m.clone(),
        );
        out.references.push(Reference {
            kind: ReferenceKind::Use,
            location: Location::new(file.path.clone(), position(&pos)?),
            target: ReferenceTarget::Unresolved { name },
            confidence: Confidence::Unresolved,
            detail: Some(detail),
            provenance: prov.clone(),
        });
    }
    Ok(())
}
