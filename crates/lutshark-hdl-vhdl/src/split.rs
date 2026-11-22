// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Splitting the files no project lists at duplicated primary units
//! (ADR-0014).
//!
//! Boards of toolchains without a QSF often carry their own copy of a
//! design unit of the shared code (an iCE40 `neorv32_imem` next to the
//! generic one). Analysed together, the copies are one unit declared
//! twice: the analyser keeps one of them and every use binds to it,
//! whichever board it is in.
//!
//! For every pair of copies, the directories where their paths diverge
//! (`osflow/`, `radiant/UPduino_v3/`) become roots; a root containing
//! another root is dropped, so that boards side by side under one
//! directory stay apart. Each root is analysed with every file except the
//! other copies of the units it has a copy of, and only the results of its
//! own files are kept. Files under no root are analysed with all files, as
//! before; there, and for copies in one directory, a unit stays declared
//! more than once and its uses are unresolved (see
//! [`crate::analyse`]).

use std::collections::{BTreeMap, BTreeSet};

/// One analysis of the split: which files take part, and whose results
/// are kept.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The root whose files this analysis owns; `None` for the files under
    /// no root (or all files, when nothing is split).
    pub(crate) root: Option<String>,
    /// Files analysed.
    pub(crate) members: BTreeSet<String>,
    /// Files whose symbols, references and errors are kept.
    pub(crate) owned: BTreeSet<String>,
}

fn dir_parts(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts
}

fn under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The analyses for `files` (path to library and primary unit names, both
/// lowercase). One plan with every file when no unit is declared in more
/// than one file of a library, or when no root separates the copies.
pub(crate) fn plans(files: &BTreeMap<String, (String, Vec<String>)>) -> Vec<Plan> {
    let all: BTreeSet<String> = files.keys().cloned().collect();
    let mut copies: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for (path, (library, units)) in files {
        for u in units {
            copies
                .entry((library.as_str(), u.as_str()))
                .or_default()
                .insert(path.as_str());
        }
    }
    copies.retain(|_, c| c.len() > 1);

    let mut roots: BTreeSet<String> = BTreeSet::new();
    for c in copies.values() {
        let list: Vec<Vec<&str>> = c.iter().map(|p| dir_parts(p)).collect();
        for (i, a) in list.iter().enumerate() {
            for b in &list[i + 1..] {
                let common = a.iter().zip(b).take_while(|(x, y)| x == y).count();
                if a.len() > common && b.len() > common {
                    roots.insert(a[..=common].join("/"));
                    roots.insert(b[..=common].join("/"));
                }
            }
        }
    }
    let roots: Vec<&String> = roots
        .iter()
        .filter(|r| !roots.iter().any(|o| under(o, r)))
        .collect();
    if roots.is_empty() {
        return vec![Plan {
            root: None,
            members: all.clone(),
            owned: all,
        }];
    }

    let mut out = Vec::new();
    for root in &roots {
        let owned: BTreeSet<String> = all.iter().filter(|p| under(p, root)).cloned().collect();
        let mut members = all.clone();
        for c in copies.values() {
            if c.iter().any(|p| under(p, root)) {
                for p in c.iter().filter(|p| !under(p, root)) {
                    members.remove(*p);
                }
            }
        }
        out.push(Plan {
            root: Some((*root).clone()),
            members,
            owned,
        });
    }
    let rest: BTreeSet<String> = all
        .iter()
        .filter(|p| !roots.iter().any(|r| under(p, r)))
        .cloned()
        .collect();
    if !rest.is_empty() {
        out.push(Plan {
            root: None,
            members: all,
            owned: rest,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &[&str])]) -> BTreeMap<String, (String, Vec<String>)> {
        list.iter()
            .map(|(p, u)| {
                (
                    (*p).to_owned(),
                    (
                        "work".to_owned(),
                        u.iter().map(|s| (*s).to_owned()).collect(),
                    ),
                )
            })
            .collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn without_duplicates_everything_is_one_analysis() {
        let f = files(&[("a/x.vhd", &["x"]), ("b/y.vhd", &["y"])]);
        let p = plans(&f);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].owned, set(&["a/x.vhd", "b/y.vhd"]));
    }

    #[test]
    fn boards_side_by_side_each_get_their_own_copy() {
        let f = files(&[
            ("core/top.vhd", &["top"]),
            ("osflow/ice40/imem.vhd", &["imem"]),
            ("radiant/up5k/imem.vhd", &["imem"]),
            ("radiant/up5k/board.vhd", &["board_up5k"]),
            ("radiant/icebreaker/imem.vhd", &["imem"]),
            ("radiant/README_top.vhd", &["readme_top"]),
        ]);
        let p = plans(&f);
        // Roots osflow, radiant/icebreaker, radiant/up5k ("radiant" holds
        // two of them), then the files under no root.
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].owned, set(&["osflow/ice40/imem.vhd"]));
        assert_eq!(
            p[0].members,
            set(&[
                "core/top.vhd",
                "osflow/ice40/imem.vhd",
                "radiant/README_top.vhd",
                "radiant/up5k/board.vhd"
            ])
        );
        assert_eq!(
            p[2].owned,
            set(&["radiant/up5k/board.vhd", "radiant/up5k/imem.vhd"])
        );
        assert!(p[2].members.contains("core/top.vhd"));
        assert!(!p[2].members.contains("radiant/icebreaker/imem.vhd"));
        assert_eq!(p[3].owned, set(&["core/top.vhd", "radiant/README_top.vhd"]));
        assert_eq!(p[3].members.len(), 6);
    }

    #[test]
    fn copies_in_one_directory_stay_one_analysis() {
        let f = files(&[("rtl/a.vhd", &["m"]), ("rtl/b.vhd", &["m"])]);
        assert_eq!(plans(&f).len(), 1);
    }

    #[test]
    fn units_in_different_libraries_are_no_duplicates() {
        let mut f = files(&[("a/m.vhd", &["m"]), ("b/m.vhd", &["m"])]);
        if let Some(e) = f.get_mut("b/m.vhd") {
            e.0 = "neorv32".to_owned();
        }
        assert_eq!(plans(&f).len(), 1);
    }
}
