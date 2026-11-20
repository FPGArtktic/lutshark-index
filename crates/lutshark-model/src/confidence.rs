// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Confidence levels of references.

use std::fmt;

use serde::{Deserialize, Serialize};

/// How much an auditor can trust a reference.
///
/// The ordering is by trust: `Unresolved < Heuristic < Resolved < Exact`.
/// A frontend must never upgrade a confidence level without a semantic
/// reason, and consumers must display the level next to every reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// The target could not be determined. The reference is reported with
    /// the name as written in the source, never hidden.
    Unresolved,
    /// The target was chosen by a heuristic (for example name matching
    /// without elaboration). It may be wrong.
    Heuristic,
    /// The target was found by semantic resolution (scoping, library
    /// mapping, parameter evaluation) that the frontend fully understood.
    Resolved,
    /// The relation is stated literally in the source at this location
    /// (for example `set_location_assignment PIN_A1 -to clk`).
    Exact,
}

impl Confidence {
    /// All levels, from least to most trusted.
    pub const ALL: [Self; 4] = [
        Self::Unresolved,
        Self::Heuristic,
        Self::Resolved,
        Self::Exact,
    ];

    /// Stable lowercase name, as used in JSON and in the UI.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unresolved => "unresolved",
            Self::Heuristic => "heuristic",
            Self::Resolved => "resolved",
            Self::Exact => "exact",
        }
    }
}

impl fmt::Display for Confidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_is_by_trust() {
        assert!(Confidence::Unresolved < Confidence::Heuristic);
        assert!(Confidence::Heuristic < Confidence::Resolved);
        assert!(Confidence::Resolved < Confidence::Exact);
        let mut sorted = Confidence::ALL;
        sorted.sort();
        assert_eq!(sorted, Confidence::ALL);
    }

    #[test]
    fn serialises_as_lowercase_name() {
        for c in Confidence::ALL {
            let json = serde_json::to_string(&c).unwrap();
            assert_eq!(json, format!("\"{}\"", c.as_str()));
        }
    }
}
