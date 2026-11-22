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

    /// The project whose repository has `commit` (for git submodules;
    /// nothing is fetched).
    #[must_use]
    pub fn owner_of(&self, commit: &CommitId) -> Option<Arc<ProjectInfo>> {
        self.projects
            .read()
            .ok()?
            .values()
            .find(|p| p.repo.has_commit(commit))
            .cloned()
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
                match index_commit(&info.repo, &v.commit, store, frontends, &|c| {
                    self.owner_of(c)
                }) {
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

/// Mounts the submodules of `walk` whose commit a project has (ADR-0015):
/// their files join the walk under the submodule's path; a submodule no
/// project has is reported as skipped, with its URL and commit.
fn mount_submodules(
    walk: &mut lutshark_git::Walk,
    repo: &GitRepo,
    commit: &CommitId,
    owner: &dyn Fn(&CommitId) -> Option<Arc<ProjectInfo>>,
    depth: usize,
) -> Result<(), String> {
    let urls = repo.submodule_urls(commit);
    for (at, sub) in std::mem::take(&mut walk.submodules) {
        let url = urls
            .get(at.as_str())
            .map_or("(no URL in .gitmodules)", String::as_str);
        let Some(info) = owner(&sub).filter(|_| depth < crate::submodules::MAX_DEPTH) else {
            walk.skipped.push((
                at.to_string(),
                format!(
                    "git submodule {url} at commit {}: no project in the repositories directory \
                     has that commit, so its files are not indexed",
                    sub.short()
                ),
            ));
            continue;
        };
        let mut inner = info
            .repo
            .walk(&sub, |p| Language::from_path(p).is_some())
            .map_err(|e| format!("submodule {at}: {e}"))?;
        mount_submodules(&mut inner, &info.repo, &sub, owner, depth + 1)?;
        let prefix = |p: &str| format!("{at}/{p}");
        for f in inner.files {
            if let Ok(path) = RepoPath::new(prefix(f.path.as_str())) {
                walk.files.push(lutshark_git::WalkedFile {
                    path,
                    content: f.content,
                });
            }
        }
        for (p, reason) in inner.skipped {
            walk.skipped.push((prefix(&p), reason));
        }
    }
    walk.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(())
}

/// The Quartus projects of a commit's files (QSF and QIP read in the Tcl
/// sandbox), restricted to files present in the commit.
fn projects_of(files: &[lutshark_git::WalkedFile]) -> Vec<lutshark_model::Project> {
    let present: std::collections::BTreeSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // Quartus projects are often written on Windows, where "NEORV32/rtl"
    // and "neorv32/rtl" are the same directory: exact match first, then
    // the only path that differs in letter case.
    let mut folded: std::collections::BTreeMap<String, Vec<&str>> =
        std::collections::BTreeMap::new();
    for p in &present {
        folded.entry(p.to_lowercase()).or_default().push(p);
    }
    let lookup = |p: &str| -> Option<String> {
        if present.contains(p) {
            return Some(p.to_owned());
        }
        match folded.get(&p.to_lowercase()).map(Vec::as_slice) {
            Some([one]) => Some((*one).to_owned()),
            _ => None,
        }
    };
    let project_files: Vec<SourceFile> = files
        .iter()
        .filter(|f| {
            matches!(
                Language::from_path(&f.path),
                Some(Language::Qsf | Language::Qip)
            )
        })
        .filter_map(|f| {
            Some(SourceFile {
                path: f.path.clone(),
                content: f.content.as_ref().ok()?.clone(),
            })
        })
        .collect();
    lutshark_tcl::projects(&project_files, &lookup)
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
    owner: &dyn Fn(&CommitId) -> Option<Arc<ProjectInfo>>,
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
    let mut walk = repo
        .walk(commit, |p| Language::from_path(p).is_some())
        .map_err(|e| e.to_string())?;
    mount_submodules(&mut walk, repo, commit, owner, 0)?;

    // Quartus projects from the QSF and QIP files (ADR-0014), so that the
    // HDL frontends compile each project with its own files.
    let projects = projects_of(&walk.files);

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
            projects: projects.clone(),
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
    crate::hdl_link::link(&mut outputs);
    crate::constraints::link(&mut outputs);
    crate::platform::link(&mut outputs);
    for out in outputs {
        store.put(out).map_err(|e| e.to_string())?;
    }
    Ok(true)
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
