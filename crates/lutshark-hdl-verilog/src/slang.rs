// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Running slang on the Verilog/SystemVerilog files of a commit.
//!
//! slang reads its sources from disk, so the files are written into a
//! private temporary directory (mode 0700, removed afterwards) under
//! `$TMPDIR`, with their repository paths. slang runs with that directory
//! as working directory, so the paths in its output are the repository
//! paths. Every directory with a source file is an include directory, so
//! `` `include "defs.vh" `` resolves next to the including file and from
//! any other directory of the commit, as Quartus projects tend to rely on.
//!
//! The process is expected to run inside the isolated frontend helper,
//! whose resource limits slang inherits; in addition it is killed after
//! [`TIMEOUT`] and its output is read up to [`MAX_JSON`] bytes.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lutshark_model::{FrontendError, FrontendInput, Language};

/// Wall-clock time after which slang is killed.
pub const TIMEOUT: Duration = Duration::from_secs(150);

/// Largest AST accepted from slang (bytes).
pub const MAX_JSON: u64 = 1 << 30;

/// What one slang run produced.
pub(crate) struct Run {
    /// The AST as JSON.
    pub(crate) ast: serde_json::Value,
    /// Diagnostics: severity, file, line, message.
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Files not given to slang: binary content.
    pub(crate) binary: Vec<String>,
}

/// One slang diagnostic.
#[derive(Debug, Clone)]
pub(crate) struct Diagnostic {
    pub(crate) error: bool,
    pub(crate) file: String,
    pub(crate) line: u32,
    pub(crate) message: String,
    /// Files named by its notes ("previous definition here").
    pub(crate) related: Vec<String>,
}

/// What one slang run compiles.
#[derive(Debug, Clone, Default)]
pub(crate) struct Group {
    /// Compilation units; `None` means every source file of the input.
    pub(crate) units: Option<std::collections::BTreeSet<String>>,
    /// Include directories searched first (a project's `SEARCH_PATH`).
    pub(crate) include_dirs: Vec<String>,
    /// Macros (`-D`).
    pub(crate) defines: Vec<lutshark_model::Define>,
    /// Which build this is, for references that differ between builds.
    pub(crate) label: String,
}

/// Runs started by this process: part of the temporary directory name, so
/// that runs started in the same nanosecond (threads) never collide.
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A temporary directory removed on drop.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> Result<TempDir, FrontendError> {
    use std::os::unix::fs::DirBuilderExt as _;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("lutshark-slang-{}-{nanos}-{n}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| FrontendError::Backend(format!("cannot create {}: {e}", dir.display())))?;
    Ok(TempDir(dir))
}

/// Whether `bytes` look like binary data (encrypted IP) rather than text.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8000)];
    let control = head
        .iter()
        .filter(|b| matches!(**b, 0..=8 | 11 | 14..=31 | 127))
        .count();
    head.contains(&0) || control * 100 > head.len()
}

/// Writes the Verilog/SystemVerilog files of `input` below `dir`, with a
/// command file listing include directories and compilation units; returns
/// the files left out as binary.
fn write_sources(
    dir: &Path,
    input: &FrontendInput,
    group: &Group,
) -> Result<Vec<String>, FrontendError> {
    let io = |what: &str, e: std::io::Error| FrontendError::Backend(format!("{what}: {e}"));
    let mut units = Vec::new();
    let mut include_dirs = std::collections::BTreeSet::new();
    let mut unit_dirs = Vec::new();
    let mut binary = Vec::new();
    for f in &input.files {
        let lang = Language::from_path(&f.path);
        if !matches!(lang, Some(Language::Verilog | Language::SystemVerilog)) {
            continue;
        }
        if is_binary(&f.content) {
            binary.push(f.path.to_string());
            continue;
        }
        let target = dir.join(f.path.as_str());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io("cannot write sources", e))?;
            let rel = parent.strip_prefix(dir).unwrap_or(Path::new(""));
            include_dirs.insert(if rel.as_os_str().is_empty() {
                ".".to_owned()
            } else {
                rel.to_string_lossy().into_owned()
            });
        }
        std::fs::write(&target, &f.content).map_err(|e| io("cannot write sources", e))?;
        // Headers are pulled in by `include, not compiled on their own.
        let header = Path::new(f.path.as_str())
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("vh") || e.eq_ignore_ascii_case("svh"));
        let wanted = group
            .units
            .as_ref()
            .is_none_or(|u| u.contains(f.path.as_str()));
        if !header && wanted {
            units.push(f.path.to_string());
            let d = f
                .path
                .as_str()
                .rsplit_once('/')
                .map_or(".", |(d, _)| d)
                .to_owned();
            if !unit_dirs.contains(&d) {
                unit_dirs.push(d);
            }
        }
    }
    // The group's own directories first, so that a project's header wins
    // over a header of the same name elsewhere in the repository.
    let mut cmd = String::new();
    let mut order: Vec<String> = group.include_dirs.clone();
    for d in unit_dirs.into_iter().chain(include_dirs) {
        if !order.contains(&d) {
            order.push(d);
        }
    }
    for d in &order {
        let _ = writeln!(cmd, "-I \"{d}\"");
    }
    for d in &group.defines {
        match &d.value {
            Some(v) => {
                let _ = writeln!(cmd, "-D \"{}={v}\"", d.name);
            }
            None => {
                let _ = writeln!(cmd, "-D \"{}\"", d.name);
            }
        }
    }
    for u in &units {
        let _ = writeln!(cmd, "\"{u}\"");
    }
    std::fs::write(dir.join(".lutshark.f"), cmd).map_err(|e| io("cannot write command file", e))?;

    Ok(binary)
}

/// Runs `slang` on the Verilog/SystemVerilog files of `input`.
pub(crate) fn run(
    slang: &Path,
    input: &FrontendInput,
    group: &Group,
) -> Result<Run, FrontendError> {
    let io = |what: &str, e: std::io::Error| FrontendError::Backend(format!("{what}: {e}"));
    let dir = temp_dir()?;
    let binary = write_sources(&dir.0, input, group)?;
    let mut child = Command::new(slang)
        .current_dir(&dir.0)
        .args([
            "-q",
            "--ignore-unknown-modules",
            "--error-limit",
            "1000",
            "--ast-json",
            "-",
            "--ast-json-source-info",
            "--diag-json",
            ".lutshark-diag.json",
            "-f",
            ".lutshark.f",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| io(&format!("cannot start {}", slang.display()), e))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| FrontendError::Backend("slang has no stdout".to_owned()))?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.take(MAX_JSON).read_to_end(&mut buf).map(|_| buf)
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FrontendError::Backend(format!(
                    "slang took longer than {} s and was stopped",
                    TIMEOUT.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(io("cannot wait for slang", e)),
        }
    };
    let out = reader
        .join()
        .map_err(|_| FrontendError::Backend("reading slang output failed".to_owned()))?
        .map_err(|e| io("reading slang output failed", e))?;
    // Exit code 1 means "errors in the design"; the AST is still written.
    if out.is_empty() {
        return Err(FrontendError::Backend(format!(
            "slang produced no AST ({status})"
        )));
    }
    let ast: serde_json::Value = serde_json::from_slice(&out)
        .map_err(|e| FrontendError::Backend(format!("slang AST is not valid JSON: {e}")))?;
    let diagnostics = std::fs::read(dir.0.join(".lutshark-diag.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map(|v| diagnostics(&v))
        .unwrap_or_default();
    Ok(Run {
        ast,
        diagnostics,
        binary,
    })
}

/// slang's `--diag-json` list: `location` is `file:line:column`.
fn diagnostics(v: &serde_json::Value) -> Vec<Diagnostic> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let severity = d.get("severity")?.as_str()?;
            let location = d.get("location")?.as_str()?;
            let mut parts = location.rsplitn(3, ':');
            let _column = parts.next()?;
            let line = parts.next()?.parse().ok()?;
            let file = parts.next()?.to_owned();
            let related = d
                .get("notes")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|n| {
                    let loc = n.get("location")?.as_str()?;
                    Some(loc.rsplitn(3, ':').nth(2)?.to_owned())
                })
                .collect();
            Some(Diagnostic {
                error: matches!(severity, "error" | "fatal"),
                file,
                line,
                message: d.get("message")?.as_str()?.to_owned(),
                related,
            })
        })
        .collect()
}
