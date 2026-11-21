// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Source languages that appear in Quartus projects.

use serde::{Deserialize, Serialize};

use crate::RepoPath;

/// The language of a source file.
///
/// Detection by file name is a convenience for routing files to frontends;
/// it is not a claim about the content. A frontend that finds a file is not
/// what its name suggests reports that in the coverage report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Language {
    /// Verilog-2005 (`.v`, `.vh`).
    Verilog,
    /// SystemVerilog (`.sv`, `.svh`).
    SystemVerilog,
    /// VHDL (`.vhd`, `.vhdl`).
    Vhdl,
    /// Synopsys Design Constraints as used by the Quartus timing analyser.
    Sdc,
    /// Quartus Settings File.
    Qsf,
    /// Quartus IP file list (`.qip`), a Tcl script.
    Qip,
    /// Platform Designer component description (`*_hw.tcl`).
    HwTcl,
    /// Any other Tcl script.
    Tcl,
    /// Platform Designer system (`.qsys`, XML).
    Qsys,
    /// Platform Designer IP variation (`.ip`, XML).
    Ip,
    /// C (`.c`, `.h`): HLS sources, Nios II/V and HPS software.
    C,
    /// C++ (`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`).
    Cpp,
}

impl Language {
    /// Guesses the language from the file name.
    ///
    /// Returns `None` for files lutshark-index does not index.
    #[must_use]
    pub fn from_path(path: &RepoPath) -> Option<Self> {
        let name = path.file_name().to_ascii_lowercase();
        if name.ends_with("_hw.tcl") {
            return Some(Self::HwTcl);
        }
        let (_, ext) = name.rsplit_once('.')?;
        Some(match ext {
            "v" | "vh" | "vlg" | "verilog" => Self::Verilog,
            "sv" | "svh" => Self::SystemVerilog,
            "vhd" | "vhdl" => Self::Vhdl,
            "sdc" => Self::Sdc,
            "qsf" => Self::Qsf,
            "qip" => Self::Qip,
            "tcl" => Self::Tcl,
            "qsys" => Self::Qsys,
            "ip" => Self::Ip,
            // A `.h` header may be C++ as well; the lexical index treats
            // both alike.
            "c" | "h" => Self::C,
            "cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" => Self::Cpp,
            _ => return None,
        })
    }

    /// Whether files in this language are Tcl scripts that may only be
    /// evaluated inside the sandboxed interpreter (`lutshark-tcl`).
    #[must_use]
    pub fn is_tcl_based(self) -> bool {
        matches!(
            self,
            Self::Sdc | Self::Qsf | Self::Qip | Self::HwTcl | Self::Tcl
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(p: &str) -> Option<Language> {
        Language::from_path(&RepoPath::new(p).unwrap())
    }

    #[test]
    fn detects_languages_by_name() {
        assert_eq!(lang("rtl/top.v"), Some(Language::Verilog));
        assert_eq!(lang("rtl/pkg.SV"), Some(Language::SystemVerilog));
        assert_eq!(lang("rtl/core.vhd"), Some(Language::Vhdl));
        assert_eq!(lang("top.sdc"), Some(Language::Sdc));
        assert_eq!(lang("top.qsf"), Some(Language::Qsf));
        assert_eq!(lang("ip/uart_hw.tcl"), Some(Language::HwTcl));
        assert_eq!(lang("scripts/build.tcl"), Some(Language::Tcl));
        assert_eq!(lang("soc.qsys"), Some(Language::Qsys));
        assert_eq!(lang("ip/pll.ip"), Some(Language::Ip));
        assert_eq!(lang("sw/main.c"), Some(Language::C));
        assert_eq!(lang("sw/system.h"), Some(Language::C));
        assert_eq!(lang("hls/fir.cpp"), Some(Language::Cpp));
        assert_eq!(lang("hls/fir.HPP"), Some(Language::Cpp));
        assert_eq!(lang("README"), None);
        assert_eq!(lang("doc.pdf"), None);
    }

    #[test]
    fn tcl_based_languages_are_flagged() {
        assert!(Language::Sdc.is_tcl_based());
        assert!(Language::HwTcl.is_tcl_based());
        assert!(!Language::Verilog.is_tcl_based());
        assert!(!Language::Qsys.is_tcl_based());
        assert!(!Language::C.is_tcl_based());
    }
}
