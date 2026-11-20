// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Provenance: who produced a fact, and from which commit.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ModelError;

/// A full git object id: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
///
/// Abbreviated ids are rejected so that a stored fact always names exactly
/// one commit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CommitId(String);

impl CommitId {
    /// Validates and wraps a commit id.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidCommitId`] unless `id` consists of
    /// exactly 40 or 64 lowercase hexadecimal digits.
    pub fn new(id: impl Into<String>) -> Result<Self, ModelError> {
        let id = id.into();
        let hex = id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if hex && matches!(id.len(), 40 | 64) {
            Ok(Self(id))
        } else {
            Err(ModelError::InvalidCommitId(id))
        }
    }

    /// The full id as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The conventional 12-character abbreviation, for display only.
    #[must_use]
    pub fn short(&self) -> &str {
        &self.0[..12]
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for CommitId {
    type Error = ModelError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<CommitId> for String {
    fn from(value: CommitId) -> Self {
        value.0
    }
}

/// Where a symbol or reference came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Provenance {
    /// Name of the frontend, for example `hdl-verilog`.
    pub frontend: String,
    /// Version of the frontend (and of its backend, if any).
    pub frontend_version: String,
    /// Commit of the indexed repository the fact was derived from.
    pub commit: CommitId,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA1: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn accepts_full_ids() {
        let id = CommitId::new(SHA1).unwrap();
        assert_eq!(id.short(), "0123456789ab");
        assert!(CommitId::new("a".repeat(64)).is_ok());
    }

    #[test]
    fn rejects_abbreviated_or_malformed_ids() {
        for bad in [
            "",
            "0123456789ab",
            &SHA1.to_uppercase(),
            &format!("{}g", &SHA1[..39]),
        ] {
            assert!(CommitId::new(bad).is_err(), "{bad:?}");
        }
        assert!(serde_json::from_str::<CommitId>("\"abc\"").is_err());
    }
}
