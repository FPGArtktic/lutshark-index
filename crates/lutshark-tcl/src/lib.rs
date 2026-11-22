// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Sandboxed evaluation of Tcl-based Quartus files.
//!
//! SDC, QSF, QIP and `_hw.tcl` files are Tcl programs. lutshark-index does
//! not parse them statically: it executes them in an isolated Tcl safe
//! interpreter in which the Quartus commands are replaced by *substitute
//! commands* that only record their arguments and source location
//! (ADR-0002).
//!
//! # Invariants
//!
//! * Repository content is hostile. It is evaluated only through a
//!   [`TclEvaluator`] under a validated [`SandboxPolicy`]: no network, read
//!   only access below the configured roots, time and memory limits, and an
//!   explicit command allow-list. Nothing in this workspace may run `tclsh`,
//!   `quartus_*` or a shell on repository content outside this crate.
//! * The allow-list can only contain commands from [`CORE_SAFE_COMMANDS`]
//!   and [`SUBSTITUTE_COMMANDS`]; [`SandboxPolicy::validate`] rejects
//!   anything else. Extending either list requires maintainer approval.
//!
//! [`SandboxEvaluator`] is the evaluator: a Tcl interpreter written in
//! Rust (ADR-0006) in which exactly the allow-listed commands exist.
//! [`NotImplementedEvaluator`] remains for configurations that must not
//! evaluate Tcl at all.

mod commands;
mod frontend;
mod interp;
mod policy;
mod projects;

pub use commands::{CORE_SAFE_COMMANDS, Dialect, SUBSTITUTE_COMMANDS, SubstituteCommand};
pub use frontend::{
    HW_PORT_DETAIL, HW_TOP_LEVEL_DETAIL, NAME, TOP_LEVEL_DETAIL, TclFrontend, base_name,
    clock_declared, clock_refs, dialect, evaluate_file, location_pin, objects, render,
};
pub use policy::{MAX_MEMORY_LIMIT_BYTES, MAX_TIME_LIMIT, PolicyViolation, SandboxPolicy};
pub use projects::projects;

use lutshark_model::{Location, RepoPath};
use thiserror::Error;

pub use interp::{DEADLINE_CHECK_INTERVAL, MAX_DEPTH, STEPS_PER_SECOND};

/// A Tcl-based file to evaluate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TclScript {
    /// Repository-relative path, used for locations in the result.
    pub path: RepoPath,
    /// Which substitute commands apply.
    pub dialect: Dialect,
    /// Script text.
    pub source: String,
}

/// One call of a substitute command observed during evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRecord {
    /// Command name, for example `set_location_assignment`.
    pub command: String,
    /// Arguments after Tcl substitution, as strings.
    pub args: Vec<String>,
    /// Where the call appears in the source: the first word of the
    /// command, also inside loop and procedure bodies.
    pub location: Location,
    /// Call sites of the enclosing procedure calls, outermost first; empty
    /// for calls at the top level of the script.
    pub via: Vec<Location>,
}

/// Everything recorded while evaluating one script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evaluation {
    /// Substitute command calls in evaluation order.
    pub records: Vec<CommandRecord>,
    /// Commands the script called that are neither safe nor substituted.
    /// They were not executed; the file is reported as partially indexed.
    pub unknown_commands: Vec<(String, Location)>,
    /// Tcl errors (message and location of the innermost command). An error
    /// aborts only the top-level command it occurred in; evaluation
    /// continues with the next one.
    pub errors: Vec<(String, Location)>,
}

/// Failure to evaluate a script.
#[derive(Debug, Error)]
pub enum TclError {
    /// No interpreter is available in this build.
    #[error("Tcl evaluation is not implemented")]
    NotImplemented,
    /// The policy is not acceptable; nothing was executed.
    #[error("sandbox policy rejected: {0}")]
    Policy(#[from] PolicyViolation),
    /// The script exceeded the time limit and was stopped.
    #[error("time limit exceeded")]
    Timeout,
    /// The script exceeded the memory limit and was stopped.
    #[error("memory limit exceeded")]
    MemoryLimit,
    /// The interpreter itself failed (a bug, never caused by the script's
    /// semantics); nothing is reported for the script.
    #[error("internal interpreter failure: {0}")]
    Internal(String),
    /// The script raised a Tcl error.
    #[error("Tcl error at {location}: {message}")]
    Script {
        /// Error message from the interpreter.
        message: String,
        /// Where the error was raised.
        location: Location,
    },
}

/// Evaluates Tcl-based files inside a sandbox.
pub trait TclEvaluator: Send + Sync {
    /// Evaluates `script` under `policy`.
    ///
    /// Implementations must call [`SandboxPolicy::validate`] before
    /// executing anything.
    ///
    /// # Errors
    ///
    /// Returns [`TclError`] if the policy is invalid, a limit is exceeded,
    /// the script fails, or no interpreter is available.
    fn evaluate(&self, script: &TclScript, policy: &SandboxPolicy) -> Result<Evaluation, TclError>;
}

/// Evaluator used until the sandboxed interpreter exists. It validates the
/// policy and then refuses to evaluate anything.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotImplementedEvaluator;

impl TclEvaluator for NotImplementedEvaluator {
    fn evaluate(
        &self,
        _script: &TclScript,
        policy: &SandboxPolicy,
    ) -> Result<Evaluation, TclError> {
        policy.validate()?;
        Err(TclError::NotImplemented)
    }
}

/// Stack size of the evaluation thread. Nesting is bounded by
/// [`MAX_DEPTH`]; this leaves ample room for it in debug builds.
const EVAL_STACK_BYTES: usize = 64 << 20;

/// The sandboxed Tcl interpreter.
///
/// Evaluation runs on a dedicated thread with a large stack (nesting is
/// bounded by [`MAX_DEPTH`]); the calling thread waits for it.
#[derive(Debug, Clone, Copy, Default)]
pub struct SandboxEvaluator;

impl TclEvaluator for SandboxEvaluator {
    fn evaluate(&self, script: &TclScript, policy: &SandboxPolicy) -> Result<Evaluation, TclError> {
        policy.validate()?;
        std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name("lutshark-tcl".into())
                .stack_size(EVAL_STACK_BYTES)
                .spawn_scoped(scope, || interp::run(script, policy))
                .map_err(|e| TclError::Internal(format!("cannot start interpreter: {e}")))?;
            handle
                .join()
                .map_err(|_| TclError::Internal("interpreter thread failed".into()))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script() -> TclScript {
        TclScript {
            path: RepoPath::new("top.sdc").unwrap(),
            dialect: Dialect::Sdc,
            source: "create_clock -period 10 [get_ports clk]\n".into(),
        }
    }

    #[test]
    fn stub_refuses_to_evaluate() {
        let r = NotImplementedEvaluator.evaluate(&script(), &SandboxPolicy::default());
        assert!(matches!(r, Err(TclError::NotImplemented)));
    }

    #[test]
    fn stub_checks_policy_first() {
        let mut policy = SandboxPolicy::default();
        policy.allowed_commands.insert("exec".into());
        let r = NotImplementedEvaluator.evaluate(&script(), &policy);
        assert!(matches!(r, Err(TclError::Policy(_))));
    }
}
