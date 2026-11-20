// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Errors raised when constructing model values from untrusted input.

use thiserror::Error;

/// A value could not be turned into a model type because it is malformed.
///
/// Repository content is hostile input, so every newtype that wraps a
/// string coming from it validates the string and reports why it was
/// rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    /// The repository-relative path is empty, absolute, contains `..`, `.`,
    /// empty components, backslashes or NUL bytes.
    #[error("invalid repository path {path:?}: {reason}")]
    InvalidPath {
        /// The rejected path.
        path: String,
        /// Why it was rejected.
        reason: &'static str,
    },
    /// The commit id is not a full lowercase hexadecimal SHA-1 or SHA-256.
    #[error("invalid commit id {0:?}: expected 40 or 64 lowercase hex digits")]
    InvalidCommitId(String),
    /// A line or column number is zero; positions are 1-based.
    #[error("invalid position: line and column are 1-based")]
    InvalidPosition,
    /// A symbol id is empty or contains control characters.
    #[error("invalid symbol id {0:?}")]
    InvalidSymbolId(String),
}
