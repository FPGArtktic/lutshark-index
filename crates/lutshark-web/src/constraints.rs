// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Linking Tcl constraint references (`[get_ports clk]`, `-to led[0]`) to
//! ports of the top-level entity, per Quartus project.
//!
//! A repository often holds several Quartus projects (boards, revisions,
//! examples). Matching a constraint against the top-level entities of all
//! of them made `set_location_assignment ... -to led[0]` unresolved as soon
//! as two projects had a port `led`. A *project* here is a QSF with a
//! `TOP_LEVEL_ENTITY`; its directory holds the project:
//!
//! * a reference in a QSF belongs to that QSF's project;
//! * a reference in another file (SDC, QIP) belongs to the project(s) whose
//!   directory is the deepest one containing the file (Quartus paths such
//!   as `SDC_FILE` are relative to the project directory);
//! * the top-level module is the one of that name under the project
//!   directory, or the only one of that name in the repository.
//!
//! Then exactly one port of that name: `resolved`; several (projects in one
//! directory with different top-level entities): `unresolved`, naming
//! them; none: `unresolved`. A file outside every project directory is
//! matched against all top-level entities, as before, and says so. Without
//! any `TOP_LEVEL_ENTITY` the only port of that name in the commit is
//! taken as `heuristic`. Patterns with wildcards or hierarchy (`*`, `?`,
//! `|`) are left as they are.

use std::collections::{BTreeMap, BTreeSet};

use lutshark_model::{
    Confidence, Frontend as _, FrontendOutput, ReferenceKind, ReferenceTarget, RepoPath, SymbolId,
    SymbolKind,
};

fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Directory of a path with a trailing slash ("" for the root).
fn dir_of(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..=i])
}

/// A QSF with a `TOP_LEVEL_ENTITY`.
struct Project {
    qsf: RepoPath,
    dir: String,
    top: String,
    /// The top-level module or entity, if exactly one fits.
    module: Option<SymbolId>,
}

/// Modules and ports of all outputs, by the keys linking needs.
#[derive(Default)]
struct Design {
    /// Modules and entities by lowercase name: id and file.
    units: BTreeMap<String, Vec<(SymbolId, String)>>,
    /// Ports by (module, lowercase name).
    ports: BTreeMap<(SymbolId, String), Vec<SymbolId>>,
    /// Ports by lowercase name, anywhere.
    all_ports: BTreeMap<String, Vec<SymbolId>>,
}

impl Design {
    fn collect(outputs: &[FrontendOutput]) -> Self {
        let mut d = Self::default();
        for s in outputs.iter().flat_map(|o| o.symbols.iter()) {
            match s.kind {
                SymbolKind::Module | SymbolKind::Entity => d
                    .units
                    .entry(key(&s.name))
                    .or_default()
                    .push((s.id.clone(), s.location.path.to_string())),
                SymbolKind::Port => {
                    d.all_ports
                        .entry(key(&s.name))
                        .or_default()
                        .push(s.id.clone());
                    if let Some(p) = &s.parent {
                        d.ports
                            .entry((p.clone(), key(&s.name)))
                            .or_default()
                            .push(s.id.clone());
                    }
                }
                _ => {}
            }
        }
        d
    }

    /// The top-level module of a project: under its directory, else the
    /// only one of that name.
    fn top_module(&self, top: &str, dir: &str) -> Option<SymbolId> {
        let all = self.units.get(&key(top)).map_or(&[][..], Vec::as_slice);
        let near: Vec<&SymbolId> = all
            .iter()
            .filter(|(_, path)| path.starts_with(dir))
            .map(|(id, _)| id)
            .collect();
        match (near.as_slice(), all) {
            ([one], _) => Some((*one).clone()),
            ([], [(one, _)]) => Some(one.clone()),
            _ => None,
        }
    }
}

/// The projects a file's references belong to.
fn projects_of<'a>(projects: &'a [Project], path: &str) -> Vec<&'a Project> {
    let own: Vec<&Project> = projects.iter().filter(|p| p.qsf.as_str() == path).collect();
    if !own.is_empty() {
        return own;
    }
    let dir = dir_of(path);
    let Some(deepest) = projects
        .iter()
        .filter(|p| dir.starts_with(&p.dir))
        .map(|p| p.dir.len())
        .max()
    else {
        return Vec::new();
    };
    projects
        .iter()
        .filter(|p| p.dir.len() == deepest && dir.starts_with(&p.dir))
        .collect()
}

/// The link of one constraint name within its projects.
fn within(
    design: &Design,
    projects: &[&Project],
    name: &str,
) -> (Option<SymbolId>, Confidence, String) {
    let label = |p: &Project| format!("{} (project {})", p.top, p.qsf);
    let modules: BTreeSet<&SymbolId> = projects.iter().filter_map(|p| p.module.as_ref()).collect();
    if modules.is_empty() {
        let tops: Vec<String> = projects.iter().map(|p| label(p)).collect();
        return (
            None,
            Confidence::Unresolved,
            format!("top-level entity {} not found", tops.join(", ")),
        );
    }
    let found: BTreeSet<&SymbolId> = modules
        .iter()
        .filter_map(|m| design.ports.get(&((*m).clone(), key(name))))
        .flatten()
        .collect();
    let named: Vec<String> = projects
        .iter()
        .filter(|p| p.module.is_some())
        .map(|p| label(p))
        .collect();
    match found.into_iter().collect::<Vec<_>>().as_slice() {
        [one] => (
            Some((*one).clone()),
            Confidence::Resolved,
            format!("port of top-level entity {}", named.join(", ")),
        ),
        [] => (
            None,
            Confidence::Unresolved,
            format!("no port {name} in top-level entity {}", named.join(", ")),
        ),
        many => (
            None,
            Confidence::Unresolved,
            format!(
                "{} ports match in the top-level entities {}",
                many.len(),
                named.join(", ")
            ),
        ),
    }
}

/// Links the constraint and `TOP_LEVEL_ENTITY` references of the Tcl
/// frontend.
pub(crate) fn link(outputs: &mut [FrontendOutput]) {
    let tcl = lutshark_tcl::TclFrontend::new().info().name;
    let design = Design::collect(outputs);
    let mut projects: Vec<Project> = Vec::new();
    for o in outputs.iter().filter(|o| o.frontend.name == tcl) {
        for r in &o.references {
            if r.detail.as_deref() == Some(lutshark_tcl::TOP_LEVEL_DETAIL)
                && let ReferenceTarget::Unresolved { name } = &r.target
            {
                let dir = dir_of(r.location.path.as_str()).to_owned();
                projects.push(Project {
                    module: design.top_module(name, &dir),
                    qsf: r.location.path.clone(),
                    dir,
                    top: name.clone(),
                });
            }
        }
    }
    let all: Vec<&Project> = projects.iter().collect();
    for o in outputs.iter_mut().filter(|o| o.frontend.name == tcl) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            let name = name.clone();
            let detail = r.detail.clone().unwrap_or_default();
            if r.kind == ReferenceKind::Use && detail == lutshark_tcl::TOP_LEVEL_DETAIL {
                let module = projects
                    .iter()
                    .find(|p| p.qsf == r.location.path && p.top == name)
                    .and_then(|p| p.module.clone());
                if let Some(id) = module {
                    r.target = ReferenceTarget::Symbol { id };
                    r.confidence = Confidence::Resolved;
                }
                continue;
            }
            if r.kind != ReferenceKind::Constraint || name.contains(['*', '?', '|']) {
                continue;
            }
            let mine = projects_of(&projects, r.location.path.as_str());
            let (target, confidence, note) = if !mine.is_empty() {
                within(&design, &mine, &name)
            } else if !projects.is_empty() {
                let (t, c, n) = within(&design, &all, &name);
                (
                    t,
                    c,
                    format!("{n}; the file is in no Quartus project directory"),
                )
            } else {
                match design.all_ports.get(&key(&name)).map(Vec::as_slice) {
                    Some([id]) => (
                        Some(id.clone()),
                        Confidence::Heuristic,
                        "only port with this name; no TOP_LEVEL_ENTITY known".to_owned(),
                    ),
                    _ => (
                        None,
                        Confidence::Unresolved,
                        "no TOP_LEVEL_ENTITY known".to_owned(),
                    ),
                }
            };
            if let Some(id) = target {
                r.target = ReferenceTarget::Symbol { id };
                r.confidence = confidence;
            }
            r.detail = Some(format!("{detail} \u{2014} {note}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lutshark_model::{CommitId, FrontendInput, Reference, SourceFile, Symbol};

    use super::*;

    /// Two Quartus projects of the fixtures, with ports `led` and `LED`.
    fn two_projects() -> Vec<FrontendOutput> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/quartus");
        let files: Vec<SourceFile> = [
            "simple/blinky.qsf",
            "simple/blinky.sdc",
            "simple/blinky_top.v",
            "simple/blink_div.v",
            "hps_soc/de10nano_top.qsf",
            "hps_soc/de10nano_top.sdc",
            "hps_soc/de10nano_top.v",
        ]
        .iter()
        .map(|r| SourceFile {
            path: RepoPath::new(*r).unwrap(),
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
                outputs.push(fe.index(&input).unwrap());
            }
        }
        link(&mut outputs);
        outputs
    }

    fn constraints<'a>(o: &'a [FrontendOutput], file: &str) -> Vec<&'a Reference> {
        o.iter()
            .flat_map(|x| &x.references)
            .filter(|r| r.kind == ReferenceKind::Constraint && r.location.path.as_str() == file)
            .collect()
    }

    fn target<'a>(o: &'a [FrontendOutput], r: &Reference) -> Option<&'a Symbol> {
        let ReferenceTarget::Symbol { id } = &r.target else {
            return None;
        };
        o.iter().flat_map(|x| &x.symbols).find(|s| &s.id == id)
    }

    #[test]
    fn each_project_resolves_against_its_own_top_level_entity() {
        let o = two_projects();
        for (file, port_file) in [
            ("simple/blinky.qsf", "simple/blinky_top.v"),
            ("simple/blinky.sdc", "simple/blinky_top.v"),
            ("hps_soc/de10nano_top.qsf", "hps_soc/de10nano_top.v"),
        ] {
            let leds: Vec<&Reference> = constraints(&o, file)
                .into_iter()
                .filter(|r| {
                    r.detail
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains("led["))
                })
                .collect();
            assert!(!leds.is_empty(), "{file}");
            for r in leds {
                assert_eq!(r.confidence, Confidence::Resolved, "{file}: {:?}", r.detail);
                let t = target(&o, r).unwrap();
                assert_eq!(t.location.path.as_str(), port_file, "{file}");
                assert!(
                    r.detail.as_deref().unwrap().contains("(project "),
                    "{:?}",
                    r.detail
                );
            }
        }
    }

    #[test]
    fn files_choose_the_deepest_project_directory() {
        let p = |qsf: &str, top: &str| Project {
            qsf: RepoPath::new(qsf).unwrap(),
            dir: dir_of(qsf).to_owned(),
            top: top.to_owned(),
            module: None,
        };
        let projects = [
            p("top.qsf", "a"),
            p("boards/x/x.qsf", "x"),
            p("boards/x/y.qsf", "y"),
        ];
        let names = |path: &str| -> Vec<String> {
            projects_of(&projects, path)
                .iter()
                .map(|p| p.top.clone())
                .collect()
        };
        assert_eq!(names("boards/x/x.qsf"), ["x"]);
        assert_eq!(names("boards/x/syn/timing.sdc"), ["x", "y"]);
        assert_eq!(names("other/z.sdc"), ["a"]);
        assert_eq!(names("top.sdc"), ["a"]);
        assert_eq!(dir_of("top.sdc"), "");
    }
}
