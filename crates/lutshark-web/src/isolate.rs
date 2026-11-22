// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Frontends that run in a helper process with resource limits.
//!
//! A few bytes of hostile VHDL make `vhdl_lang` allocate gigabytes: the
//! sized bit-string literal `2000000000X"0"` asks for two billion bits, and
//! an encrypted IP file with a `.vhd` name did the same on a real
//! repository. A failed allocation aborts the whole process; catching
//! panics cannot help. The server therefore runs such a frontend as
//! `lutshark frontend <name>`, a child process of itself that limits its
//! own address space and CPU time before it reads anything, and kills it
//! after a wall-clock timeout. A child that dies, overruns or answers
//! nonsense costs only that analysis: its files are reported `failed` with
//! the reason, and the server keeps running.
//!
//! The child gets the same [`FrontendInput`] as an in-process frontend, as
//! JSON on stdin, and answers a [`FrontendOutput`] as JSON on stdout,
//! which is validated against the input like any frontend output.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lutshark_model::{
    CoverageStatus, Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, Language,
    RepoPath,
};

/// Frontends the server runs isolated.
pub const ISOLATED: &[&str] = &[lutshark_hdl_vhdl::NAME, lutshark_hdl_verilog::NAME];

/// Address space of the helper (bytes).
pub const ADDRESS_SPACE: u64 = 3 << 30;

/// CPU time of the helper (seconds).
pub const CPU_SECONDS: u64 = 120;

/// Wall-clock time after which the helper is killed.
pub const WALL_CLOCK: Duration = Duration::from_secs(180);

/// Largest input or output accepted over the pipes (bytes).
pub const MAX_JSON: u64 = 1 << 30;

/// A frontend whose `index` runs in a helper process.
#[derive(Clone)]
pub struct IsolatedFrontend {
    inner: Arc<dyn Frontend>,
    exe: PathBuf,
}

impl std::fmt::Debug for IsolatedFrontend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IsolatedFrontend")
            .field("frontend", &self.inner.info().name)
            .field("exe", &self.exe)
            .finish()
    }
}

impl IsolatedFrontend {
    /// Runs `inner` through `exe frontend <name>`.
    #[must_use]
    pub fn new(inner: Arc<dyn Frontend>, exe: PathBuf) -> Self {
        Self { inner, exe }
    }

    fn run(&self, input: &FrontendInput, name: &str) -> Result<FrontendOutput, String> {
        let json = serde_json::to_vec(input).map_err(|e| format!("cannot encode input: {e}"))?;
        let mut child = Command::new(&self.exe)
            .arg("frontend")
            .arg(name)
            // Fewer malloc arenas and analysis threads: less address space
            // reserved per thread, less load on a shared server.
            .env("MALLOC_ARENA_MAX", "2")
            .env("RAYON_NUM_THREADS", "4")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start the analysis helper: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("helper has no stdin")?;
        let writer = std::thread::spawn(move || stdin.write_all(&json));
        let stdout = child.stdout.take().ok_or("helper has no stdout")?;
        // The helper's own error message, for the reason (a few KiB).
        let stderr = child.stderr.take().ok_or("helper has no stderr")?;
        let errors = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.take(4096).read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).trim().to_owned()
        });
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            stdout.take(MAX_JSON).read_to_end(&mut buf).map(|_| buf)
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() > WALL_CLOCK => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "the analysis took longer than {} s and was stopped",
                        WALL_CLOCK.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(format!("cannot wait for the analysis helper: {e}")),
            }
        };
        let _ = writer.join();
        let out = reader
            .join()
            .map_err(|_| "reading the helper output failed".to_owned())?
            .map_err(|e| format!("reading the helper output failed: {e}"))?;
        if !status.success() {
            let said = errors.join().unwrap_or_default();
            return Err(describe(status, &said));
        }
        serde_json::from_slice(&out).map_err(|e| format!("the helper answered nonsense: {e}"))
    }
}

/// Why the helper ended without a result.
fn describe(status: ExitStatus, said: &str) -> String {
    use std::os::unix::process::ExitStatusExt as _;
    match status.signal() {
        Some(sig) => format!(
            "the analysis was stopped (signal {sig}): it exceeded its limits ({} GiB of memory, \
             {} s of CPU) or failed internally",
            ADDRESS_SPACE >> 30,
            CPU_SECONDS
        ),
        // The helper ended on its own with an error: say which.
        None if !said.is_empty() => format!(
            "the analysis failed: {}",
            said.lines().last().unwrap_or(said)
        ),
        None => format!(
            "the analysis failed (exit code {})",
            status.code().unwrap_or(-1)
        ),
    }
}

/// An output in which every input file failed for `reason`.
fn failed(info: FrontendInfo, input: &FrontendInput, reason: &str) -> FrontendOutput {
    let mut out = FrontendOutput::empty(info, input.commit.clone());
    for f in &input.files {
        out.coverage.record(
            f.path.clone(),
            Language::from_path(&f.path),
            CoverageStatus::Failed {
                reason: reason.to_owned(),
            },
        );
    }
    out
}

impl Frontend for IsolatedFrontend {
    fn info(&self) -> FrontendInfo {
        self.inner.info()
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        self.inner.accepts(path)
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        let info = self.info();
        let reason = match self.run(input, &info.name) {
            Ok(out) if out.validate(input).is_empty() => return Ok(out),
            Ok(_) => "the helper returned a result that does not match its input".to_owned(),
            Err(why) => why,
        };
        tracing::warn!(frontend = %info.name, %reason, "isolated frontend failed");
        Ok(failed(info, input, &reason))
    }
}

/// Wraps the frontends named in [`ISOLATED`] so that they run through
/// `exe frontend <name>`.
#[must_use]
pub fn isolate(frontends: Vec<Arc<dyn Frontend>>, exe: &std::path::Path) -> Vec<Arc<dyn Frontend>> {
    frontends
        .into_iter()
        .map(|f| {
            if ISOLATED.contains(&f.info().name.as_str()) {
                Arc::new(IsolatedFrontend::new(f, exe.to_path_buf())) as Arc<dyn Frontend>
            } else {
                f
            }
        })
        .collect()
}

/// Body of `lutshark frontend <name>`: limits this process, reads a
/// [`FrontendInput`] as JSON from stdin and writes the frontend's output as
/// JSON to stdout.
///
/// # Errors
///
/// A message if the limits cannot be set, the frontend is unknown or not
/// isolated, the input is invalid, or indexing fails.
pub fn helper(name: &str) -> Result<(), String> {
    rlimit::setrlimit(rlimit::Resource::AS, ADDRESS_SPACE, ADDRESS_SPACE)
        .map_err(|e| format!("cannot limit memory: {e}"))?;
    rlimit::setrlimit(rlimit::Resource::CPU, CPU_SECONDS, CPU_SECONDS)
        .map_err(|e| format!("cannot limit CPU time: {e}"))?;
    if !ISOLATED.contains(&name) {
        return Err(format!("frontend {name} does not run isolated"));
    }
    let frontend = crate::default_frontends()
        .into_iter()
        .find(|f| f.info().name == name)
        .ok_or_else(|| format!("no frontend {name}"))?;
    let mut buf = Vec::new();
    std::io::stdin()
        .take(MAX_JSON)
        .read_to_end(&mut buf)
        .map_err(|e| format!("cannot read input: {e}"))?;
    let input: FrontendInput =
        serde_json::from_slice(&buf).map_err(|e| format!("invalid input: {e}"))?;
    let out = frontend.index(&input).map_err(|e| e.to_string())?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &out).map_err(|e| format!("cannot write output: {e}"))?;
    stdout
        .flush()
        .map_err(|e| format!("cannot write output: {e}"))
}
