// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! VHDL frontend.
//!
//! The recommended backend is `vhdl_lang` (`rust_hdl`). It is not integrated
//! yet: this frontend accepts VHDL files and reports every one of them as
//! skipped, so that the coverage report shows the gap instead of hiding it.
//!
//! No backend-specific type may leave this crate: the only output is
//! [`lutshark_model::FrontendOutput`].

use lutshark_model::{
    Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, Language, RepoPath,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "hdl-vhdl";

/// Reason recorded for every file while no backend exists.
pub const NOT_IMPLEMENTED: &str = "not implemented: VHDL backend not integrated yet";

/// The VHDL frontend.
#[derive(Debug, Clone, Default)]
pub struct VhdlFrontend;

impl VhdlFrontend {
    /// Creates the frontend.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Frontend for VhdlFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: format!("{} (no backend)", env!("CARGO_PKG_VERSION")),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        Language::from_path(path) == Some(Language::Vhdl)
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        Ok(FrontendOutput::skip_all(
            self.info(),
            input,
            NOT_IMPLEMENTED,
        ))
    }
}
