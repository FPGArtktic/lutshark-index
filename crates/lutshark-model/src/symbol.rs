// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Symbols: named things declared somewhere in the repository.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Language, Location, ModelError, Provenance};

/// Identifier of a symbol, unique within one [`crate::FrontendOutput`].
///
/// The format is chosen by the frontend (for example
/// `verilog:module:uart_tx` or `verilog:net:uart_tx.tx_bit`). It is opaque
/// to every other crate; only equality matters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SymbolId(String);

impl SymbolId {
    /// Validates and wraps a symbol id.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidSymbolId`] if `id` is empty or contains
    /// control characters.
    pub fn new(id: impl Into<String>) -> Result<Self, ModelError> {
        let id = id.into();
        if id.is_empty() || id.chars().any(char::is_control) {
            return Err(ModelError::InvalidSymbolId(id));
        }
        Ok(Self(id))
    }

    /// The id as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SymbolId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for SymbolId {
    type Error = ModelError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SymbolId> for String {
    fn from(value: SymbolId) -> Self {
        value.0
    }
}

/// What kind of thing a symbol is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SymbolKind {
    /// Verilog/SystemVerilog module.
    Module,
    /// SystemVerilog interface.
    Interface,
    /// SystemVerilog or VHDL package.
    Package,
    /// VHDL entity.
    Entity,
    /// VHDL architecture.
    Architecture,
    /// Module or entity port; for the top level, a device pin.
    Port,
    /// Net, wire or VHDL signal.
    Net,
    /// Variable or `reg`.
    Variable,
    /// Parameter, localparam or generic; C/C++ enumerator.
    Parameter,
    /// Instance of a module, entity or component.
    Instance,
    /// Function or task; C/C++ function or method definition.
    Function,
    /// Preprocessor macro (`` `define ``, `#define`).
    Macro,
    /// Type name: C/C++ `struct`, `union`, `enum`, `class` or `typedef`.
    Type,
    /// Clock created by an SDC command.
    Clock,
    /// Device pin named by a location assignment
    /// (`set_location_assignment PIN_A8 -to led[0]`).
    Pin,
    /// Platform Designer system.
    QsysSystem,
    /// Platform Designer component or IP instance.
    QsysComponent,
    /// Interface of a Platform Designer component.
    QsysInterface,
}

/// A named declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    /// Identifier, unique within the frontend output.
    pub id: SymbolId,
    /// Name as written in the source.
    pub name: String,
    /// Kind of declaration.
    pub kind: SymbolKind,
    /// Source language of the declaration.
    pub language: Language,
    /// Where the symbol is declared.
    pub location: Location,
    /// Enclosing symbol (for example the module of a port), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<SymbolId>,
    /// Who produced this symbol, from which commit.
    pub provenance: Provenance,
}
