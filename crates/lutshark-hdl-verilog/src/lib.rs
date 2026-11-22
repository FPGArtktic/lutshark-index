// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Verilog and SystemVerilog frontend on slang (ADR-0003).
//!
//! With the Cargo feature `slang`, the files of a commit are compiled and
//! elaborated by the slang binary, run as a helper process, and its AST
//! (JSON with source positions) is converted into symbols and `resolved`
//! references, with drivers, readers and port connections told apart.
//! slang reads sources from disk: the files are written into a private
//! temporary directory first (see [`slang`](crate) module documentation).
//!
//! Without the feature, or when no slang binary is found, the frontend
//! accepts no file and Verilog stays with the lexical index; it never
//! reports Verilog as failed only because the backend is missing.
//!
//! No backend-specific type leaves this crate: the only output is
//! [`lutshark_model::FrontendOutput`].

#[cfg(feature = "slang")]
mod convert;
#[cfg(feature = "slang")]
mod groups;
#[cfg(feature = "slang")]
mod slang;

use std::path::{Path, PathBuf};

use lutshark_model::{
    Frontend, FrontendError, FrontendInfo, FrontendInput, FrontendOutput, Language, RepoPath,
};

/// Name under which this frontend records provenance.
pub const NAME: &str = "hdl-verilog";

/// Environment variable naming the slang binary (optional).
pub const SLANG_ENV: &str = "LUTSHARK_SLANG";

/// Reason recorded for every file when the frontend has no backend.
pub const NOT_AVAILABLE: &str = "slang not available";

/// The slang binary and its version.
#[derive(Debug, Clone)]
// Without the `slang` feature the binary is found but never run.
#[cfg_attr(not(feature = "slang"), allow(dead_code))]
struct Backend {
    exe: PathBuf,
    version: String,
}

/// The Verilog/SystemVerilog frontend.
#[derive(Debug, Clone, Default)]
pub struct VerilogFrontend {
    backend: Option<Backend>,
}

impl VerilogFrontend {
    /// Creates the frontend with the slang binary from `LUTSHARK_SLANG`,
    /// `/usr/local/bin/slang` or `PATH`, if built with the `slang` feature.
    #[must_use]
    pub fn new() -> Self {
        if !cfg!(feature = "slang") {
            return Self { backend: None };
        }
        let candidates = std::env::var_os(SLANG_ENV)
            .map(PathBuf::from)
            .into_iter()
            .chain([PathBuf::from("/usr/local/bin/slang")])
            .chain(
                std::env::var_os("PATH")
                    .map(|p| {
                        std::env::split_paths(&p)
                            .map(|d| d.join("slang"))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            );
        let backend = candidates
            .filter(|p| p.is_file())
            .find_map(|p| Self::with_slang(&p).backend);
        Self { backend }
    }

    /// Creates the frontend with the slang binary `exe`; without a backend
    /// if `exe` does not answer `--version`.
    #[must_use]
    pub fn with_slang(exe: &Path) -> Self {
        let version = std::process::Command::new(exe)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .map(|l| l.trim().to_owned())
            });
        Self {
            backend: version.map(|version| Backend {
                exe: exe.to_path_buf(),
                version,
            }),
        }
    }

    /// Whether a slang backend is available.
    #[must_use]
    pub fn available(&self) -> bool {
        self.backend.is_some()
    }
}

impl Frontend for VerilogFrontend {
    fn info(&self) -> FrontendInfo {
        FrontendInfo {
            name: NAME.to_owned(),
            version: match &self.backend {
                Some(b) => format!("{} ({})", env!("CARGO_PKG_VERSION"), b.version),
                None => format!("{} (no backend)", env!("CARGO_PKG_VERSION")),
            },
        }
    }

    fn accepts(&self, path: &RepoPath) -> bool {
        self.backend.is_some()
            && matches!(
                Language::from_path(path),
                Some(Language::Verilog | Language::SystemVerilog)
            )
    }

    fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError> {
        match &self.backend {
            #[cfg(feature = "slang")]
            Some(b) => index_with_slang(&b.exe, self.info(), input),
            _ => Ok(FrontendOutput::skip_all(self.info(), input, NOT_AVAILABLE)),
        }
    }
}

/// Names of modules slang reports as defined twice, with the files
/// holding their copies.
#[cfg(feature = "slang")]
fn duplicates(
    diagnostics: &[slang::Diagnostic],
) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut out: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for d in diagnostics {
        let Some(name) = d
            .message
            .strip_prefix("duplicate definition of '")
            .and_then(|r| r.split('\'').next())
        else {
            continue;
        };
        let files = out.entry(name.to_owned()).or_default();
        files.insert(d.file.clone());
        files.extend(d.related.iter().cloned());
    }
    out
}

/// What the runs of one commit produced so far.
#[cfg(feature = "slang")]
#[derive(Default)]
struct Merged {
    ids: std::collections::BTreeSet<lutshark_model::SymbolId>,
    refs: lutshark_model::MergedReferences,
    errors: std::collections::BTreeMap<String, std::collections::BTreeSet<(u32, String)>>,
    binary: std::collections::BTreeSet<String>,
}

#[cfg(feature = "slang")]
impl Merged {
    /// Converts one run and adds what is new to `out`; the run (and its
    /// AST) is dropped afterwards.
    fn absorb(
        &mut self,
        run: slang::Run,
        build: &str,
        files: &std::collections::BTreeMap<String, (RepoPath, Language)>,
        prov: &lutshark_model::Provenance,
        out: &mut FrontendOutput,
    ) -> Result<(), FrontendError> {
        let dups: std::collections::BTreeSet<String> =
            duplicates(&run.diagnostics).into_keys().collect();
        let facts = convert::convert(&run.ast, files, &dups, prov)?;
        for s in facts.symbols {
            if self.ids.insert(s.id.clone()) {
                out.symbols.push(s);
            }
        }
        for r in facts.references {
            self.refs.add(r, build);
        }
        for d in run.diagnostics.iter().filter(|d| d.error) {
            self.errors
                .entry(d.file.clone())
                .or_default()
                .insert((d.line, d.message.clone()));
        }
        self.binary.extend(run.binary);
        Ok(())
    }
}

/// Compiles the Verilog/SystemVerilog files of `input` per project and,
/// for files no project lists, per root of duplicated modules (ADR-0014),
/// and merges the results.
#[cfg(feature = "slang")]
fn index_with_slang(
    exe: &Path,
    info: FrontendInfo,
    input: &FrontendInput,
) -> Result<FrontendOutput, FrontendError> {
    use std::collections::{BTreeMap, BTreeSet};

    let prov = info.provenance(&input.commit);
    let mut out = FrontendOutput::empty(info, input.commit.clone());
    let files: BTreeMap<String, (RepoPath, Language)> = input
        .files
        .iter()
        .filter_map(|f| {
            let lang = Language::from_path(&f.path)?;
            matches!(lang, Language::Verilog | Language::SystemVerilog)
                .then(|| (f.path.to_string(), (f.path.clone(), lang)))
        })
        .collect();
    let units: BTreeSet<String> = files
        .keys()
        .filter(|p| !groups::is_header(p))
        .cloned()
        .collect();

    let (project_groups, rest) = groups::by_project(&input.projects, &units);
    let mut merged = Merged::default();
    // Each run is converted and merged at once, so that only one AST is in
    // memory at a time (the helper's address space is limited).
    if !rest.is_empty() || project_groups.is_empty() {
        let all = slang::Group {
            units: Some(rest.clone()),
            ..slang::Group::default()
        };
        let first = slang::run(exe, input, &all)?;
        let copies = duplicates(&first.diagnostics);
        let split = groups::split_by_duplicates(&rest, &copies);
        if split.len() > 1 {
            drop(first);
            for (root, units) in split {
                let g = slang::Group {
                    units: Some(units),
                    ..slang::Group::default()
                };
                let label = root.map_or_else(
                    || "the files outside every build".to_owned(),
                    |r| format!("the files under {r}/ outside every build"),
                );
                let run = slang::run(exe, input, &g)?;
                merged.absorb(run, &label, &files, &prov, &mut out)?;
            }
        } else {
            merged.absorb(
                first,
                "the files outside every build",
                &files,
                &prov,
                &mut out,
            )?;
        }
    }
    for g in &project_groups {
        let run = slang::run(exe, input, g)?;
        merged.absorb(run, &g.label, &files, &prov, &mut out)?;
    }
    let Merged {
        errors,
        binary,
        refs,
        ..
    } = merged;
    out.references.extend(refs.finish());
    coverage(input, &files, &errors, &binary, &mut out);
    let at = |l: &lutshark_model::Location| (l.path.to_string(), l.start.line(), l.start.column());
    out.symbols
        .sort_by(|a, b| (at(&a.location), &a.id).cmp(&(at(&b.location), &b.id)));
    out.references.sort_by_cached_key(|r| {
        (
            at(&r.location),
            format!("{:?}", r.target),
            format!("{:?}", r.kind),
        )
    });
    Ok(out)
}

/// Coverage: skipped (not Verilog, binary), partial (slang errors) or
/// indexed.
#[cfg(feature = "slang")]
fn coverage(
    input: &FrontendInput,
    files: &std::collections::BTreeMap<String, (RepoPath, Language)>,
    errors: &std::collections::BTreeMap<String, std::collections::BTreeSet<(u32, String)>>,
    binary: &std::collections::BTreeSet<String>,
    out: &mut FrontendOutput,
) {
    use lutshark_model::CoverageStatus;
    for f in &input.files {
        let lang = Language::from_path(&f.path);
        let status = if !files.contains_key(f.path.as_str()) {
            CoverageStatus::Skipped {
                reason: "not a Verilog or SystemVerilog file".to_owned(),
            }
        } else if binary.contains(f.path.as_str()) {
            CoverageStatus::Skipped {
                reason: "binary or encrypted content (for example encrypted IP), not analysed"
                    .to_owned(),
            }
        } else if let Some(list) = errors.get(f.path.as_str())
            && let Some((line, message)) = list.first()
        {
            CoverageStatus::Partial {
                reason: format!(
                    "{} slang error{}, the first at line {line}: {message}",
                    list.len(),
                    if list.len() == 1 { "" } else { "s" },
                ),
            }
        } else {
            CoverageStatus::Indexed
        };
        out.coverage.record(f.path.clone(), lang, status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_backend_no_file_is_accepted() {
        let fe = VerilogFrontend { backend: None };
        assert!(!fe.accepts(&RepoPath::new("rtl/top.v").unwrap()));
        assert!(fe.info().version.contains("no backend"));
        assert!(!VerilogFrontend::with_slang(Path::new("/nonexistent/slang")).available());
    }
}
