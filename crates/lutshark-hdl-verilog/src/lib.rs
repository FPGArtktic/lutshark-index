// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Verilog and SystemVerilog frontend.
//!
//! The parsing backend is not chosen yet (ADR-0003: slang as a helper
//! process or sv-parser in process). Until it is, this frontend accepts
//! Verilog and SystemVerilog files and reports every one of them as
//! skipped, so that the coverage report shows the gap instead of hiding it.
//!
//! Whatever backend is chosen must stay behind a Cargo feature of this
//! crate, and no backend-specific type may leave it: the only output is
//! [`lutshark_model::FrontendOutput`].

use lutshark_model::{
    Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, Language, RepoPath,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "hdl-verilog";

/// Reason recorded for every file while no backend exists.
pub const NOT_IMPLEMENTED: &str = "not implemented: SystemVerilog backend not chosen (ADR-0003)";

/// The Verilog/SystemVerilog frontend.
#[derive(Debug, Clone, Default)]
pub struct VerilogFrontend;

impl VerilogFrontend {
    /// Creates the frontend.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Frontend for VerilogFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: format!("{} (no backend)", env!("CARGO_PKG_VERSION")),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        matches!(
            Language::from_path(path),
            Some(Language::Verilog | Language::SystemVerilog)
        )
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        Ok(FrontendOutput::skip_all(
            self.info(),
            input,
            NOT_IMPLEMENTED,
        ))
    }
}
