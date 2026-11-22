// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Builds an administrator declares in the configuration (ADR-0016).
//!
//! Some builds cannot be read from the repository without running it:
//! osflow in neorv32-setups chooses its memory files in make recipes, per
//! board and design, and maps them into VHDL library `neorv32` with GHDL
//! options. The auditor who knows the build writes it down:
//!
//! ```toml
//! [[repos.builds]]
//! project = "neorv32-setups"
//! name = "osflow iCEBreaker MinimalBoot"
//! top = "neorv32_iCEBreaker_BoardTop_MinimalBoot"
//!
//! [[repos.builds.files]]
//! library = "neorv32"
//! paths = ["neorv32/rtl/core/*.vhd", "osflow/devices/ice40/neorv32_*mem.ice40up_spram.vhd"]
//! exclude = ["neorv32/rtl/core/neorv32_imem.vhd", "neorv32/rtl/core/neorv32_dmem.vhd"]
//!
//! [[repos.builds.files]]
//! paths = ["osflow/processor_templates/neorv32_ProcessorTop_MinimalBoot.vhd",
//!          "osflow/board_tops/neorv32_iCEBreaker_BoardTop_MinimalBoot.vhd"]
//! ```
//!
//! Patterns are repository paths with `*` (any characters within one path
//! segment), `?` (one character) and `**` (any number of segments). They
//! apply to every version of the project; a version that lacks some files
//! simply builds without them. The configuration is the administrator's,
//! not repository content.

use serde::{Deserialize, Serialize};

use lutshark_model::{Define, Language, Project, ProjectOrigin, ProjectSource, RepoPath};

/// One declared build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    /// Project (repository) the build belongs to.
    pub project: String,
    /// Name of the build, shown with what it produced.
    pub name: String,
    /// Top-level entity or module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
    /// Files, in compilation order, by library.
    pub files: Vec<BuildFiles>,
    /// Verilog include directories.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_dirs: Vec<String>,
    /// Verilog macros, `NAME` or `NAME=VALUE`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defines: Vec<String>,
}

/// Files of a build that go into one library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildFiles {
    /// VHDL library; none means `work`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// Path patterns of the files.
    pub paths: Vec<String>,
    /// Path patterns of files left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

impl Build {
    /// Checks the declaration: names present, patterns relative and inside
    /// the repository.
    ///
    /// # Errors
    ///
    /// A description of the first problem.
    pub fn validate(&self) -> Result<(), String> {
        if self.project.trim().is_empty() || self.name.trim().is_empty() {
            return Err("a build needs a project and a name".to_owned());
        }
        if self.files.iter().all(|f| f.paths.is_empty()) {
            return Err(format!("build {:?} names no files", self.name));
        }
        let patterns = self
            .files
            .iter()
            .flat_map(|f| f.paths.iter().chain(&f.exclude))
            .chain(&self.include_dirs);
        for p in patterns {
            if p.is_empty()
                || p.starts_with('/')
                || p.contains('\\')
                || p.split('/').any(|s| s.is_empty() || s == "." || s == "..")
            {
                return Err(format!(
                    "build {:?}: {p:?} is not a relative repository path",
                    self.name
                ));
            }
        }
        Ok(())
    }

    /// The build for a commit with the files `present`: the HDL files the
    /// patterns match, each once, in the order of the declaration (within a
    /// pattern by path). `None` if no file matches.
    #[must_use]
    pub fn project(&self, present: &[&str]) -> Option<Project> {
        let mut sources: Vec<ProjectSource> = Vec::new();
        for group in &self.files {
            for pattern in &group.paths {
                let mut hits: Vec<&str> = present
                    .iter()
                    .copied()
                    .filter(|p| matches(pattern, p))
                    .filter(|p| !group.exclude.iter().any(|x| matches(x, p)))
                    .collect();
                hits.sort_unstable();
                for p in hits {
                    let Ok(path) = RepoPath::new(p) else {
                        continue;
                    };
                    let hdl = matches!(
                        Language::from_path(&path),
                        Some(Language::Verilog | Language::SystemVerilog | Language::Vhdl)
                    );
                    if hdl && !sources.iter().any(|s| s.path == path) {
                        sources.push(ProjectSource {
                            path,
                            library: group.library.clone(),
                        });
                    }
                }
            }
        }
        if sources.is_empty() {
            return None;
        }
        Some(Project {
            origin: ProjectOrigin::Declared {
                name: self.name.clone(),
            },
            top: self.top.clone(),
            sources,
            include_dirs: self
                .include_dirs
                .iter()
                .filter_map(|d| RepoPath::new(d.as_str()).ok())
                .collect(),
            defines: self
                .defines
                .iter()
                .map(|d| match d.split_once('=') {
                    Some((n, v)) => Define {
                        name: n.to_owned(),
                        value: Some(v.to_owned()),
                    },
                    None => Define {
                        name: d.clone(),
                        value: None,
                    },
                })
                .collect(),
        })
    }
}

/// Whether the repository path `path` matches `pattern`.
#[must_use]
pub fn matches(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.split('/').collect();
    let segs: Vec<&str> = path.split('/').collect();
    match_segments(&pat, &segs)
}

fn match_segments(pat: &[&str], segs: &[&str]) -> bool {
    match pat.split_first() {
        None => segs.is_empty(),
        Some((&"**", rest)) => (0..=segs.len()).any(|i| match_segments(rest, &segs[i..])),
        Some((p, rest)) => segs
            .split_first()
            .is_some_and(|(s, tail)| match_segment(p, s) && match_segments(rest, tail)),
    }
}

fn match_segment(pat: &str, seg: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let s: Vec<char> = seg.chars().collect();
    // Iterative wildcard matching with backtracking to the last `*`.
    let (mut i, mut j) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_segments() {
        assert!(matches("rtl/*.vhd", "rtl/a.vhd"));
        assert!(!matches("rtl/*.vhd", "rtl/sub/a.vhd"));
        assert!(matches("rtl/**/*.vhd", "rtl/sub/x/a.vhd"));
        assert!(matches("rtl/**/*.vhd", "rtl/a.vhd"));
        assert!(matches("a/neorv32_?mem.*.vhd", "a/neorv32_imem.ice40.vhd"));
        assert!(!matches("a/*.v", "a/b.vhd"));
    }

    #[test]
    fn a_declared_build_from_the_configuration() {
        let toml = r#"
            project = "neorv32-setups"
            name = "osflow iCEBreaker"
            top = "top"
            defines = ["X=1"]
            [[files]]
            library = "neorv32"
            paths = ["core/*.vhd", "osflow/ice40/*mem*.vhd"]
            exclude = ["core/neorv32_imem.vhd"]
            [[files]]
            paths = ["osflow/board_tops/top.vhd", "osflow/README.md"]
        "#;
        let b: Build = toml::from_str(toml).unwrap();
        b.validate().unwrap();
        let present = [
            "core/neorv32_top.vhd",
            "core/neorv32_imem.vhd",
            "osflow/ice40/neorv32_imem.ice40.vhd",
            "osflow/board_tops/top.vhd",
            "osflow/README.md",
        ];
        let p = b.project(&present).unwrap();
        let got: Vec<(&str, Option<&str>)> = p
            .sources
            .iter()
            .map(|s| (s.path.as_str(), s.library.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("core/neorv32_top.vhd", Some("neorv32")),
                ("osflow/ice40/neorv32_imem.ice40.vhd", Some("neorv32")),
                ("osflow/board_tops/top.vhd", None),
            ]
        );
        assert_eq!(p.defines[0].value.as_deref(), Some("1"));
        assert_eq!(b.project(&["other/x.vhd"]), None);
    }

    #[test]
    fn patterns_must_stay_in_the_repository() {
        let mut b: Build =
            toml::from_str("project = \"p\"\nname = \"n\"\n[[files]]\npaths = [\"../x.vhd\"]\n")
                .unwrap();
        assert!(b.validate().is_err());
        b.files[0].paths = vec!["/etc/x".to_owned()];
        assert!(b.validate().is_err());
        b.files[0].paths = vec!["ok/*.vhd".to_owned()];
        assert!(b.validate().is_ok());
    }
}
