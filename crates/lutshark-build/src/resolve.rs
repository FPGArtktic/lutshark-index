// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Paths a build description names, as files of the commit.
//!
//! Build descriptions name files relative to themselves, sometimes through
//! a symbolic link of the repository (verilog-ethernet links
//! `example/*/fpga/lib/eth` to the repository root) and, when written on
//! Windows, in another letter case. A [`Resolver`] answers which file of
//! the commit a path means, using only the commit's paths and link
//! targets: nothing is looked up on a file system, and a path that leaves
//! the repository means nothing.

use std::collections::{BTreeMap, BTreeSet};

/// Links followed for one path, so that link cycles end.
const MAX_HOPS: usize = 16;

/// The files and symbolic links of one commit.
#[derive(Debug, Default)]
pub struct Resolver {
    present: BTreeSet<String>,
    /// Lowercase path to the paths with that spelling.
    folded: BTreeMap<String, Vec<String>>,
    /// Link path to target, as recorded.
    links: BTreeMap<String, String>,
}

/// Joins `value` to the repository directory `base` and removes `.` and
/// `..`; a value starting with `/` is relative to the repository root.
/// Backslashes count as separators. `None` if the result leaves the
/// repository or is empty.
#[must_use]
pub fn normalize(base: &str, value: &str) -> Option<String> {
    normalize_to_root(base, value).filter(|p| !p.is_empty())
}

/// As [`normalize`], but the repository root itself (`""`) is a result.
fn normalize_to_root(base: &str, value: &str) -> Option<String> {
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
    Some(parts.join("/"))
}

/// Directory of a repository path (`""` for the root).
#[must_use]
pub fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

impl Resolver {
    /// A resolver for the files `present` and the symbolic links `links`
    /// (path and target) of a commit.
    pub fn new<'a>(
        present: impl IntoIterator<Item = &'a str>,
        links: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let present: BTreeSet<String> = present.into_iter().map(str::to_owned).collect();
        let mut folded: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for p in &present {
            folded.entry(p.to_lowercase()).or_default().push(p.clone());
        }
        Self {
            present,
            folded,
            links: links
                .into_iter()
                .map(|(p, t)| (p.to_owned(), t.to_owned()))
                .collect(),
        }
    }

    /// Whether the commit has the file `path`, exactly as written.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.present.contains(path)
    }

    /// The file of the commit a normalized repository path means: the path
    /// itself, else the path with symbolic links in it replaced by their
    /// targets, else the only file whose path differs in letter case.
    #[must_use]
    pub fn lookup(&self, path: &str) -> Option<String> {
        let mut current = path.to_owned();
        for _ in 0..MAX_HOPS {
            if self.present.contains(&current) {
                return Some(current);
            }
            match self.through_link(&current) {
                Some(next) => current = next,
                None => break,
            }
        }
        match self.folded.get(&current.to_lowercase()).map(Vec::as_slice) {
            Some([one]) => Some(one.clone()),
            _ => None,
        }
    }

    /// `path` with its first symbolic link replaced by the link's target.
    fn through_link(&self, path: &str) -> Option<String> {
        let parts: Vec<&str> = path.split('/').collect();
        for i in 1..=parts.len() {
            let prefix = parts[..i].join("/");
            if let Some(target) = self.links.get(&prefix) {
                let joined = normalize_to_root(dir_of(&prefix), target)?;
                let rest = parts[i..].join("/");
                return Some(match (joined.is_empty(), rest.is_empty()) {
                    (true, _) => rest,
                    (false, true) => joined,
                    (false, false) => format!("{joined}/{rest}"),
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_normalize_inside_the_repository_only() {
        assert_eq!(
            normalize("syn/de10", "../../rtl/a.v").as_deref(),
            Some("rtl/a.v")
        );
        assert_eq!(normalize("syn", "/ip/pll.v").as_deref(), Some("ip/pll.v"));
        assert_eq!(normalize("a", "b\\c.v").as_deref(), Some("a/b/c.v"));
        assert_eq!(normalize("a", "../../x.v"), None);
    }

    #[test]
    fn links_and_letter_case_lead_to_the_file() {
        let r = Resolver::new(
            ["rtl/eth_mac.v", "core/Top.vhd"],
            [
                ("example/b/fpga/lib/eth", "../../../../"),
                ("loop/a", "b"),
                ("loop/b", "a"),
                ("out", "../../etc"),
            ],
        );
        assert_eq!(
            r.lookup("example/b/fpga/lib/eth/rtl/eth_mac.v").as_deref(),
            Some("rtl/eth_mac.v")
        );
        assert_eq!(r.lookup("CORE/top.vhd").as_deref(), Some("core/Top.vhd"));
        assert_eq!(r.lookup("loop/a/x.v"), None, "cycles end");
        assert_eq!(r.lookup("out/passwd"), None, "links out of the repository");
    }
}
