// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Build projects: which HDL files are compiled together.
//!
//! A repository often holds several Quartus projects, and each compiles
//! its own list of files, with its own include directories, macros and
//! VHDL libraries. Two projects may define the same module differently.
//! A [`Project`] is what the indexer learned from a project file (a QSF
//! and the QIP files it pulls in) so that the HDL frontends can compile
//! each project on its own instead of the whole commit at once.
//!
//! Paths are repository paths; files a project names that are not in the
//! commit are left out by whoever builds the project.

use serde::{Deserialize, Serialize};

use crate::RepoPath;

/// One HDL source of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSource {
    /// The file.
    pub path: RepoPath,
    /// VHDL library the file is compiled into (`-library`); `None` means
    /// the default library `work`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

/// A preprocessor macro of a project (`VERILOG_MACRO "NAME=VALUE"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Define {
    /// Macro name.
    pub name: String,
    /// Value, if one is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// A build project described by a project file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The project file (a Quartus QSF).
    pub file: RepoPath,
    /// Top-level entity or module, if the project names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
    /// HDL sources, in the order the project file lists them.
    pub sources: Vec<ProjectSource>,
    /// Include directories (`SEARCH_PATH`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_dirs: Vec<RepoPath>,
    /// Macros (`VERILOG_MACRO`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defines: Vec<Define>,
}

impl Project {
    /// Whether `path` is one of the project's sources.
    #[must_use]
    pub fn contains(&self, path: &RepoPath) -> bool {
        self.sources.iter().any(|s| &s.path == path)
    }
}
