// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Projects found in the repository directory, and their indexing.
//!
//! The catalog scans `[repos] root`, keeps the versions (`latest` and
//! tags) of every project, and indexes each commit that is not in the
//! store yet. The store is keyed by commit id; the same commit in two
//! repositories has the same content and therefore the same index.
//!
//! Every file with a known language is accounted for in the coverage
//! report of its commit: processed by a frontend, or reported by the
//! indexer as skipped (no frontend for the language, symbolic link,
//! submodule) or failed (unreadable, too large).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use lutshark_git::{GitRepo, Limits, Version, discover};
use lutshark_model::{
    CommitId, CoverageStatus, Frontend, FrontendInfo, FrontendInput, FrontendOutput, Language,
    RepoPath, SourceFile,
};
use lutshark_store::IndexStore;
use serde::Deserialize;

/// The `[repos]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposConfig {
    /// Directory whose subdirectories are git repositories.
    pub root: PathBuf,
    /// Seconds between scans for new repositories, tags and commits.
    /// Default: 60.
    #[serde(default = "default_interval")]
    pub scan_interval_secs: u64,
    /// Files larger than this are neither shown nor indexed.
    /// Default: 4 MiB.
    #[serde(default = "default_max_file")]
    pub max_file_bytes: u64,
    /// At most this many versions per project are indexed (`latest` and
    /// the newest tags). Default: 50.
    #[serde(default = "default_max_versions")]
    pub max_versions: usize,
}

fn default_interval() -> u64 {
    60
}
fn default_max_file() -> u64 {
    4 << 20
}
fn default_max_versions() -> usize {
    50
}

impl ReposConfig {
    /// Read limits for repositories.
    #[must_use]
    pub fn limits(&self) -> Limits {
        Limits {
            max_file_bytes: self.max_file_bytes,
            ..Limits::default()
        }
    }
}

/// A project and its versions.
#[derive(Debug, Clone)]
pub struct ProjectInfo {
    /// URL-safe name.
    pub name: String,
    /// Opened repository.
    pub repo: GitRepo,
    /// `latest` first, then tags and branches, newest first.
    pub versions: Vec<Version>,
    /// Recent commits of `latest` (first-parent history), newest first.
    pub history: Vec<Version>,
}

impl ProjectInfo {
    /// The version with this name: `latest`, a tag, a branch or a full
    /// commit id. Looks into the repository for commits not listed.
    #[must_use]
    pub fn version(&self, name: &str) -> Option<Version> {
        self.versions
            .iter()
            .chain(&self.history)
            .find(|v| v.name == name)
            .cloned()
            .or_else(|| self.repo.resolve(name).ok())
    }
}

/// Number of recent commits offered in the version selector.
const HISTORY: usize = 30;

/// What the last scan found.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// When the scan finished.
    pub finished: Option<SystemTime>,
    /// Directories or repositories that were not taken, with the reason.
    pub skipped: Vec<(PathBuf, String)>,
    /// Commits indexed during the scan.
    pub indexed: usize,
}

/// All projects of the repository directory.
#[derive(Debug, Default)]
pub struct Catalog {
    projects: RwLock<BTreeMap<String, Arc<ProjectInfo>>>,
    report: RwLock<ScanReport>,
}

/// Name and version of the indexer, recorded as provenance of the
/// coverage entries it writes itself.
/// The indexer's own run (coverage of files no frontend took). Its version
/// names the build, so that a persistent store indexed by another build is
/// recognised and indexed again: frontends change between builds even
/// when their version numbers do not.
fn indexer_info() -> FrontendInfo {
    FrontendInfo {
        name: "indexer".to_owned(),
        version: format!("{}+{}", crate::VERSION, crate::BUILD_COMMIT),
    }
}

impl Catalog {
    /// Creates an empty catalog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// All projects, sorted by name.
    #[must_use]
    pub fn projects(&self) -> Vec<Arc<ProjectInfo>> {
        self.projects
            .read()
            .map(|p| p.values().cloned().collect())
            .unwrap_or_default()
    }

    /// The project with this name.
    #[must_use]
    pub fn project(&self, name: &str) -> Option<Arc<ProjectInfo>> {
        self.projects.read().ok()?.get(name).cloned()
    }

    /// The report of the last scan.
    #[must_use]
    pub fn report(&self) -> ScanReport {
        self.report.read().map(|r| r.clone()).unwrap_or_default()
    }

    /// Scans `config.root`, refreshes the project list and indexes every
    /// commit that is not in the store yet. Blocking; run it off the async
    /// runtime.
    pub fn scan(
        &self,
        config: &ReposConfig,
        store: &dyn IndexStore,
        frontends: &[Arc<dyn Frontend>],
    ) -> ScanReport {
        let mut report = ScanReport::default();
        let discovery = match discover(&config.root) {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(error = %e, "cannot scan repository directory");
                report.skipped.push((config.root.clone(), e.to_string()));
                report.finished = Some(SystemTime::now());
                self.set_report(report.clone());
                return report;
            }
        };
        report.skipped = discovery.skipped;
        let mut found = BTreeMap::new();
        for project in discovery.projects {
            let opened = GitRepo::open(&project.path, config.limits())
                .and_then(|repo| repo.versions().map(|v| (repo, v)));
            let (repo, versions) = match opened {
                Ok(x) => x,
                Err(e) => {
                    tracing::warn!(project = %project.name, error = %e, "repository skipped");
                    report.skipped.push((project.path, e.to_string()));
                    continue;
                }
            };
            let history = repo.history(HISTORY).unwrap_or_default();
            let info = ProjectInfo {
                name: project.name.clone(),
                repo,
                versions,
                history,
            };
            found.insert(project.name, Arc::new(info));
        }
        // Publish the projects before indexing: indexing a large repository
        // takes minutes, and until now every project was "not found" after a
        // restart. Versions not indexed yet say so on their pages.
        if let Ok(mut p) = self.projects.write() {
            p.clone_from(&found);
        }
        for info in found.values() {
            for v in info.versions.iter().take(config.max_versions) {
                match index_commit(&info.repo, &v.commit, store, frontends) {
                    Ok(true) => {
                        report.indexed += 1;
                        tracing::info!(project = %info.name, version = %v.name, commit = %v.commit.short(), "indexed");
                    }
                    Ok(false) => {}
                    Err(e) => {
                        tracing::error!(project = %info.name, version = %v.name, error = %e, "indexing failed");
                    }
                }
            }
        }
        report.finished = Some(SystemTime::now());
        self.set_report(report.clone());
        report
    }

    fn set_report(&self, report: ScanReport) {
        if let Ok(mut r) = self.report.write() {
            *r = report;
        }
    }
}

/// Indexes one commit unless the store already has it. Returns whether
/// anything was indexed.
///
/// # Errors
///
/// A description of the failure (repository unreadable, frontend error,
/// store refusing the output).
pub fn index_commit(
    repo: &GitRepo,
    commit: &CommitId,
    store: &dyn IndexStore,
    frontends: &[Arc<dyn Frontend>],
) -> Result<bool, String> {
    match store.frontends(commit) {
        Ok(runs) if runs.contains(&indexer_info()) => return Ok(false),
        Ok(runs) => {
            let by = runs
                .iter()
                .find(|r| r.name == "indexer")
                .map_or("an unknown build", |r| r.version.as_str());
            tracing::info!(commit = %commit.short(), %by, "indexed by another build; indexing again");
            store.forget(commit).map_err(|e| e.to_string())?;
        }
        Err(lutshark_store::StoreError::UnknownCommit(_)) => {}
        Err(e) => return Err(e.to_string()),
    }
    let walk = repo
        .walk(commit, |p| Language::from_path(p).is_some())
        .map_err(|e| e.to_string())?;

    let mut leftover = FrontendOutput::empty(indexer_info(), commit.clone());
    let mut taken: Vec<bool> = vec![false; walk.files.len()];
    let mut outputs = Vec::new();
    for fe in frontends {
        let mut files = Vec::new();
        for (i, f) in walk.files.iter().enumerate() {
            if taken[i] || !fe.accepts(&f.path) {
                continue;
            }
            if let Ok(content) = &f.content {
                taken[i] = true;
                files.push(SourceFile {
                    path: f.path.clone(),
                    content: content.clone(),
                });
            }
        }
        if files.is_empty() {
            continue;
        }
        let input = FrontendInput {
            commit: commit.clone(),
            files,
        };
        let out = fe.index(&input).map_err(|e| e.to_string())?;
        let issues = out.validate(&input);
        if !issues.is_empty() {
            let first: Vec<String> = issues
                .iter()
                .take(3)
                .map(|i| serde_json::to_string(i).unwrap_or_default())
                .collect();
            return Err(format!(
                "frontend {} broke {} model invariant(s), first: {}",
                fe.info().name,
                issues.len(),
                first.join("; ")
            ));
        }
        outputs.push(out);
    }
    for (i, f) in walk.files.iter().enumerate() {
        if taken[i] {
            continue;
        }
        let language = Language::from_path(&f.path);
        let status = match &f.content {
            Err(reason) => CoverageStatus::Failed {
                reason: reason.clone(),
            },
            Ok(_) => CoverageStatus::Skipped {
                reason: format!(
                    "no frontend for {}",
                    language.map_or_else(|| "this file".to_owned(), language_name)
                ),
            },
        };
        leftover.coverage.record(f.path.clone(), language, status);
    }
    for (path, reason) in &walk.skipped {
        if let Ok(p) = RepoPath::new(path.clone()) {
            let language = Language::from_path(&p);
            leftover.coverage.record(
                p,
                language,
                CoverageStatus::Skipped {
                    reason: reason.clone(),
                },
            );
        } else {
            tracing::warn!(path = %path, %reason, "entry with invalid path not indexed");
        }
    }
    outputs.push(leftover);
    link_constraints(&mut outputs);
    crate::platform::link(&mut outputs);
    for out in outputs {
        store.put(out).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// Links names in Tcl constraint references (`[get_ports clk]`, `-to
/// led[0]`) to ports of the top-level entity named by the QSF
/// (`TOP_LEVEL_ENTITY`).
///
/// * Top-level entity known and exactly one port of it with that name:
///   `resolved`.
/// * No top-level entity known, but exactly one port with that name in the
///   whole commit: `heuristic`.
/// * Otherwise the reference stays `unresolved` and its detail says why.
///
/// Patterns with wildcards or hierarchy (`*`, `?`, `|`) are left as they
/// are. The `TOP_LEVEL_ENTITY` references themselves are linked to the
/// module or entity when exactly one has that name.
#[allow(clippy::too_many_lines)] // collect symbols, then link, in one pass
fn link_constraints(outputs: &mut [FrontendOutput]) {
    use std::collections::{BTreeMap, BTreeSet};

    use lutshark_model::{Confidence, ReferenceKind, ReferenceTarget, SymbolId, SymbolKind};

    let key = |s: &str| s.to_ascii_lowercase();
    let tcl = lutshark_tcl::TclFrontend::new().info().name;
    let mut tops: BTreeSet<String> = BTreeSet::new();
    for o in outputs.iter().filter(|o| o.frontend.name == tcl) {
        for r in &o.references {
            if r.detail.as_deref() == Some(lutshark_tcl::TOP_LEVEL_DETAIL)
                && let ReferenceTarget::Unresolved { name } = &r.target
            {
                tops.insert(key(name));
            }
        }
    }
    let mut units: BTreeMap<String, Vec<(SymbolId, String)>> = BTreeMap::new();
    let mut top_ports: BTreeMap<String, Vec<(SymbolId, String)>> = BTreeMap::new();
    let mut all_ports: BTreeMap<String, Vec<SymbolId>> = BTreeMap::new();
    let symbols: Vec<_> = outputs.iter().flat_map(|o| o.symbols.iter()).collect();
    let top_ids: BTreeSet<&SymbolId> = symbols
        .iter()
        .filter(|s| matches!(s.kind, SymbolKind::Module | SymbolKind::Entity))
        .filter(|s| tops.contains(&key(&s.name)))
        .map(|s| &s.id)
        .collect();
    for s in &symbols {
        match s.kind {
            SymbolKind::Module | SymbolKind::Entity => units
                .entry(key(&s.name))
                .or_default()
                .push((s.id.clone(), s.name.clone())),
            SymbolKind::Port => {
                all_ports
                    .entry(key(&s.name))
                    .or_default()
                    .push(s.id.clone());
                if let Some(parent) = s.parent.as_ref().filter(|p| top_ids.contains(p)) {
                    let top = symbols
                        .iter()
                        .find(|u| &u.id == parent)
                        .map_or_else(String::new, |u| u.name.clone());
                    top_ports
                        .entry(key(&s.name))
                        .or_default()
                        .push((s.id.clone(), top));
                }
            }
            _ => {}
        }
    }
    for o in outputs.iter_mut().filter(|o| o.frontend.name == tcl) {
        for r in &mut o.references {
            let ReferenceTarget::Unresolved { name } = &r.target else {
                continue;
            };
            let name = name.clone();
            let detail = r.detail.clone().unwrap_or_default();
            if r.kind == ReferenceKind::Use && detail == lutshark_tcl::TOP_LEVEL_DETAIL {
                if let Some([(id, _)]) = units.get(&key(&name)).map(Vec::as_slice) {
                    r.target = ReferenceTarget::Symbol { id: id.clone() };
                    r.confidence = Confidence::Resolved;
                }
                continue;
            }
            if r.kind != ReferenceKind::Constraint || name.contains(['*', '?', '|']) {
                continue;
            }
            let (target, confidence, note) = if tops.is_empty() {
                match all_ports.get(&key(&name)).map(Vec::as_slice) {
                    Some([id]) => (
                        Some(id.clone()),
                        Confidence::Heuristic,
                        "only port with this name; no TOP_LEVEL_ENTITY known".to_owned(),
                    ),
                    _ => (
                        None,
                        Confidence::Unresolved,
                        "no TOP_LEVEL_ENTITY known".to_owned(),
                    ),
                }
            } else {
                match top_ports.get(&key(&name)).map(Vec::as_slice) {
                    Some([(id, top)]) => (
                        Some(id.clone()),
                        Confidence::Resolved,
                        format!("port of top-level entity {top}"),
                    ),
                    Some(many) if many.len() > 1 => (
                        None,
                        Confidence::Unresolved,
                        format!("{} top-level ports match", many.len()),
                    ),
                    _ => (
                        None,
                        Confidence::Unresolved,
                        "no top-level port with this name".to_owned(),
                    ),
                }
            };
            if let Some(id) = target {
                r.target = ReferenceTarget::Symbol { id };
                r.confidence = confidence;
            }
            r.detail = Some(format!("{detail} \u{2014} {note}"));
        }
    }
}

/// Lowercase language name as used in JSON.
#[must_use]
pub fn language_name(l: Language) -> String {
    serde_json::to_value(l)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Whether `root` exists and is a directory (for startup warnings).
#[must_use]
pub fn root_usable(root: &Path) -> bool {
    root.is_dir()
}
