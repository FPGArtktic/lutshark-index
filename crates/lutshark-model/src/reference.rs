// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! References: a use of a symbol at a location.

use serde::{Deserialize, Serialize};

use crate::{Confidence, Location, Provenance, SymbolId};

/// How the location relates to the target symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReferenceKind {
    /// The target module/entity/component is instantiated here.
    Instantiation,
    /// The target net is driven here (assignment, output port connection).
    Drive,
    /// The target net or variable is read here.
    Read,
    /// The target net is connected to an instance port here.
    PortConnection,
    /// The target file is pulled in here (`` `include ``, `source`).
    Include,
    /// The target port, net or instance is constrained here (SDC/QSF).
    Constraint,
    /// The target is exported from a Platform Designer system here.
    Export,
    /// Any other use, for example a package import.
    Use,
}

/// What a reference points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ReferenceTarget {
    /// A symbol known to the index.
    Symbol {
        /// Id of the target symbol. It may belong to another frontend.
        id: SymbolId,
    },
    /// The target could not be resolved; only the name as written in the
    /// source is known.
    Unresolved {
        /// Name or pattern as written in the source.
        name: String,
    },
}

/// A use of a symbol at a location.
///
/// Invariant (checked by [`crate::FrontendOutput::validate`]):
/// `target` is [`ReferenceTarget::Unresolved`] if and only if `confidence`
/// is [`Confidence::Unresolved`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    /// Kind of relation.
    pub kind: ReferenceKind,
    /// Where the reference occurs.
    pub location: Location,
    /// What it points at.
    pub target: ReferenceTarget,
    /// How much the link can be trusted.
    pub confidence: Confidence,
    /// Frontend-specific detail shown to the auditor, for example the SDC
    /// command (`set_false_path`) for a [`ReferenceKind::Constraint`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Who produced this reference, from which commit.
    pub provenance: Provenance,
}

impl Reference {
    /// Whether the target and the confidence agree (see the type-level
    /// invariant).
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        matches!(self.target, ReferenceTarget::Unresolved { .. })
            == (self.confidence == Confidence::Unresolved)
    }
}
