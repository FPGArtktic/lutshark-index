// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Repository-relative paths and source locations.
//!
//! A [`RepoPath`] is always relative to the root of the indexed repository,
//! uses `/` as separator and never escapes the root. Positions are 1-based,
//! as shown to users (`file:line`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ModelError;

/// A validated path relative to the repository root.
///
/// Invariants: non-empty, no leading or trailing `/`, no empty, `.` or `..`
/// components, no backslash and no NUL byte. Deserialisation enforces the
/// same rules as [`RepoPath::new`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepoPath(String);

impl RepoPath {
    /// Validates `path` and wraps it.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidPath`] if `path` violates one of the
    /// invariants listed on [`RepoPath`].
    pub fn new(path: impl Into<String>) -> Result<Self, ModelError> {
        let path = path.into();
        let reject = |reason| {
            Err(ModelError::InvalidPath {
                path: path.clone(),
                reason,
            })
        };
        if path.is_empty() {
            return reject("empty");
        }
        if path.contains('\0') {
            return reject("contains NUL");
        }
        if path.contains('\\') {
            return reject("contains backslash");
        }
        if path.starts_with('/') {
            return reject("absolute");
        }
        for component in path.split('/') {
            match component {
                "" => return reject("empty component"),
                "." | ".." => return reject("relative component"),
                _ => {}
            }
        }
        Ok(Self(path))
    }

    /// Returns the path as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the last path component.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RepoPath {
    type Error = ModelError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<RepoPath> for String {
    fn from(value: RepoPath) -> Self {
        value.0
    }
}

/// A 1-based line and column in a source file.
///
/// Columns count Unicode scalar values, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawPosition")]
pub struct Position {
    line: u32,
    column: u32,
}

#[derive(Deserialize)]
struct RawPosition {
    line: u32,
    column: u32,
}

impl TryFrom<RawPosition> for Position {
    type Error = ModelError;

    fn try_from(raw: RawPosition) -> Result<Self, Self::Error> {
        Self::new(raw.line, raw.column)
    }
}

impl Position {
    /// Line 1, column 1.
    pub const START: Self = Self { line: 1, column: 1 };

    /// Creates a position.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidPosition`] if `line` or `column` is 0.
    pub fn new(line: u32, column: u32) -> Result<Self, ModelError> {
        if line == 0 || column == 0 {
            return Err(ModelError::InvalidPosition);
        }
        Ok(Self { line, column })
    }

    /// The 1-based line number.
    #[must_use]
    pub fn line(self) -> u32 {
        self.line
    }

    /// The 1-based column number.
    #[must_use]
    pub fn column(self) -> u32 {
        self.column
    }
}

/// A place in the repository: a file and a start position, optionally with
/// an end position (inclusive) for multi-character spans.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Location {
    /// File the location refers to.
    pub path: RepoPath,
    /// First character of the span.
    pub start: Position,
    /// Last character of the span, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Position>,
}

impl Location {
    /// Creates a location without an end position.
    #[must_use]
    pub fn new(path: RepoPath, start: Position) -> Self {
        Self {
            path,
            start,
            end: None,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}",
            self.path,
            self.start.line(),
            self.start.column()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_relative_paths() {
        for ok in ["top.v", "rtl/top.sv", "ip/pll/pll_hw.tcl", "a b/c.vhd"] {
            assert!(RepoPath::new(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn rejects_paths_escaping_the_root() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "./a",
            "a//b",
            "a/",
            "a\\b",
            "a\0b",
        ] {
            assert!(RepoPath::new(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn deserialisation_validates_paths() {
        let err = serde_json::from_str::<RepoPath>("\"../secret\"");
        assert!(err.is_err());
        let ok: RepoPath = serde_json::from_str("\"rtl/top.v\"").unwrap();
        assert_eq!(ok.file_name(), "top.v");
    }

    #[test]
    fn positions_are_one_based() {
        assert!(Position::new(0, 1).is_err());
        assert!(Position::new(1, 0).is_err());
        assert!(serde_json::from_str::<Position>(r#"{"line":0,"column":1}"#).is_err());
        let p = Position::new(3, 7).unwrap();
        assert_eq!((p.line(), p.column()), (3, 7));
    }

    #[test]
    fn location_displays_as_file_line_column() {
        let loc = Location::new(
            RepoPath::new("rtl/top.v").unwrap(),
            Position::new(12, 5).unwrap(),
        );
        assert_eq!(loc.to_string(), "rtl/top.v:12:5");
    }
}
