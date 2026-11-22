// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The sandboxed Tcl interpreter: evaluation, variables, procedures,
//! substitute-command recording and resource limits.
//!
//! The interpreter executes a safe subset of Tcl 8.6. Exactly the commands
//! in [`SandboxPolicy::allowed_commands`] exist; everything else is recorded
//! as unknown and treated as if it returned an empty string. There is no
//! command that reaches files, processes, the network, clocks, the
//! environment or other interpreters, because none is implemented.
//!
//! # Invariants
//!
//! * Every command execution, loop iteration and expression evaluation is
//!   one *step*. The step budget is [`STEPS_PER_SECOND`] per second of the
//!   policy's time limit (2 000 000 for the default 10 s), and the
//!   wall-clock deadline is checked every [`DEADLINE_CHECK_INTERVAL`]
//!   steps. Exceeding either yields [`TclError::Timeout`].
//! * The bytes held in variables (names and values) and in the evaluation
//!   result (records, unknown commands, errors) never exceed the policy's
//!   memory limit, and neither does any single string the interpreter
//!   builds; otherwise [`TclError::MemoryLimit`]. Builtins that can create
//!   large strings from small inputs check the size before allocating.
//! * Nested evaluations (procedure calls, loop bodies, command
//!   substitution) are limited to [`MAX_DEPTH`] levels; deeper nesting is a
//!   Tcl error, not a crash.
//! * As in Quartus Tcl, a command consisting only of a bus index (`[3]`,
//!   `[*]`, `[7:0]`) returns itself literally, so unbraced `key[0]` keeps
//!   its meaning; nothing is executed or reported for it.
//! * A [`Value`] with a source span holds text that is literally present in
//!   the file at that span (braced words may differ only by
//!   backslash-newline). Code evaluated from such a value reports the file
//!   line of each command; code built at run time reports the line of the
//!   command that evaluated it.

// Scanner and evaluator code follows Tcl's own C sources, where short
// names (`s`, `i`, `a`, `b`) for cursor, index and operands are the clearest.
#![allow(clippy::many_single_char_names)]

mod builtins;
mod expr;
mod format;
pub(crate) mod list;
mod lists;
mod parser;
mod strings;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::Instant;

use lutshark_model::{Location, Position, RepoPath};

use crate::commands::{CORE_SAFE_COMMANDS, Dialect, SubstituteCommand};
use crate::policy::SandboxPolicy;
use crate::{CommandRecord, Evaluation, TclError, TclScript};
use parser::{Command, Parser, Part, VarRef, Word, WordKind};

/// Maximum nesting of evaluations (procedure calls, bodies, `[...]`).
pub const MAX_DEPTH: usize = 256;

/// Step budget per second of the policy's time limit.
pub const STEPS_PER_SECOND: u64 = 200_000;

/// How often (in steps) the wall-clock deadline is checked.
pub const DEADLINE_CHECK_INTERVAL: u64 = 1024;

/// Approximate bookkeeping bytes charged per recorded item.
const RECORD_OVERHEAD: usize = 64;

/// Bytes of string work after which the deadline is checked early, so that
/// a few expensive steps cannot outrun [`DEADLINE_CHECK_INTERVAL`].
const WORK_CHECK_BYTES: usize = 8 << 20;

/// A command argument: its text and, if the text is literal source, the
/// byte range in the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Value {
    /// The argument after substitution.
    pub text: String,
    /// Byte range of the raw source text, if literal.
    pub src: Option<(usize, usize)>,
}

impl Value {
    /// A value without source span (computed at run time).
    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            src: None,
        }
    }
}

/// Which resource limit was hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    /// Time or step budget.
    Time,
    /// Memory budget.
    Memory,
}

/// Non-local exits of an evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Exc {
    /// A Tcl error; `at` is the file offset of the innermost command.
    Error {
        /// Error message.
        msg: String,
        /// File offset where the error was raised, once known.
        at: Option<usize>,
    },
    /// `return` with its completion code and value.
    Return {
        /// Completion code (0 ok, 1 error, 2 return, 3 break, 4 continue).
        code: i64,
        /// Result value.
        value: String,
    },
    /// `break`.
    Break,
    /// `continue`.
    Continue,
    /// A resource limit; never caught by `catch`.
    Limit(Limit),
}

/// Result type of interpreter operations.
pub(crate) type R<T = String> = Result<T, Exc>;

/// A Tcl error without location (the dispatcher adds it).
pub(crate) fn fail<T, M: Into<String>>(msg: M) -> R<T> {
    Err(Exc::Error {
        msg: msg.into(),
        at: None,
    })
}

/// `wrong # args` error for the given usage string.
pub(crate) fn wrong_args<T>(usage: &str) -> R<T> {
    fail(format!("wrong # args: should be \"{usage}\""))
}

#[derive(Debug, Clone)]
enum Var {
    Scalar(String),
    Array(BTreeMap<String, String>),
    Link(usize, String),
}

impl Var {
    fn size(&self) -> usize {
        match self {
            Self::Scalar(s) => s.len(),
            Self::Array(a) => a.iter().map(|(k, v)| k.len() + v.len()).sum(),
            Self::Link(_, n) => n.len(),
        }
    }
}

/// A read-only view of a variable for builtins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VarView {
    /// Scalar value.
    Scalar(String),
    /// Array elements, sorted by key.
    Array(Vec<(String, String)>),
}

#[derive(Debug, Default)]
struct Frame {
    vars: HashMap<String, Var>,
}

/// A user-defined procedure.
#[derive(Debug)]
pub(crate) struct Proc {
    /// Parameter names with optional defaults.
    pub params: Vec<(String, Option<String>)>,
    /// Body, with its source span if literal.
    pub body: Value,
}

/// Interpreter state for one script.
pub(crate) struct Interp<'a> {
    file: &'a str,
    path: RepoPath,
    dialect: Dialect,
    policy: &'a SandboxPolicy,
    line_starts: Vec<usize>,
    origin: Position,
    frames: Vec<Frame>,
    procs: HashMap<String, Rc<Proc>>,
    via: Vec<Location>,
    cur: usize,
    depth: usize,
    steps: u64,
    max_steps: u64,
    deadline: Instant,
    mem: usize,
    mem_limit: usize,
    work: usize,
    out: Evaluation,
}

/// Evaluates `script` under `policy` (which the caller has validated).
pub(crate) fn run(script: &TclScript, policy: &SandboxPolicy) -> Result<Evaluation, TclError> {
    let mut it = Interp::new(script, policy)?;
    // Quartus evaluates a QIP with quartus(qip_path) set to the QIP's
    // directory. Here it is that directory rooted at the repository root
    // ("/ip/pll"), so that paths built from it are told apart from paths
    // relative to the project file.
    if script.dialect == crate::Dialect::Qip {
        let dir = script.path.as_str().rsplit_once('/').map_or("", |(d, _)| d);
        it.set_var("quartus(qip_path)", format!("/{dir}"))
            .map_err(|_| TclError::Internal("cannot set quartus(qip_path)".to_owned()))?;
    }
    it.run_toplevel()?;
    Ok(it.out)
}

/// Whether a command name is a Quartus bus index (`3`, `*`, `7:0`).
///
/// Quartus Tcl returns such bracketed words literally, so that unbraced
/// names like `key[0]` or `led[*]` in QSF and SDC files mean the bus bit;
/// the interpreter does the same instead of reporting a command `0`.
fn is_bus_index(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name == "*"
        || digits(name)
        || name
            .split_once(':')
            .is_some_and(|(a, b)| digits(a) && digits(b))
}

fn split_name(name: &str) -> (&str, Option<&str>) {
    if let Some(stripped) = name.strip_suffix(')')
        && let Some(i) = stripped.find('(')
    {
        return (&stripped[..i], Some(&stripped[i + 1..]));
    }
    (name, None)
}

impl<'a> Interp<'a> {
    fn new(script: &'a TclScript, policy: &'a SandboxPolicy) -> Result<Self, TclError> {
        let origin = Position::new(1, 1).map_err(|e| TclError::Internal(e.to_string()))?;
        let file = script.source.as_str();
        let line_starts = std::iter::once(0)
            .chain(file.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let millis = u64::try_from(policy.time_limit.as_millis()).unwrap_or(u64::MAX);
        Ok(Self {
            file,
            path: script.path.clone(),
            dialect: script.dialect,
            policy,
            line_starts,
            origin,
            frames: vec![Frame::default()],
            procs: HashMap::new(),
            via: Vec::new(),
            cur: 0,
            depth: 0,
            steps: 0,
            max_steps: millis.saturating_mul(STEPS_PER_SECOND) / 1000,
            deadline: Instant::now() + policy.time_limit,
            mem: 0,
            mem_limit: usize::try_from(policy.memory_limit_bytes).unwrap_or(usize::MAX),
            work: 0,
            out: Evaluation::default(),
        })
    }

    /// The location of a file offset.
    pub(crate) fn loc(&self, off: usize) -> Location {
        let idx = match self.line_starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let start = self.line_starts.get(idx).copied().unwrap_or(0);
        let col = self.file.get(start..off).map_or(0, |s| s.chars().count()) + 1;
        let pos = Position::new(
            u32::try_from(idx + 1).unwrap_or(u32::MAX),
            u32::try_from(col).unwrap_or(u32::MAX),
        )
        .unwrap_or(self.origin);
        Location::new(self.path.clone(), pos)
    }

    fn push_error(&mut self, msg: String, at: usize) -> Result<(), TclError> {
        self.charge(msg.len() + RECORD_OVERHEAD, 0)
            .map_err(|_| TclError::MemoryLimit)?;
        let loc = self.loc(at);
        self.out.errors.push((msg, loc));
        Ok(())
    }

    fn run_toplevel(&mut self) -> Result<(), TclError> {
        let file = self.file;
        let mut p = Parser::new(file);
        loop {
            let cmd = match p.next_command() {
                Ok(Some(c)) => c,
                Ok(None) => return Ok(()),
                Err(e) => return self.push_error(e.message, e.offset),
            };
            self.depth = 1;
            match self.eval_command(file, &cmd, Some(0), cmd.start) {
                Ok(_) => {}
                Err(Exc::Limit(Limit::Time)) => return Err(TclError::Timeout),
                Err(Exc::Limit(Limit::Memory)) => return Err(TclError::MemoryLimit),
                Err(Exc::Error { msg, at }) => self.push_error(msg, at.unwrap_or(cmd.start))?,
                Err(Exc::Return { code: 1, value }) => {
                    self.push_error(value, cmd.start)?;
                    return Ok(());
                }
                Err(Exc::Return { .. }) => return Ok(()),
                Err(Exc::Break) => {
                    self.push_error("invoked \"break\" outside of a loop".into(), cmd.start)?;
                }
                Err(Exc::Continue) => {
                    self.push_error("invoked \"continue\" outside of a loop".into(), cmd.start)?;
                }
            }
        }
    }

    /// Counts one step and enforces the step and time budget.
    pub(crate) fn step(&mut self) -> R<()> {
        self.steps += 1;
        if self.steps > self.max_steps
            || (self.steps.is_multiple_of(DEADLINE_CHECK_INTERVAL)
                && Instant::now() >= self.deadline)
        {
            return Err(Exc::Limit(Limit::Time));
        }
        Ok(())
    }

    /// Fails with the memory limit if a string of `len` bytes is too large.
    /// Also counts the bytes as work and checks the deadline when enough
    /// work has accumulated.
    pub(crate) fn check_len(&mut self, len: usize) -> R<()> {
        if len > self.mem_limit {
            return Err(Exc::Limit(Limit::Memory));
        }
        self.work = self.work.saturating_add(len);
        if self.work > WORK_CHECK_BYTES {
            self.work = 0;
            if Instant::now() >= self.deadline {
                return Err(Exc::Limit(Limit::Time));
            }
        }
        Ok(())
    }

    /// Adjusts the accounted memory by `add - sub` bytes.
    fn charge(&mut self, add: usize, sub: usize) -> R<()> {
        self.mem = self.mem.saturating_sub(sub).saturating_add(add);
        if self.mem > self.mem_limit {
            return Err(Exc::Limit(Limit::Memory));
        }
        Ok(())
    }

    /// The code to evaluate for a value: the raw source span if the value is
    /// literal source text, else the value itself.
    pub(crate) fn code_of<'v>(&self, v: &'v Value) -> (&'v str, Option<usize>)
    where
        'a: 'v,
    {
        let file: &'a str = self.file;
        match v.src.and_then(|(s, e)| file.get(s..e).map(|c| (c, s))) {
            Some((c, s)) => (c, Some(s)),
            None => (v.text.as_str(), None),
        }
    }

    /// Evaluates a value as a script.
    pub(crate) fn eval_value(&mut self, v: &Value) -> R {
        let (code, base) = self.code_of(v);
        self.eval_code(code, base)
    }

    /// Evaluates a value as an expression and returns its string result.
    pub(crate) fn expr_value(&mut self, v: &Value) -> R {
        let (code, base) = self.code_of(v);
        Ok(expr::eval(self, code, base)?.into_string())
    }

    /// Evaluates a value as an expression and converts it to a boolean.
    pub(crate) fn expr_bool(&mut self, v: &Value) -> R<bool> {
        let (code, base) = self.code_of(v);
        expr::eval_bool(self, code, base)
    }

    /// Splits a value as a list, keeping source spans of literal elements.
    pub(crate) fn list_values(&self, v: &Value) -> R<Vec<Value>> {
        let (code, base) = self.code_of(v);
        let items = list::parse_list_spans(code).or_else(fail)?;
        Ok(items
            .into_iter()
            .map(|(text, span)| Value {
                text,
                src: span.and_then(|(s, e)| base.map(|b| (b + s, b + e))),
            })
            .collect())
    }

    /// Evaluates a script. `base` is the file offset of `code` if it is
    /// literal source text.
    pub(crate) fn eval_code(&mut self, code: &str, base: Option<usize>) -> R {
        if self.depth >= MAX_DEPTH {
            return fail("too many nested evaluations (infinite loop?)");
        }
        self.depth += 1;
        let saved = self.cur;
        let r = self.eval_commands(code, base, saved);
        self.cur = saved;
        self.depth -= 1;
        r
    }

    fn eval_commands(&mut self, code: &str, base: Option<usize>, fallback: usize) -> R {
        let mut p = Parser::new(code);
        let mut result = String::new();
        loop {
            let cmd = match p.next_command() {
                Ok(Some(c)) => c,
                Ok(None) => return Ok(result),
                Err(e) => {
                    return Err(Exc::Error {
                        msg: e.message,
                        at: Some(base.map_or(fallback, |b| b + e.offset)),
                    });
                }
            };
            result = self.eval_command(code, &cmd, base, fallback)?;
        }
    }

    fn eval_command(
        &mut self,
        code: &str,
        cmd: &Command,
        base: Option<usize>,
        fallback: usize,
    ) -> R {
        let at = base.map_or(fallback, |b| b + cmd.start);
        self.cur = at;
        let mut argv = Vec::with_capacity(cmd.words.len());
        for w in &cmd.words {
            let v = self.subst_word(code, w, base).map_err(|e| locate(e, at))?;
            self.cur = at;
            if w.expand {
                for e in list::parse_list(&v.text)
                    .or_else(fail)
                    .map_err(|e| locate(e, at))?
                {
                    argv.push(Value::plain(e));
                }
            } else {
                argv.push(v);
            }
        }
        if argv.is_empty() {
            return Ok(String::new());
        }
        self.invoke(&argv).map_err(|e| locate(e, at))
    }

    fn subst_word(&mut self, code: &str, w: &Word, base: Option<usize>) -> R<Value> {
        match &w.kind {
            WordKind::Braced { text, content } => Ok(Value {
                text: text.clone(),
                src: base.map(|b| (b + content.0, b + content.1)),
            }),
            WordKind::Parts { parts, literal } => {
                let text = self.subst_parts(code, parts, base)?;
                Ok(Value {
                    text,
                    src: literal.and_then(|(s, e)| base.map(|b| (b + s, b + e))),
                })
            }
        }
    }

    /// Performs substitution on parsed word pieces.
    pub(crate) fn subst_parts(&mut self, code: &str, parts: &[Part], base: Option<usize>) -> R {
        if let [Part::Lit(s)] = parts {
            return Ok(s.clone());
        }
        let mut out = String::new();
        for p in parts {
            match p {
                Part::Lit(s) => out.push_str(s),
                Part::Var(v) => {
                    let name = self.var_name(code, v, base)?;
                    out.push_str(&self.get_var(&name)?);
                }
                Part::Cmd { start, end } => {
                    let script = code.get(*start..*end).unwrap_or("");
                    let r = self.eval_code(script, base.map(|b| b + start))?;
                    out.push_str(&r);
                }
            }
            self.check_len(out.len())?;
        }
        Ok(out)
    }

    /// The full variable name of a reference (with substituted index).
    pub(crate) fn var_name(&mut self, code: &str, v: &VarRef, base: Option<usize>) -> R {
        match &v.index {
            None => Ok(v.name.clone()),
            Some(parts) => {
                let idx = self.subst_parts(code, parts, base)?;
                Ok(format!("{}({idx})", v.name))
            }
        }
    }

    /// Calls a command with fully substituted arguments.
    pub(crate) fn invoke(&mut self, argv: &[Value]) -> R {
        self.step()?;
        let Some(first) = argv.first() else {
            return Ok(String::new());
        };
        let name = first.text.as_str();
        let name = name.strip_prefix("::").unwrap_or(name);
        let r = if argv.len() == 1 && is_bus_index(name) && !self.procs.contains_key(name) {
            format!("[{name}]")
        } else if let Some(p) = self.procs.get(name).cloned() {
            self.call_proc(name, &p, argv)?
        } else if CORE_SAFE_COMMANDS.contains(&name) && self.policy.allowed_commands.contains(name)
        {
            builtins::call(self, name, argv)?
        } else if let Some(sc) = SubstituteCommand::find(name)
            .filter(|c| c.applies_to(self.dialect) && self.policy.allowed_commands.contains(name))
        {
            self.record(sc, argv)?
        } else {
            self.charge(name.len() + RECORD_OVERHEAD, 0)?;
            let loc = self.loc(self.cur);
            self.out.unknown_commands.push((name.to_owned(), loc));
            String::new()
        };
        self.check_len(r.len())?;
        Ok(r)
    }

    fn record(&mut self, sc: &SubstituteCommand, argv: &[Value]) -> R {
        let recorded: Vec<String> = argv.iter().skip(1).map(|v| v.text.clone()).collect();
        let size: usize = recorded.iter().map(String::len).sum::<usize>()
            + sc.name.len()
            + RECORD_OVERHEAD * (1 + self.via.len());
        self.charge(size, 0)?;
        let result = if sc.returns_collection {
            let words: Vec<&str> = argv.iter().map(|v| v.text.as_str()).collect();
            format!("[{}]", list::format_list(&words))
        } else {
            String::new()
        };
        self.out.records.push(CommandRecord {
            command: sc.name.to_owned(),
            args: recorded,
            location: self.loc(self.cur),
            via: self.via.clone(),
        });
        Ok(result)
    }

    /// Defines (or replaces) a procedure.
    pub(crate) fn define_proc(&mut self, name: &str, proc: Proc) -> R<()> {
        self.charge(name.len() + proc.body.text.len() + RECORD_OVERHEAD, 0)?;
        if let Some(old) = self.procs.insert(name.to_owned(), Rc::new(proc)) {
            self.charge(0, name.len() + old.body.text.len() + RECORD_OVERHEAD)?;
        }
        Ok(())
    }

    fn call_proc(&mut self, name: &str, p: &Proc, argv: &[Value]) -> R {
        let actual = argv.get(1..).unwrap_or_default();
        let usage = || {
            let mut u = name.to_owned();
            for (i, (n, d)) in p.params.iter().enumerate() {
                if n == "args" && i + 1 == p.params.len() {
                    u.push_str(" ?arg ...?");
                } else if d.is_some() {
                    let _ = write!(u, " ?{n}?");
                } else {
                    u.push(' ');
                    u.push_str(n);
                }
            }
            u
        };
        let mut bound = Vec::with_capacity(p.params.len());
        let mut used = 0;
        for (i, (n, d)) in p.params.iter().enumerate() {
            if n == "args" && i + 1 == p.params.len() {
                let rest: Vec<&str> = actual.iter().skip(i).map(|v| v.text.as_str()).collect();
                used = actual.len();
                bound.push((n.clone(), list::format_list(&rest)));
            } else if let Some(a) = actual.get(i) {
                used = i + 1;
                bound.push((n.clone(), a.text.clone()));
            } else if let Some(d) = d {
                bound.push((n.clone(), d.clone()));
            } else {
                return wrong_args(&usage());
            }
        }
        if used < actual.len() {
            return wrong_args(&usage());
        }
        let call_site = self.loc(self.cur);
        self.frames.push(Frame::default());
        self.via.push(call_site);
        let mut r = Ok(String::new());
        for (n, v) in bound {
            if let Err(e) = self.set_var(&n, v) {
                r = Err(e);
                break;
            }
        }
        if r.is_ok() {
            r = self.eval_value(&p.body);
        }
        self.via.pop();
        if let Some(frame) = self.frames.pop() {
            let size: usize = frame.vars.iter().map(|(k, v)| k.len() + v.size()).sum();
            self.charge(0, size)?;
        }
        match r {
            Ok(v) => Ok(v),
            Err(Exc::Return { code, value }) => match code {
                1 => fail(value),
                2 => Err(Exc::Return { code: 0, value }),
                3 => Err(Exc::Break),
                4 => Err(Exc::Continue),
                // 0 (ok) and application-defined codes.
                _ => Ok(value),
            },
            Err(Exc::Break) => fail("invoked \"break\" outside of a loop"),
            Err(Exc::Continue) => fail("invoked \"continue\" outside of a loop"),
            Err(e) => Err(e),
        }
    }

    // ---- variables -------------------------------------------------------

    fn current_frame(&self) -> usize {
        self.frames.len().saturating_sub(1)
    }

    /// Resolves a name through links to (frame, base name, index).
    fn resolve(&self, name: &str) -> R<(usize, String, Option<String>)> {
        let (raw, idx) = split_name(name);
        let (mut frame, mut base) = match raw.strip_prefix("::") {
            Some(global) => (0, global.trim_start_matches(':').to_owned()),
            None => (self.current_frame(), raw.to_owned()),
        };
        let mut idx = idx.map(str::to_owned);
        for _ in 0..64 {
            match self.frames.get(frame).and_then(|f| f.vars.get(&base)) {
                Some(Var::Link(f, target)) => {
                    let (b2, i2) = split_name(target);
                    if idx.is_some() && i2.is_some() {
                        return fail(format!("can't access \"{name}\": variable isn't array"));
                    }
                    frame = *f;
                    b2.clone_into(&mut base);
                    idx = idx.or_else(|| i2.map(str::to_owned));
                }
                _ => return Ok((frame, base, idx)),
            }
        }
        fail(format!(
            "can't access \"{name}\": too many nested variable links"
        ))
    }

    fn slot(&self, frame: usize, base: &str) -> Option<&Var> {
        self.frames.get(frame).and_then(|f| f.vars.get(base))
    }

    /// Reads a variable (`name` or `name(index)`).
    pub(crate) fn get_var(&self, name: &str) -> R {
        let (f, base, idx) = self.resolve(name)?;
        match (self.slot(f, &base), idx) {
            (Some(Var::Scalar(s)), None) => Ok(s.clone()),
            (Some(Var::Array(_)), None) => {
                fail(format!("can't read \"{name}\": variable is array"))
            }
            (Some(Var::Scalar(_)), Some(_)) => {
                fail(format!("can't read \"{name}\": variable isn't array"))
            }
            (Some(Var::Array(a)), Some(i)) => a.get(&i).cloned().map_or_else(
                || fail(format!("can't read \"{name}\": no such element in array")),
                Ok,
            ),
            (None | Some(Var::Link(..)), _) => {
                fail(format!("can't read \"{name}\": no such variable"))
            }
        }
    }

    /// Whether a variable (or array element) exists.
    pub(crate) fn var_exists(&self, name: &str) -> bool {
        let Ok((f, base, idx)) = self.resolve(name) else {
            return false;
        };
        match (self.slot(f, &base), idx) {
            (Some(Var::Scalar(_) | Var::Array(_)), None) => true,
            (Some(Var::Array(a)), Some(i)) => a.contains_key(&i),
            _ => false,
        }
    }

    /// A copy of a whole variable, if it exists.
    pub(crate) fn view_var(&self, name: &str) -> R<Option<VarView>> {
        let (f, base, idx) = self.resolve(name)?;
        if idx.is_some() {
            return Ok(self.get_var(name).ok().map(VarView::Scalar));
        }
        Ok(match self.slot(f, &base) {
            Some(Var::Scalar(s)) => Some(VarView::Scalar(s.clone())),
            Some(Var::Array(a)) => Some(VarView::Array(
                a.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            )),
            _ => None,
        })
    }

    /// Sets a variable and returns the new value.
    pub(crate) fn set_var(&mut self, name: &str, value: String) -> R {
        self.check_len(value.len())?;
        let (f, base, idx) = self.resolve(name)?;
        let Some(frame) = self.frames.get_mut(f) else {
            return fail(format!("can't set \"{name}\": no such frame"));
        };
        let (add, sub) = match (frame.vars.get_mut(&base), idx) {
            (Some(Var::Array(_)), None) => {
                return fail(format!("can't set \"{name}\": variable is array"));
            }
            (Some(Var::Scalar(_)), Some(_)) => {
                return fail(format!("can't set \"{name}\": variable isn't array"));
            }
            (Some(Var::Scalar(old)), None) => {
                let sub = old.len();
                old.clone_from(&value);
                (value.len(), sub)
            }
            (Some(Var::Array(a)), Some(i)) => {
                let add = i.len() + value.len();
                let sub = a.get(&i).map_or(0, |o| i.len() + o.len());
                a.insert(i, value.clone());
                (add, sub)
            }
            (None | Some(Var::Link(..)), None) => {
                let add = base.len() + value.len();
                frame.vars.insert(base, Var::Scalar(value.clone()));
                (add, 0)
            }
            (None | Some(Var::Link(..)), Some(i)) => {
                let add = base.len() + i.len() + value.len();
                let mut a = BTreeMap::new();
                a.insert(i, value.clone());
                frame.vars.insert(base, Var::Array(a));
                (add, 0)
            }
        };
        self.charge(add, sub)?;
        Ok(value)
    }

    /// Modifies a scalar variable or array element in place (creating it
    /// empty if needed) and returns the new value.
    pub(crate) fn modify_var(&mut self, name: &str, f: impl FnOnce(&mut String)) -> R {
        if !self.var_exists(name) {
            self.set_var(name, String::new())?;
        }
        let (fr, base, idx) = self.resolve(name)?;
        let slot = match (
            self.frames.get_mut(fr).and_then(|f| f.vars.get_mut(&base)),
            idx,
        ) {
            (Some(Var::Scalar(s)), None) => Some(s),
            (Some(Var::Array(a)), Some(i)) => a.get_mut(&i),
            _ => None,
        };
        let Some(s) = slot else {
            return fail(format!("can't set \"{name}\": variable is array"));
        };
        let before = s.len();
        f(s);
        let after = s.len();
        let value = s.clone();
        self.charge(after, before)?;
        self.check_len(after)?;
        Ok(value)
    }

    /// Whether `name` is already a link in the current frame.
    pub(crate) fn has_local_link(&self, name: &str) -> bool {
        matches!(self.slot(self.current_frame(), name), Some(Var::Link(..)))
    }

    /// Creates an empty array if the variable does not exist.
    pub(crate) fn ensure_array(&mut self, name: &str) -> R<()> {
        let (f, base, idx) = self.resolve(name)?;
        if idx.is_some() {
            return fail(format!("can't set \"{name}\": variable isn't array"));
        }
        let Some(frame) = self.frames.get_mut(f) else {
            return fail(format!("can't set \"{name}\": no such frame"));
        };
        match frame.vars.get(&base) {
            Some(Var::Array(_)) => Ok(()),
            Some(Var::Scalar(_)) => {
                fail(format!("can't array set \"{name}\": variable isn't array"))
            }
            _ => {
                let add = base.len();
                frame.vars.insert(base, Var::Array(BTreeMap::new()));
                self.charge(add, 0)
            }
        }
    }

    /// Unsets a variable or element; returns whether it existed.
    pub(crate) fn unset_var(&mut self, name: &str) -> R<bool> {
        let (f, base, idx) = self.resolve(name)?;
        let Some(frame) = self.frames.get_mut(f) else {
            return Ok(false);
        };
        let freed = match idx {
            None => match frame.vars.get(&base) {
                Some(Var::Scalar(_) | Var::Array(_)) => {
                    frame.vars.remove(&base).map(|v| base.len() + v.size())
                }
                _ => None,
            },
            Some(i) => match frame.vars.get_mut(&base) {
                Some(Var::Array(a)) => a.remove(&i).map(|v| i.len() + v.len()),
                _ => None,
            },
        };
        match freed {
            Some(n) => {
                self.charge(0, n)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Resolves an `upvar` level (`1`, `#0`, ...) to a frame index.
    pub(crate) fn frame_level(&self, spec: &str) -> Option<usize> {
        let cur = self.current_frame();
        if let Some(abs) = spec.strip_prefix('#') {
            let n = usize::try_from(list::parse_int(abs)?).ok()?;
            return (n <= cur).then_some(n);
        }
        let n = usize::try_from(list::parse_int(spec)?).ok()?;
        cur.checked_sub(n)
    }

    /// Makes `local` in the current frame an alias of `target` in frame
    /// `target_frame`.
    pub(crate) fn link_var(&mut self, local: &str, target_frame: usize, target: &str) -> R<()> {
        if split_name(local).1.is_some() {
            return fail(format!(
                "bad variable name \"{local}\": can't create a scalar variable that looks like an array element"
            ));
        }
        let cur = self.current_frame();
        let (tf, tname) = match target.strip_prefix("::") {
            Some(t) => (0, t.trim_start_matches(':').to_owned()),
            None => (target_frame, target.to_owned()),
        };
        if tf == cur && tname == local {
            return fail("can't upvar from variable to itself");
        }
        let Some(frame) = self.frames.get_mut(cur) else {
            return fail("no current frame");
        };
        if let Some(Var::Scalar(_) | Var::Array(_)) = frame.vars.get(local) {
            fail(format!("variable \"{local}\" already exists"))
        } else {
            let add = local.len() + tname.len();
            frame.vars.insert(local.to_owned(), Var::Link(tf, tname));
            self.charge(add, 0)
        }
    }

    /// Whether the interpreter is inside a procedure call.
    pub(crate) fn in_proc(&self) -> bool {
        self.frames.len() > 1
    }
}

/// Attaches a location to an error that does not have one yet.
fn locate(e: Exc, at: usize) -> Exc {
    match e {
        Exc::Error { msg, at: None } => Exc::Error { msg, at: Some(at) },
        other => other,
    }
}

#[cfg(test)]
mod tests;
