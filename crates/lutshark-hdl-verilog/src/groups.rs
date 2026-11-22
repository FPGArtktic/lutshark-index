// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Which files are compiled together (ADR-0014).
//!
//! * Each Quartus project (from its QSF) is one compilation: its sources,
//!   its include directories and macros.
//! * Files no project lists are compiled together. When that compilation
//!   reports modules defined more than once, the files are split at the
//!   directory level where the copies of a module diverge
//!   (`example/DE5-Net/`, `example/C10LP/`): each such root becomes one
//!   compilation with the files outside every root (shared code). A module
//!   whose copies cannot be told apart that way stays a duplicate, and its
//!   instances stay unresolved (ADR-0003).

use std::collections::{BTreeMap, BTreeSet};

use lutshark_model::{Language, Project};

use crate::slang::Group;

/// Whether `path` is a Verilog/SystemVerilog header (included, not
/// compiled on its own).
pub(crate) fn is_header(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vh") || e.eq_ignore_ascii_case("svh"))
}

/// One compilation per project with Verilog sources among `units`, and the
/// units no project lists.
pub(crate) fn by_project(
    projects: &[Project],
    units: &BTreeSet<String>,
) -> (Vec<Group>, BTreeSet<String>) {
    let mut groups = Vec::new();
    let mut covered = BTreeSet::new();
    for p in projects {
        let mine: BTreeSet<String> = p
            .sources
            .iter()
            .filter(|s| {
                matches!(
                    Language::from_path(&s.path),
                    Some(Language::Verilog | Language::SystemVerilog)
                )
            })
            .map(|s| s.path.to_string())
            .filter(|s| units.contains(s))
            .collect();
        if mine.is_empty() {
            continue;
        }
        covered.extend(mine.iter().cloned());
        groups.push(Group {
            units: Some(mine),
            include_dirs: p.include_dirs.iter().map(ToString::to_string).collect(),
            defines: p.defines.clone(),
            label: p.origin.to_string(),
        });
    }
    let rest = units.difference(&covered).cloned().collect();
    (groups, rest)
}

fn dir_parts(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts
}

/// Splits `units` by the roots where the copies of duplicated modules
/// diverge. `copies` maps a duplicated module to the files defining it.
/// Returns the root and unit set of each compilation; one set (all units,
/// no root) if no root is found.
pub(crate) fn split_by_duplicates(
    units: &BTreeSet<String>,
    copies: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<(Option<String>, BTreeSet<String>)> {
    let mut roots: BTreeSet<String> = BTreeSet::new();
    for files in copies.values().filter(|f| f.len() > 1) {
        let dirs: Vec<Vec<&str>> = files.iter().map(|f| dir_parts(f)).collect();
        let shortest = dirs.iter().map(Vec::len).min().unwrap_or(0);
        let common = (0..shortest)
            .take_while(|&i| dirs.iter().all(|d| d[i] == dirs[0][i]))
            .count();
        // Every copy needs its own directory below the common one.
        if dirs.iter().any(|d| d.len() <= common) {
            continue;
        }
        for d in &dirs {
            roots.insert(d[..=common].join("/"));
        }
    }
    // An outer root contains the inner ones.
    let outer: Vec<String> = roots
        .iter()
        .filter(|r| {
            !roots
                .iter()
                .any(|o| o != *r && r.starts_with(&format!("{o}/")))
        })
        .cloned()
        .collect();
    if outer.is_empty() {
        return vec![(None, units.clone())];
    }
    let under = |u: &str, r: &str| u.starts_with(&format!("{r}/"));
    let shared: BTreeSet<String> = units
        .iter()
        .filter(|u| !outer.iter().any(|r| under(u, r)))
        .cloned()
        .collect();
    outer
        .iter()
        .map(|r| {
            let set = units
                .iter()
                .filter(|u| under(u, r))
                .cloned()
                .chain(shared.iter().cloned())
                .collect();
            (Some(r.clone()), set)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutshark_model::{ProjectSource, RepoPath};

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn copies_split_at_the_board_directory_with_shared_code_in_each() {
        let units = set(&[
            "example/DE5-Net/fpga/rtl/fpga_core.v",
            "example/DE5-Net/fpga/rtl/fpga.v",
            "example/C10LP/fpga/rtl/fpga_core.v",
            "rtl/eth_mac.v",
        ]);
        let copies = BTreeMap::from([(
            "fpga_core".to_owned(),
            set(&[
                "example/DE5-Net/fpga/rtl/fpga_core.v",
                "example/C10LP/fpga/rtl/fpga_core.v",
            ]),
        )]);
        let groups: Vec<BTreeSet<String>> = split_by_duplicates(&units, &copies)
            .into_iter()
            .map(|(_, set)| set)
            .collect();
        assert_eq!(
            groups,
            [
                set(&["example/C10LP/fpga/rtl/fpga_core.v", "rtl/eth_mac.v"]),
                set(&[
                    "example/DE5-Net/fpga/rtl/fpga.v",
                    "example/DE5-Net/fpga/rtl/fpga_core.v",
                    "rtl/eth_mac.v"
                ]),
            ]
        );
    }

    #[test]
    fn copies_in_one_directory_cannot_be_split() {
        let units = set(&["rtl/a.v", "rtl/b.v"]);
        let copies = BTreeMap::from([("m".to_owned(), set(&["rtl/a.v", "rtl/b.v"]))]);
        assert_eq!(split_by_duplicates(&units, &copies), [(None, units)]);
    }

    #[test]
    fn projects_take_their_verilog_sources() {
        let p = Project {
            origin: lutshark_model::ProjectOrigin::Qsf {
                file: RepoPath::new("syn/a.qsf").unwrap(),
            },
            top: None,
            sources: vec![
                ProjectSource {
                    path: RepoPath::new("rtl/a.v").unwrap(),
                    library: None,
                },
                ProjectSource {
                    path: RepoPath::new("rtl/b.vhd").unwrap(),
                    library: None,
                },
            ],
            include_dirs: vec![RepoPath::new("inc").unwrap()],
            defines: Vec::new(),
        };
        let units = set(&["rtl/a.v", "rtl/c.v"]);
        let (groups, rest) = by_project(&[p], &units);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].units, Some(set(&["rtl/a.v"])));
        assert_eq!(groups[0].include_dirs, ["inc"]);
        assert_eq!(rest, set(&["rtl/c.v"]));
    }
}
