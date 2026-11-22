// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Builds without a Quartus project (ADR-0016).
//!
//! The HDL frontends compile each build on its own (ADR-0014). Quartus
//! projects come from QSF files (`lutshark-tcl`); this crate adds the
//! builds other repositories describe:
//!
//! * [`makefile`]: the Verilog file lists of Makefiles, read statically,
//!   never run;
//! * [`declared`]: builds an administrator declares in the configuration,
//!   for builds that only running the build system would reveal;
//! * [`resolve`]: which file of the commit a path in a build description
//!   means (symbolic links of the repository, letter case).
//!
//! Invariants: nothing here runs a program, touches the file system or
//! the network; repository content is only read as text. Every build
//! records where it was described ([`lutshark_model::ProjectOrigin`]).

pub mod declared;
pub mod makefile;
pub mod resolve;

pub use declared::{Build, BuildFiles};
pub use makefile::{MakeBuild, REASON_GAPS, REASON_READ, is_makefile};
pub use resolve::Resolver;
