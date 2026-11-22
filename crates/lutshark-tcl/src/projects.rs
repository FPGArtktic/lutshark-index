// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Quartus projects from QSF and QIP files.
//!
//! Every QSF is evaluated in the sandbox and its `set_global_assignment`
//! calls are read: `VERILOG_FILE`, `SYSTEMVERILOG_FILE` and `VHDL_FILE`
//! (with `-library`) are sources, `QIP_FILE` pulls in the assignments of a
//! QIP (recursively, each QIP once), `SEARCH_PATH` adds an include
//! directory, `VERILOG_MACRO` a macro, `TOP_LEVEL_ENTITY` names the top.
//!
//! Paths are relative to the file that names them (QSF or QIP); a path
//! starting with `/` is rooted at the repository root, which is how
//! `quartus(qip_path)` is provided (ADR-0006). Paths that leave the
//! repository or name files not in the commit are left out: a project is
//! what can be compiled from this commit.

use std::collections::{BTreeMap, BTreeSet};

use lutshark_model::{
    Define, Language, Project, ProjectOrigin, ProjectSource, RepoPath, SourceFile,
};

use crate::{CommandRecord, evaluate_file};

/// One `set_global_assignment`: name, value, library.
struct Assignment {
    name: String,
    value: String,
    library: Option<String>,
}

/// Options of `set_global_assignment` that take a value.
const VALUE_OPTIONS: &[&str] = &[
    "-name",
    "-library",
    "-section_id",
    "-entity",
    "-tag",
    "-comment",
    "-hdl_version",
];

fn assignments(records: &[CommandRecord]) -> Vec<Assignment> {
    let mut out = Vec::new();
    for r in records
        .iter()
        .filter(|r| r.command == "set_global_assignment")
    {
        let (mut name, mut library, mut value) = (None, None, None);
        let mut it = r.args.iter();
        while let Some(a) = it.next() {
            if VALUE_OPTIONS.contains(&a.to_ascii_lowercase().as_str()) {
                let v = it.next();
                match a.to_ascii_lowercase().as_str() {
                    "-name" => name = v.cloned(),
                    "-library" => library = v.cloned(),
                    _ => {}
                }
            } else if a.starts_with('-') && value.is_none() && a.len() > 1 {
                // A flag without value (-remove, -disable).
            } else if value.is_none() {
                value = Some(a.clone());
            }
        }
        if let (Some(name), Some(value)) = (name, value) {
            out.push(Assignment {
                name: name.to_ascii_uppercase(),
                value,
                library,
            });
        }
    }
    out
}

/// Directory of a repository path ("" for the root).
fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Resolves `value` against `base` (a repository directory); `None` if
/// the result leaves the repository.
fn resolve(base: &str, value: &str) -> Option<String> {
    let value = value.replace('\\', "/");
    let (start, rest) = match value.strip_prefix('/') {
        Some(rooted) => ("", rooted.to_owned()),
        None => (base, value.clone()),
    };
    let mut parts: Vec<&str> = start.split('/').filter(|p| !p.is_empty()).collect();
    for p in rest.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

struct Builder<'a> {
    lookup: &'a dyn Fn(&str) -> Option<String>,
    qips: &'a BTreeMap<String, Vec<CommandRecord>>,
    project: Project,
    seen: BTreeSet<String>,
}

impl Builder<'_> {
    fn apply(&mut self, base: &str, list: &[Assignment]) {
        for a in list {
            match a.name.as_str() {
                "TOP_LEVEL_ENTITY" if self.project.top.is_none() => {
                    self.project.top = Some(a.value.clone());
                }
                "VERILOG_FILE" | "SYSTEMVERILOG_FILE" | "VHDL_FILE" => {
                    if let Some(p) = resolve(base, &a.value).and_then(|p| (self.lookup)(&p))
                        && let Ok(path) = RepoPath::new(p)
                        && !self.project.contains(&path)
                    {
                        self.project.sources.push(ProjectSource {
                            path,
                            library: a.library.clone(),
                        });
                    }
                }
                "SEARCH_PATH" => {
                    for d in a.value.split(';') {
                        if let Some(p) = resolve(base, d.trim())
                            && let Ok(path) = RepoPath::new(p)
                            && !self.project.include_dirs.contains(&path)
                        {
                            self.project.include_dirs.push(path);
                        }
                    }
                }
                "VERILOG_MACRO" => {
                    let (name, value) = match a.value.split_once('=') {
                        Some((n, v)) => (n.to_owned(), Some(v.to_owned())),
                        None => (a.value.clone(), None),
                    };
                    self.project.defines.push(Define { name, value });
                }
                "QIP_FILE" => {
                    let Some(p) = resolve(base, &a.value) else {
                        continue;
                    };
                    if !self.seen.insert(p.clone()) {
                        continue;
                    }
                    if let Some(records) = self.qips.get(&p) {
                        let list = assignments(records);
                        self.apply(dir_of(&p), &list);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The Quartus projects of a commit: one per QSF with at least one source
/// file in the commit. `files` are the commit's QSF and QIP files (others
/// are ignored); `lookup` returns the path of a file in the commit for a
/// path a project names (the caller may match letter case loosely, as
/// Quartus on Windows does), or `None` if the commit has no such file.
#[must_use]
pub fn projects(files: &[SourceFile], lookup: &dyn Fn(&str) -> Option<String>) -> Vec<Project> {
    let eval = |f: &SourceFile, lang: Language| {
        let text = String::from_utf8_lossy(&f.content);
        evaluate_file(&f.path, lang, &text).ok().map(|e| e.records)
    };
    let qips: BTreeMap<String, Vec<CommandRecord>> = files
        .iter()
        .filter(|f| Language::from_path(&f.path) == Some(Language::Qip))
        .filter_map(|f| Some((f.path.to_string(), eval(f, Language::Qip)?)))
        .collect();
    let mut out = Vec::new();
    for f in files
        .iter()
        .filter(|f| Language::from_path(&f.path) == Some(Language::Qsf))
    {
        let Some(records) = eval(f, Language::Qsf) else {
            continue;
        };
        let mut b = Builder {
            lookup,
            qips: &qips,
            project: Project {
                origin: ProjectOrigin::Qsf {
                    file: f.path.clone(),
                },
                top: None,
                sources: Vec::new(),
                include_dirs: Vec::new(),
                defines: Vec::new(),
            },
            seen: BTreeSet::new(),
        };
        b.apply(dir_of(f.path.as_str()), &assignments(&records));
        if !b.project.sources.is_empty() {
            out.push(b.project);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile {
            path: RepoPath::new(path).unwrap(),
            content: text.as_bytes().to_vec(),
        }
    }

    #[test]
    fn paths_resolve_like_quartus() {
        assert_eq!(
            resolve("syn/de10", "../../rtl/a.v").as_deref(),
            Some("rtl/a.v")
        );
        assert_eq!(
            resolve("syn", "/ip/pll/pll.v").as_deref(),
            Some("ip/pll/pll.v")
        );
        assert_eq!(resolve("", "./top.v").as_deref(), Some("top.v"));
        assert_eq!(resolve("a", "../../x.v"), None, "leaves the repository");
        assert_eq!(resolve("a", "b\\c.v").as_deref(), Some("a/b/c.v"));
    }

    #[test]
    fn a_qsf_with_a_qip_becomes_one_project() {
        let files = [
            file(
                "syn/top.qsf",
                "set_global_assignment -name TOP_LEVEL_ENTITY top\n\
                 set_global_assignment -name VERILOG_FILE ../rtl/top.v\n\
                 set_global_assignment -name VHDL_FILE ../rtl/core.vhd -library neorv32\n\
                 set_global_assignment -name VERILOG_FILE ../rtl/missing.v\n\
                 set_global_assignment -name SEARCH_PATH ../inc\n\
                 set_global_assignment -name VERILOG_MACRO \"WIDTH=8\"\n\
                 set_global_assignment -name QIP_FILE ../ip/pll/pll.qip\n",
            ),
            file(
                "ip/pll/pll.qip",
                "set_global_assignment -library pll -name VERILOG_FILE \
                 [file join $::quartus(qip_path) \"pll.v\"]\n\
                 set_global_assignment -name QIP_FILE [file join $::quartus(qip_path) \"pll.qip\"]\n",
            ),
        ];
        let present = ["rtl/top.v", "rtl/core.vhd", "ip/pll/pll.v"];
        let p = projects(&files, &|p| present.contains(&p).then(|| p.to_owned()));
        assert_eq!(p.len(), 1);
        let p = &p[0];
        assert_eq!(p.top.as_deref(), Some("top"));
        let sources: Vec<(&str, Option<&str>)> = p
            .sources
            .iter()
            .map(|s| (s.path.as_str(), s.library.as_deref()))
            .collect();
        assert_eq!(
            sources,
            [
                ("rtl/top.v", None),
                ("rtl/core.vhd", Some("neorv32")),
                ("ip/pll/pll.v", Some("pll")),
            ]
        );
        assert_eq!(p.include_dirs[0].as_str(), "inc");
        assert_eq!(p.defines[0].name, "WIDTH");
        assert_eq!(p.defines[0].value.as_deref(), Some("8"));
    }

    #[test]
    fn a_qsf_without_sources_in_the_commit_is_no_project() {
        let files = [file(
            "a.qsf",
            "set_global_assignment -name VERILOG_FILE gone.v\n",
        )];
        assert_eq!(projects(&files, &|_| None), Vec::new());
    }
}
