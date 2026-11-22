// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! One analysis run: the VHDL files of a commit, analysed together with
//! the standard libraries, converted into symbols, references and
//! coverage.
//!
//! * Each Quartus project is analysed with its files in their libraries;
//!   the files no project lists are analysed together, in the libraries
//!   the projects agree on or in `work` (ADR-0014). Library names nothing
//!   maps get unresolved references (reported, not guessed).
//! * Copies of one primary unit in different board directories are
//!   analysed apart ([`crate::split`]); uses of a unit still declared more
//!   than once in its library are unresolved.
//! * A declaration in a repository file becomes a symbol; a use of it a
//!   `resolved` reference. Uses of declarations in the standard libraries
//!   (`std_logic`, `rising_edge`) are not listed: they are not part of the
//!   design under evaluation.
//! * A component instance is linked to the entity of the same name in
//!   `work` (VHDL default binding), or left unresolved so that a module of
//!   another language can be linked by name later.
//! * A file with analysis errors is `partial`, with the first error.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lutshark_model::{
    Confidence, CoverageStatus, FrontendError, FrontendInfo, FrontendInput, FrontendOutput,
    Language, Location, Position, Provenance, Reference, ReferenceKind, ReferenceTarget, RepoPath,
    Symbol, SymbolId, SymbolKind,
};
use vhdl_lang::ast::{AnyDesignUnit, AnyPrimaryUnit, DesignFile, InterfaceType, ObjectClass};
use vhdl_lang::{
    AnyEntKind, Concurrent, Config, Design, EntRef, EntityId, NullDiagnostics, NullMessages,
    Overloaded, Project, Severity, SeverityMap, Source, SrcPos, VHDLParser, VHDLStandard,
};

use crate::roles::{self, Pos, Roles, key};
use crate::split;

/// Library mapping of the shipped standard libraries.
const LIBRARIES: &str =
    "[libraries]\nstd.files = ['std/*.vhd']\nieee.files = ['ieee2008/*.vhdl']\n";

/// Library of a project's files that name none (Quartus: `work`).
const DEFAULT_LIBRARY: &str = "lutshark_work";

/// Prefix of the in-memory paths of repository files; absolute, so that it
/// never meets the library directory.
const ROOT: &str = "/lutshark-repo/";

struct File {
    path: RepoPath,
    /// Library the file is analysed in (lowercase).
    library: String,
    source: Source,
    lines: Vec<String>,
}

/// The files of one analysis, with their libraries.
type Members<'a> = Vec<(&'a lutshark_model::SourceFile, Option<String>)>;

/// What one analysed group of files produced.
struct GroupFacts {
    /// Which build this is, for references that differ between builds.
    build: String,
    out: FrontendOutput,
    /// Analysis errors per repository path: position and message.
    errors: Vec<(RepoPath, Pos, String)>,
}

/// A temporary directory removed on drop.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs started by this process, for unique temporary directory names.
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn temp_dir() -> Result<TempDir, FrontendError> {
    use std::os::unix::fs::DirBuilderExt as _;
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lutshark-vhdl-{}-{n}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| FrontendError::Backend(format!("cannot create {}: {e}", dir.display())))?;
    Ok(TempDir(dir))
}

/// A TOML basic string.
fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(crate) fn run(
    libraries: &Path,
    input: &FrontendInput,
    info: &FrontendInfo,
) -> Result<FrontendOutput, FrontendError> {
    let prov = info.provenance(&input.commit);
    let mut out = FrontendOutput::empty(info.clone(), input.commit.clone());
    let mut vhdl: Vec<&lutshark_model::SourceFile> = Vec::new();
    for f in &input.files {
        if Language::from_path(&f.path) != Some(Language::Vhdl) {
            out.coverage.record(
                f.path.clone(),
                Language::from_path(&f.path),
                CoverageStatus::Skipped {
                    reason: "not a VHDL file".to_owned(),
                },
            );
        } else if is_binary(&f.content) {
            out.coverage.record(
                f.path.clone(),
                Some(Language::Vhdl),
                CoverageStatus::Skipped {
                    reason: "binary or encrypted content (for example encrypted IP), not analysed"
                        .to_owned(),
                },
            );
        } else {
            vhdl.push(f);
        }
    }

    // One analysis per Quartus project, with its libraries (ADR-0014);
    // the files no project lists together, in library work.
    let mut groups: Vec<(String, Members<'_>)> = Vec::new();
    let mut covered = std::collections::BTreeSet::new();
    for p in &input.projects {
        let mine: Vec<_> = p
            .sources
            .iter()
            .filter_map(|s| {
                let f = vhdl.iter().find(|f| f.path == s.path)?;
                Some((*f, s.library.clone()))
            })
            .collect();
        if !mine.is_empty() {
            covered.extend(mine.iter().map(|(f, _)| f.path.clone()));
            groups.push((p.origin.to_string(), mine));
        }
    }
    let rest: Vec<&lutshark_model::SourceFile> = vhdl
        .iter()
        .filter(|f| !covered.contains(&f.path))
        .copied()
        .collect();

    let mut facts = Vec::new();
    for (build, g) in &groups {
        let mut f = analyse_on_disk(libraries, g, info, input, &prov)?;
        f.build.clone_from(build);
        facts.push(f);
    }
    if !rest.is_empty() {
        // The repository says which library a file belongs to through its
        // projects (-library). Files outside every project (boards of other
        // toolchains) use those libraries too, so the files the projects
        // place in a library are analysed with them, in that library.
        let known = libraries_of(&input.projects);
        let mut group: Vec<(&lutshark_model::SourceFile, Option<String>)> = rest
            .iter()
            .map(|f| (*f, known.get(&f.path).cloned()))
            .collect();
        for f in &vhdl {
            if let Some(lib) = known.get(&f.path)
                && !group.iter().any(|(g, _)| g.path == f.path)
            {
                group.push((*f, Some(lib.clone())));
            }
        }
        // Copies of one unit in board directories are analysed apart.
        let in_memory = known.is_empty();
        let units = group
            .iter()
            .map(|(f, lib)| {
                let lib = if in_memory {
                    "work".to_owned()
                } else {
                    library_name(lib.as_deref())
                };
                (f.path.to_string(), (lib, primary_units_of(f)))
            })
            .collect();
        let plans = split::plans(&units);
        let whole = plans.len() == 1;
        for plan in plans {
            let members: Vec<_> = group
                .iter()
                .filter(|(f, _)| plan.members.contains(f.path.as_str()))
                .cloned()
                .collect();
            let mut g = if in_memory {
                let files: Vec<_> = members.iter().map(|(f, _)| *f).collect();
                analyse_in_memory(libraries, &files, info, input, &prov)?
            } else {
                analyse_on_disk(libraries, &members, info, input, &prov)?
            };
            g.build = match &plan.root {
                Some(root) => format!("the files under {root}/ outside every build"),
                None => "the files outside every build".to_owned(),
            };
            facts.push(if whole { g } else { owned_only(g, &plan.owned) });
        }
    }
    merge(&mut out, facts, &vhdl);
    Ok(out)
}

/// The results of a split analysis for the files it owns.
fn owned_only(mut g: GroupFacts, owned: &std::collections::BTreeSet<String>) -> GroupFacts {
    let mine = |p: &RepoPath| owned.contains(p.as_str());
    g.out.symbols.retain(|s| mine(&s.location.path));
    g.out.references.retain(|r| mine(&r.location.path));
    g.errors.retain(|(p, _, _)| mine(p));
    g
}

/// The library a file is analysed in on disk: its `-library`, or
/// [`DEFAULT_LIBRARY`] for none or `work`.
fn library_name(library: Option<&str>) -> String {
    library
        .filter(|l| !l.eq_ignore_ascii_case("work"))
        .unwrap_or(DEFAULT_LIBRARY)
        .to_ascii_lowercase()
}

/// Lowercase names of the primary units (entities, packages,
/// configurations, contexts) a file declares.
fn primary_units_of(f: &lutshark_model::SourceFile) -> Vec<String> {
    let text = String::from_utf8_lossy(&f.content);
    let source = Source::inline(Path::new(&format!("{ROOT}{}", f.path)), &text);
    let parsed =
        VHDLParser::new(VHDLStandard::default()).parse_design_source(&source, &mut NullDiagnostics);
    primary_units(&parsed)
}

fn primary_units(file: &DesignFile) -> Vec<String> {
    file.design_units
        .iter()
        .filter_map(|(_, unit)| match unit {
            AnyDesignUnit::Primary(p) => Some(match p {
                AnyPrimaryUnit::Entity(u) => &u.ident.tree.item,
                AnyPrimaryUnit::Configuration(u) => &u.ident.tree.item,
                AnyPrimaryUnit::Package(u) => &u.ident.tree.item,
                AnyPrimaryUnit::PackageInstance(u) => &u.ident.tree.item,
                AnyPrimaryUnit::Context(u) => &u.ident.tree.item,
            }),
            AnyDesignUnit::Secondary(_) => None,
        })
        .map(|s| s.name_utf8().to_ascii_lowercase())
        .collect()
}

/// Merges the groups' results into `out`: symbols and references once
/// (a reference whose target differs between groups names its build), a
/// file's errors from every group it was analysed in.
fn merge(out: &mut FrontendOutput, facts: Vec<GroupFacts>, vhdl: &[&lutshark_model::SourceFile]) {
    let mut ids = std::collections::BTreeSet::new();
    let mut refs = lutshark_model::MergedReferences::new();
    let mut errors: std::collections::BTreeMap<
        RepoPath,
        std::collections::BTreeSet<(Pos, String)>,
    > = std::collections::BTreeMap::new();
    for g in facts {
        for s in g.out.symbols {
            if ids.insert(s.id.clone()) {
                out.symbols.push(s);
            }
        }
        for r in g.out.references {
            refs.add(r, &g.build);
        }
        for (path, pos, msg) in g.errors {
            errors.entry(path).or_default().insert((pos, msg));
        }
    }
    out.references.extend(refs.finish());
    for f in vhdl {
        let status = match errors
            .get(&f.path)
            .and_then(|e| e.first().map(|x| (x, e.len())))
        {
            None => CoverageStatus::Indexed,
            Some((((line, _), msg), n)) => CoverageStatus::Partial {
                reason: format!(
                    "{n} VHDL analysis error{}, the first at line {}: {msg}",
                    if n == 1 { "" } else { "s" },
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
}

/// The library each file is compiled into by the projects, for files the
/// projects agree on and that are not in `work`.
fn libraries_of(projects: &[lutshark_model::Project]) -> HashMap<RepoPath, String> {
    let mut seen: HashMap<RepoPath, Option<String>> = HashMap::new();
    for s in projects.iter().flat_map(|p| &p.sources) {
        let lib = s
            .library
            .as_ref()
            .filter(|l| !l.eq_ignore_ascii_case("work"))
            .map(|l| l.to_ascii_lowercase());
        match seen.get(&s.path) {
            None => {
                seen.insert(s.path.clone(), lib);
            }
            Some(prev) if *prev != lib => {
                // Projects disagree: no library is the repository's word.
                seen.insert(s.path.clone(), None);
            }
            Some(_) => {}
        }
    }
    seen.into_iter()
        .filter_map(|(p, l)| Some((p, l?)))
        .collect()
}

/// Files no project lists: handed over from memory into library `work`.
fn analyse_in_memory(
    libraries: &Path,
    files: &[&lutshark_model::SourceFile],
    info: &FrontendInfo,
    input: &FrontendInput,
    prov: &Provenance,
) -> Result<GroupFacts, FrontendError> {
    let config = Config::from_str(LIBRARIES, libraries).map_err(FrontendError::Backend)?;
    let mut project = Project::from_config(config, &mut NullMessages);
    let mut loaded = Vec::new();
    for f in files {
        let text = String::from_utf8_lossy(&f.content).into_owned();
        let source = Source::inline(Path::new(&format!("{ROOT}{}", f.path)), &text);
        project.update_source(&source);
        loaded.push(File {
            path: f.path.clone(),
            library: "work".to_owned(),
            source,
            lines: text.lines().map(str::to_owned).collect(),
        });
    }
    analyse(project, &loaded, info, input, prov)
}

/// A project's files with their libraries: `vhdl_lang` maps files into
/// named libraries only through its configuration, which names files on
/// disk, so the files are written into a private temporary directory of
/// the (isolated) helper first.
fn analyse_on_disk(
    libraries: &Path,
    files: &[(&lutshark_model::SourceFile, Option<String>)],
    info: &FrontendInfo,
    input: &FrontendInput,
    prov: &Provenance,
) -> Result<GroupFacts, FrontendError> {
    let io = |e: std::io::Error| FrontendError::Backend(format!("cannot write sources: {e}"));
    let dir = temp_dir()?;
    let mut by_library: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut texts = Vec::new();
    for (f, library) in files {
        let target = dir.0.join(f.path.as_str());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(&target, &f.content).map_err(io)?;
        // vhdl_lang refuses a library named "work" (it is only the alias
        // of a unit's own library); files without -library go into a
        // library of their own, where "work" still means that library.
        let lib = library_name(library.as_deref());
        by_library
            .entry(lib.clone())
            .or_default()
            .push(target.to_string_lossy().into_owned());
        texts.push((
            f.path.clone(),
            lib,
            target,
            String::from_utf8_lossy(&f.content).into_owned(),
        ));
    }
    let lib_dir = libraries.to_string_lossy();
    let mut toml = format!(
        "[libraries]\nstd.files = [{}]\nieee.files = [{}]\n",
        toml_str(&format!("{lib_dir}/std/*.vhd")),
        toml_str(&format!("{lib_dir}/ieee2008/*.vhdl"))
    );
    for (lib, paths) in &by_library {
        let list: Vec<String> = paths.iter().map(|p| toml_str(p)).collect();
        let _ = writeln!(toml, "{}.files = [{}]", toml_str(lib), list.join(", "));
    }
    let config = Config::from_str(&toml, Path::new("/")).map_err(FrontendError::Backend)?;
    let project = Project::from_config(config, &mut NullMessages);
    let mut loaded = Vec::new();
    for (path, library, target, text) in texts {
        let Some(source) = project.get_source(&target) else {
            continue;
        };
        loaded.push(File {
            path,
            library,
            source,
            lines: text.lines().map(str::to_owned).collect(),
        });
    }
    let facts = analyse(project, &loaded, info, input, prov);
    drop(dir);
    facts
}

/// Analyses a loaded project: diagnostics, symbols and references of its
/// repository files.
fn analyse(
    mut project: Project,
    files: &[File],
    info: &FrontendInfo,
    input: &FrontendInput,
    prov: &Provenance,
) -> Result<GroupFacts, FrontendError> {
    let mut out = FrontendOutput::empty(info.clone(), input.commit.clone());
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
    let parsed: Vec<DesignFile> = files
        .iter()
        .map(|f| parser.parse_design_source(&f.source, &mut NullDiagnostics))
        .collect();
    let roles: Vec<Roles> = parsed.iter().map(roles::collect).collect();
    let mut declared: HashMap<(String, String), usize> = HashMap::new();
    for (f, p) in files.iter().zip(&parsed) {
        for u in primary_units(p) {
            *declared.entry((f.library.clone(), u)).or_default() += 1;
        }
    }
    drop(parsed);
    let found: Vec<Vec<(SrcPos, EntRef<'_>)>> = files
        .iter()
        .map(|f| project.find_all_entity_references(&f.source))
        .collect();

    let ids = symbols(files, &found, prov, &mut out)?;
    let entities = entities_by_name(&out.symbols, files);
    let ctx = Ctx {
        files,
        roles: &roles,
        found: &found,
        ids: &ids,
        entities: &entities,
        prov,
    };
    for fi in 0..files.len() {
        ctx.references(fi, &mut out)?;
    }
    unresolved(&project, files, &errors, &file_of, prov, &mut out)?;
    unbind_duplicates(files, &declared, &mut out);
    let errors = errors
        .into_iter()
        .enumerate()
        .flat_map(|(i, list)| {
            let path = files[i].path.clone();
            list.into_iter().map(move |(p, m)| (path.clone(), p, m))
        })
        .collect();
    Ok(GroupFacts {
        build: String::new(),
        out,
        errors,
    })
}

/// Uses of a primary unit declared more than once in its library are not
/// bound: the analyser keeps one of the declarations, which says nothing
/// about the one a design really uses (ADR-0014; ADR-0003 has the same
/// rule for Verilog modules).
fn unbind_duplicates(
    files: &[File],
    declared: &HashMap<(String, String), usize>,
    out: &mut FrontendOutput,
) {
    let library: HashMap<&RepoPath, &str> = files
        .iter()
        .map(|f| (&f.path, f.library.as_str()))
        .collect();
    let mut twice: HashMap<SymbolId, (String, String, usize)> = HashMap::new();
    for s in &out.symbols {
        if s.parent.is_some() || !matches!(s.kind, SymbolKind::Entity | SymbolKind::Package) {
            continue;
        }
        let Some(lib) = library.get(&s.location.path) else {
            continue;
        };
        let key = ((*lib).to_owned(), s.name.to_ascii_lowercase());
        if let Some(&n) = declared.get(&key).filter(|n| **n > 1) {
            twice.insert(
                s.id.clone(),
                (s.name.clone(), shown_library(lib).to_owned(), n),
            );
        }
    }
    if twice.is_empty() {
        return;
    }
    for r in &mut out.references {
        let ReferenceTarget::Symbol { id } = &r.target else {
            continue;
        };
        let Some((name, lib, n)) = twice.get(id) else {
            continue;
        };
        r.detail = Some(format!(
            "{n} primary units named {name} in library {lib}, which one is used is not \
             determined"
        ));
        r.target = ReferenceTarget::Unresolved { name: name.clone() };
        r.confidence = Confidence::Unresolved;
    }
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

/// Entities by lowercase name, with the library of their file, for the
/// default binding of components.
fn entities_by_name(
    symbols: &[Symbol],
    files: &[File],
) -> HashMap<String, Vec<(SymbolId, String)>> {
    let library: HashMap<&RepoPath, &str> = files
        .iter()
        .map(|f| (&f.path, f.library.as_str()))
        .collect();
    let mut map: HashMap<String, Vec<(SymbolId, String)>> = HashMap::new();
    for s in symbols.iter().filter(|s| s.kind == SymbolKind::Entity) {
        let lib = library.get(&s.location.path).copied().unwrap_or_default();
        map.entry(s.name.to_ascii_lowercase())
            .or_default()
            .push((s.id.clone(), lib.to_owned()));
    }
    map
}

/// A library name as the user knows it.
fn shown_library(lib: &str) -> &str {
    if lib == DEFAULT_LIBRARY { "work" } else { lib }
}

struct Ctx<'a, 'p> {
    files: &'a [File],
    roles: &'a [Roles],
    found: &'a [Vec<(SrcPos, EntRef<'p>)>],
    ids: &'a HashMap<EntityId, SymbolId>,
    entities: &'a HashMap<String, Vec<(SymbolId, String)>>,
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

    /// A component instance: linked to the entity of the same name in the
    /// instantiating unit's own library (VHDL default binding), else
    /// unresolved by name.
    fn component(
        &self,
        file: &File,
        pos: &SrcPos,
        comp: EntRef<'_>,
    ) -> Result<Reference, FrontendError> {
        let name = comp.designator().to_string();
        let all = self
            .entities
            .get(&name.to_ascii_lowercase())
            .map_or(&[][..], Vec::as_slice);
        let mine: Vec<&SymbolId> = all
            .iter()
            .filter(|(_, lib)| *lib == file.library)
            .map(|(id, _)| id)
            .collect();
        let lib = shown_library(&file.library);
        let (target, confidence, detail) = match (mine.as_slice(), all.len()) {
            ([one], _) => (
                ReferenceTarget::Symbol { id: (*one).clone() },
                Confidence::Resolved,
                format!("component {name}, bound by default to the entity of that name"),
            ),
            ([], 0) => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                format!("component {name}: no VHDL entity of that name"),
            ),
            ([], n) => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                format!(
                    "component {name}: no entity of that name in library {lib}, where the \
                     default binding looks; {n} in other libraries"
                ),
            ),
            (many, _) => (
                ReferenceTarget::Unresolved { name: name.clone() },
                Confidence::Unresolved,
                format!(
                    "component {name}: {} entities of that name in library {lib}, binding \
                     not determined",
                    many.len()
                ),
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
