// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The sandbox policy and its validation.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

use crate::commands::{CORE_SAFE_COMMANDS, SUBSTITUTE_COMMANDS};

/// Upper bound for [`SandboxPolicy::time_limit`], whatever the configuration
/// says.
pub const MAX_TIME_LIMIT: Duration = Duration::from_secs(60);

/// Upper bound for [`SandboxPolicy::memory_limit_bytes`] (1 GiB), whatever
/// the configuration says.
pub const MAX_MEMORY_LIMIT_BYTES: u64 = 1 << 30;

/// Limits under which a Tcl script is evaluated.
///
/// There is deliberately no field to enable network access: the sandbox
/// never has it ([`SandboxPolicy::network_allowed`] is always `false`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxPolicy {
    /// Absolute directories the script may read below (read only). Empty
    /// means no file access at all.
    pub read_only_roots: Vec<PathBuf>,
    /// Wall-clock limit for one script.
    pub time_limit: Duration,
    /// Memory limit for the interpreter.
    pub memory_limit_bytes: u64,
    /// Commands the script may call. Every entry must be in
    /// [`CORE_SAFE_COMMANDS`] or [`SUBSTITUTE_COMMANDS`].
    pub allowed_commands: BTreeSet<String>,
}

impl Default for SandboxPolicy {
    /// No file access, 10 s, 256 MiB, all safe and substitute commands.
    fn default() -> Self {
        Self {
            read_only_roots: Vec::new(),
            time_limit: Duration::from_secs(10),
            memory_limit_bytes: 256 << 20,
            allowed_commands: CORE_SAFE_COMMANDS
                .iter()
                .copied()
                .chain(SUBSTITUTE_COMMANDS.iter().map(|c| c.name))
                .map(str::to_owned)
                .collect(),
        }
    }
}

/// Why a policy was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PolicyViolation {
    /// The time limit is zero or above [`MAX_TIME_LIMIT`].
    #[error("time limit {0:?} out of range")]
    TimeLimit(Duration),
    /// The memory limit is zero or above [`MAX_MEMORY_LIMIT_BYTES`].
    #[error("memory limit {0} bytes out of range")]
    MemoryLimit(u64),
    /// A read-only root is not an absolute path.
    #[error("read-only root {0:?} is not absolute")]
    RelativeRoot(PathBuf),
    /// The allow-list contains a command that is neither safe nor a
    /// substitute command.
    #[error("command {0:?} is not allowed in the sandbox")]
    ForbiddenCommand(String),
}

impl SandboxPolicy {
    /// Network access is never allowed.
    #[must_use]
    pub fn network_allowed(&self) -> bool {
        false
    }

    /// Checks the policy against the hard limits and the known command
    /// sets.
    ///
    /// # Errors
    ///
    /// Returns the first [`PolicyViolation`] found.
    pub fn validate(&self) -> Result<(), PolicyViolation> {
        if self.time_limit.is_zero() || self.time_limit > MAX_TIME_LIMIT {
            return Err(PolicyViolation::TimeLimit(self.time_limit));
        }
        if self.memory_limit_bytes == 0 || self.memory_limit_bytes > MAX_MEMORY_LIMIT_BYTES {
            return Err(PolicyViolation::MemoryLimit(self.memory_limit_bytes));
        }
        if let Some(root) = self.read_only_roots.iter().find(|r| !r.is_absolute()) {
            return Err(PolicyViolation::RelativeRoot(root.clone()));
        }
        for cmd in &self.allowed_commands {
            let known = CORE_SAFE_COMMANDS.contains(&cmd.as_str())
                || SUBSTITUTE_COMMANDS.iter().any(|c| c.name == cmd);
            if !known {
                return Err(PolicyViolation::ForbiddenCommand(cmd.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_is_valid_and_offline() {
        let p = SandboxPolicy::default();
        assert_eq!(p.validate(), Ok(()));
        assert!(!p.network_allowed());
        assert_eq!(p.read_only_roots, Vec::<PathBuf>::new());
    }

    #[test]
    fn dangerous_commands_are_rejected() {
        // `file` is allowed but offers only `file join` (string-only); its
        // other subcommands are refused by the interpreter itself.
        for cmd in [
            "exec", "open", "socket", "source", "load", "cd", "glob", "interp", "exit",
        ] {
            let mut p = SandboxPolicy::default();
            p.allowed_commands.insert(cmd.into());
            assert_eq!(
                p.validate(),
                Err(PolicyViolation::ForbiddenCommand(cmd.into())),
                "{cmd}"
            );
        }
    }

    #[test]
    fn limits_are_bounded() {
        let mut p = SandboxPolicy {
            time_limit: Duration::ZERO,
            ..SandboxPolicy::default()
        };
        assert!(p.validate().is_err());
        p.time_limit = MAX_TIME_LIMIT + Duration::from_secs(1);
        assert!(p.validate().is_err());
        p.time_limit = MAX_TIME_LIMIT;
        p.memory_limit_bytes = 0;
        assert!(p.validate().is_err());
        p.memory_limit_bytes = MAX_MEMORY_LIMIT_BYTES + 1;
        assert!(p.validate().is_err());
        p.memory_limit_bytes = MAX_MEMORY_LIMIT_BYTES;
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn roots_must_be_absolute() {
        let p = SandboxPolicy {
            read_only_roots: vec![PathBuf::from("relative/dir")],
            ..SandboxPolicy::default()
        };
        assert!(matches!(
            p.validate(),
            Err(PolicyViolation::RelativeRoot(_))
        ));
    }
}
