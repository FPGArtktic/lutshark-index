// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Command tables: the safe Tcl core and the Quartus substitute commands.
//!
//! Changing either table changes what hostile scripts can do and needs
//! maintainer approval (two reviewers for this crate, see `MAINTAINERS`).

/// The Tcl dialect a file is written in; selects the substitute commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dialect {
    /// Synopsys Design Constraints (Timing Analyzer).
    Sdc,
    /// Quartus Settings File.
    Qsf,
    /// Quartus IP file list.
    Qip,
    /// Platform Designer component description.
    HwTcl,
}

/// A Quartus command replaced by a recorder inside the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubstituteCommand {
    /// Command name as called by scripts.
    pub name: &'static str,
    /// Dialects in which the command is available.
    pub dialects: &'static [Dialect],
    /// Whether the substitute returns a collection handle that other
    /// commands consume (for example `get_ports`).
    pub returns_collection: bool,
    /// What the recorded call means for the index.
    pub summary: &'static str,
}

const SDC: &[Dialect] = &[Dialect::Sdc];
const QSF: &[Dialect] = &[Dialect::Qsf];
const QSF_QIP: &[Dialect] = &[Dialect::Qsf, Dialect::Qip];
const HW: &[Dialect] = &[Dialect::HwTcl];

const fn sub(
    name: &'static str,
    dialects: &'static [Dialect],
    returns_collection: bool,
    summary: &'static str,
) -> SubstituteCommand {
    SubstituteCommand {
        name,
        dialects,
        returns_collection,
        summary,
    }
}

/// Quartus commands that are replaced by recorders.
pub const SUBSTITUTE_COMMANDS: &[SubstituteCommand] = &[
    // SDC: object queries.
    sub("get_ports", SDC, true, "collection of top-level ports"),
    sub("get_pins", SDC, true, "collection of cell pins"),
    sub("get_nets", SDC, true, "collection of nets"),
    sub("get_cells", SDC, true, "collection of cells"),
    sub("get_registers", SDC, true, "collection of registers"),
    sub("get_keepers", SDC, true, "collection of keepers"),
    sub("get_clocks", SDC, true, "collection of clocks"),
    sub("all_registers", SDC, true, "collection of all registers"),
    // SDC: constraints.
    sub("create_clock", SDC, false, "defines a clock on ports/pins"),
    sub(
        "create_generated_clock",
        SDC,
        false,
        "defines a derived clock",
    ),
    sub("derive_pll_clocks", SDC, false, "derives PLL output clocks"),
    sub(
        "derive_clock_uncertainty",
        SDC,
        false,
        "derives uncertainty",
    ),
    sub(
        "set_clock_groups",
        SDC,
        false,
        "declares clock relationships",
    ),
    sub("set_clock_uncertainty", SDC, false, "clock uncertainty"),
    sub("set_clock_latency", SDC, false, "clock latency"),
    sub("set_input_delay", SDC, false, "input delay on ports"),
    sub("set_output_delay", SDC, false, "output delay on ports"),
    sub("set_false_path", SDC, false, "excludes paths from timing"),
    sub("set_multicycle_path", SDC, false, "multicycle exception"),
    sub("set_max_delay", SDC, false, "maximum delay exception"),
    sub("set_min_delay", SDC, false, "minimum delay exception"),
    sub("set_max_skew", SDC, false, "maximum skew constraint"),
    // QSF / QIP.
    sub(
        "set_location_assignment",
        QSF,
        false,
        "assigns a pin location",
    ),
    sub(
        "set_instance_assignment",
        QSF,
        false,
        "per-instance setting",
    ),
    sub(
        "set_global_assignment",
        QSF_QIP,
        false,
        "project setting or file",
    ),
    sub("set_parameter", QSF, false, "parameter override"),
    // Platform Designer components.
    sub("package", HW, false, "only `package require -exact qsys`"),
    sub("set_module_property", HW, false, "component property"),
    sub("add_parameter", HW, false, "component parameter"),
    sub("set_parameter_property", HW, false, "parameter property"),
    sub("add_fileset", HW, false, "fileset declaration"),
    sub(
        "set_fileset_property",
        HW,
        false,
        "fileset property, e.g. its top-level module",
    ),
    sub("add_fileset_file", HW, false, "HDL file of the component"),
    sub("add_interface", HW, false, "component interface"),
    sub("set_interface_property", HW, false, "interface property"),
    sub(
        "set_interface_assignment",
        HW,
        false,
        "interface assignment, e.g. embedded-software settings",
    ),
    sub(
        "add_interface_port",
        HW,
        false,
        "maps an interface signal to an HDL port",
    ),
    sub(
        "set_port_property",
        HW,
        false,
        "HDL port property, e.g. its VHDL type or termination",
    ),
];

/// Core Tcl commands available in the sandbox: a subset of what a Tcl safe
/// interpreter offers, without any command that touches files, processes,
/// the network, other interpreters or the event loop. `file` offers only
/// `file join`, which joins path strings and never touches the file system
/// (approved by the owner for the file lists of QSF/QIP files); every other
/// `file` subcommand is refused.
pub const CORE_SAFE_COMMANDS: &[&str] = &[
    "append", "array", "break", "catch", "concat", "continue", "dict", "error", "expr", "file",
    "for", "foreach", "format", "if", "incr", "join", "lappend", "lassign", "lindex", "linsert",
    "list", "llength", "lrange", "lrepeat", "lreplace", "lreverse", "lsearch", "lset", "lsort",
    "proc", "regexp", "regsub", "return", "scan", "set", "split", "string", "subst", "switch",
    "unset", "upvar", "variable", "while",
];

impl SubstituteCommand {
    /// Looks up a substitute command by name.
    #[must_use]
    pub fn find(name: &str) -> Option<&'static SubstituteCommand> {
        SUBSTITUTE_COMMANDS.iter().find(|c| c.name == name)
    }

    /// Whether the command is available in `dialect`.
    #[must_use]
    pub fn applies_to(&self, dialect: Dialect) -> bool {
        self.dialects.contains(&dialect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn tables_have_no_duplicates_or_overlap() {
        let subs: BTreeSet<_> = SUBSTITUTE_COMMANDS.iter().map(|c| c.name).collect();
        assert_eq!(subs.len(), SUBSTITUTE_COMMANDS.len());
        let core: BTreeSet<_> = CORE_SAFE_COMMANDS.iter().copied().collect();
        assert_eq!(core.len(), CORE_SAFE_COMMANDS.len());
        assert_eq!(subs.intersection(&core).count(), 0);
    }

    #[test]
    fn no_dangerous_command_is_listed() {
        for bad in [
            "exec",
            "open",
            "close",
            "socket",
            "source",
            "load",
            "cd",
            "pwd",
            "glob",
            "interp",
            "exit",
            "after",
            "vwait",
            "update",
            "fconfigure",
            "puts",
            "gets",
            "read",
            "eval",
            "uplevel",
            "namespace",
            "rename",
            "trace",
            "info",
        ] {
            assert!(!CORE_SAFE_COMMANDS.contains(&bad), "{bad}");
            assert!(SubstituteCommand::find(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn every_dialect_has_commands() {
        for d in [Dialect::Sdc, Dialect::Qsf, Dialect::Qip, Dialect::HwTcl] {
            assert!(SUBSTITUTE_COMMANDS.iter().any(|c| c.applies_to(d)), "{d:?}");
        }
    }

    #[test]
    fn reference_scenario_commands_are_substituted() {
        for name in [
            "set_location_assignment",
            "set_instance_assignment",
            "create_clock",
            "set_input_delay",
            "set_false_path",
            "add_interface_port",
        ] {
            assert!(SubstituteCommand::find(name).is_some(), "{name}");
        }
    }
}
