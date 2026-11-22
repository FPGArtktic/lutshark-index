// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! VHDL frontend on `vhdl_lang` (`rust_hdl`), ADR-0013.
//!
//! The VHDL files of a commit are analysed per Quartus project and the
//! rest together (ADR-0014, modules `analyse` and `split`), with the standard
//! libraries `std` and `ieee` (IEEE 1076-2008) that ship with lutshark in a
//! read-only directory. Names are resolved by VHDL scoping and visibility
//! rules, so references to declarations in the repository are `resolved`;
//! names `vhdl_lang` cannot resolve (vendor libraries such as `altera_mf`,
//! libraries the design maps elsewhere) are reported as `unresolved` with
//! the analyser's message. A syntax tree walk adds what name resolution
//! alone does not say: whether a use drives a signal or variable
//! (assignment target, output port actual), reads it, or connects it to an
//! instance port.
//!
//! Invariants:
//!
//! * Repository content reaches `vhdl_lang` from memory or, where files
//!   must be mapped into named libraries, from a private (0700) temporary
//!   directory this run writes and removes; nothing is read from the
//!   repository's checkout. Run it in the isolated helper (ADR-0013).
//! * Without the library directory the frontend accepts no file, so VHDL
//!   stays with the lexical index instead of being reported as failed.
//! * A panic inside `vhdl_lang` (repositories are hostile input) is caught
//!   and every VHDL file of the run is reported as failed with the reason.
//! * No backend-specific type leaves this crate: the only output is
//!   [`lutshark_model::FrontendOutput`].

mod analyse;
mod roles;
mod split;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use lutshark_model::{
    CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, Language,
    RepoPath,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "hdl-vhdl";

/// Version of the `vhdl_lang` backend, part of [`FrontendInfo::version`].
pub const BACKEND_VERSION: &str = "vhdl_lang 0.88";

/// Where the container image installs the standard libraries.
pub const INSTALLED_LIBRARIES: &str = "/usr/share/lutshark/vhdl_libraries";

/// The libraries in the source tree, for development builds and tests.
const SOURCE_LIBRARIES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/vhdl_libraries");

/// Reason recorded when `vhdl_lang` panicked.
pub const INTERNAL_ERROR: &str = "the VHDL analyser (vhdl_lang) stopped with an internal error; \
     nothing from the VHDL files of this commit is indexed";

/// The VHDL frontend.
#[derive(Debug, Clone, Default)]
pub struct VhdlFrontend {
    /// Directory with `std/` and `ieee2008/`, if found.
    libraries: Option<PathBuf>,
}

impl VhdlFrontend {
    /// Creates the frontend with the installed libraries, or those of the
    /// source tree in a development build; without either it accepts no
    /// file.
    #[must_use]
    pub fn new() -> Self {
        let libraries = [INSTALLED_LIBRARIES, SOURCE_LIBRARIES]
            .into_iter()
            .map(PathBuf::from)
            .find(|d| has_libraries(d));
        Self { libraries }
    }

    /// Creates the frontend with the libraries in `dir`; `None` if `dir`
    /// does not contain `std/standard.vhd`.
    #[must_use]
    pub fn with_libraries(dir: &Path) -> Option<Self> {
        has_libraries(dir).then(|| Self {
            libraries: Some(dir.to_path_buf()),
        })
    }

    /// The library directory in use, if any.
    #[must_use]
    pub fn libraries(&self) -> Option<&Path> {
        self.libraries.as_deref()
    }
}

fn has_libraries(dir: &Path) -> bool {
    dir.join("std/standard.vhd").is_file()
}

impl Frontend for VhdlFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: format!("{} ({BACKEND_VERSION})", env!("CARGO_PKG_VERSION")),
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        self.libraries.is_some() && Language::from_path(path) == Some(Language::Vhdl)
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        let Some(libraries) = &self.libraries else {
            return Ok(FrontendOutput::skip_all(
                self.info(),
                input,
                "VHDL standard libraries not installed",
            ));
        };
        let info = self.info();
        catch_unwind(AssertUnwindSafe(|| analyse::run(libraries, input, &info))).unwrap_or_else(
            |_| {
                let mut out = FrontendOutput::empty(info, input.commit.clone());
                for f in &input.files {
                    out.coverage.record(
                        f.path.clone(),
                        Language::from_path(&f.path),
                        CoverageStatus::Failed {
                            reason: INTERNAL_ERROR.to_owned(),
                        },
                    );
                }
                Ok(out)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_libraries_no_file_is_accepted() {
        let fe = VhdlFrontend { libraries: None };
        assert!(!fe.accepts(&RepoPath::new("a.vhd").unwrap()));
        assert!(VhdlFrontend::with_libraries(Path::new("/nonexistent")).is_none());
    }

    #[test]
    fn the_source_tree_libraries_are_found_and_only_vhdl_is_accepted() {
        let fe = VhdlFrontend::new();
        assert!(fe.libraries().is_some());
        assert!(fe.accepts(&RepoPath::new("rtl/a.vhd").unwrap()));
        assert!(fe.accepts(&RepoPath::new("rtl/b.vhdl").unwrap()));
        assert!(!fe.accepts(&RepoPath::new("rtl/c.v").unwrap()));
        assert!(fe.info().version.contains("vhdl_lang"));
    }
}
