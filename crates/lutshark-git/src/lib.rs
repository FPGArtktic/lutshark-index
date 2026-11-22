// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Read-only access to the git repositories that lutshark-index indexes.
//!
//! Repositories are placed as subdirectories of a root directory (bare or
//! with a work tree); each one is a *project*. A project's *versions* are
//! `latest` (the commit `HEAD` points to) and every tag, in the spirit of
//! Bootlin Elixir.
//!
//! # Invariants
//!
//! * Indexed repositories are hostile input. They are opened with
//!   [`gix::open::Options::isolated`]: no global or system git
//!   configuration, no environment, nothing outside the repository. Only
//!   objects and references are read: no work tree, no checkout, no hooks,
//!   no external program, no network.
//! * Every path handed out is a validated [`RepoPath`]; tree entries whose
//!   names cannot form one are reported, never silently dropped.
//! * Reads are bounded: file size ([`Limits::max_file_bytes`]), number of
//!   tree entries ([`Limits::max_entries`]) and tree depth
//!   ([`Limits::max_depth`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gix::bstr::ByteSlice as _;
use lutshark_model::{CommitId, RepoPath};
use thiserror::Error;

/// Version name that stands for the commit `HEAD` points to.
pub const LATEST: &str = "latest";

/// Failure to read a repository.
#[derive(Debug, Error)]
pub enum GitError {
    /// The repository cannot be opened.
    #[error("cannot open repository {path}: {reason}")]
    Open {
        /// Repository directory.
        path: String,
        /// Error from gix.
        reason: String,
    },
    /// The version (tag or `latest`) does not exist.
    #[error("unknown version {0:?}")]
    UnknownVersion(String),
    /// The path does not exist in that commit.
    #[error("no such path {0:?}")]
    NotFound(String),
    /// The path names a directory where a file was expected, or the other
    /// way round.
    #[error("{0:?} is not a {1}")]
    WrongKind(String, &'static str),
    /// A file is larger than the configured limit.
    #[error("{path} is {size} bytes, larger than the limit of {limit} bytes")]
    TooLarge {
        /// The file.
        path: String,
        /// Its size.
        size: u64,
        /// The limit.
        limit: u64,
    },
    /// A limit on the number of entries or the depth was exceeded.
    #[error("tree too large: {0}")]
    Limit(String),
    /// Any other error reported by gix.
    #[error("git: {0}")]
    Git(String),
}

fn git(e: impl std::fmt::Display) -> GitError {
    GitError::Git(e.to_string())
}

/// Bounds on what is read from one repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Files larger than this are not read.
    pub max_file_bytes: u64,
    /// Maximum number of tree entries visited in one walk.
    pub max_entries: usize,
    /// Maximum directory depth.
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 4 << 20,
            max_entries: 200_000,
            max_depth: 64,
        }
    }
}

/// A repository found below the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// Name used in URLs: the directory name without a `.git` suffix.
    pub name: String,
    /// Repository directory.
    pub path: PathBuf,
}

/// Result of scanning the root directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Repositories found, sorted by name.
    pub projects: Vec<Project>,
    /// Directories that were not taken, with the reason.
    pub skipped: Vec<(PathBuf, String)>,
}

/// Whether `name` may be used as a project name (and thus in URLs).
#[must_use]
pub fn is_valid_project_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn looks_like_repo(dir: &Path) -> bool {
    dir.join(".git").exists() || (dir.join("HEAD").is_file() && dir.join("objects").is_dir())
}

/// Lists the repositories in the immediate subdirectories of `root`.
///
/// Hidden entries are ignored. Other directories that are not git
/// repositories or have names unusable in URLs are reported in
/// [`Discovery::skipped`].
///
/// # Errors
///
/// [`GitError::Open`] if `root` cannot be read.
pub fn discover(root: &Path) -> Result<Discovery, GitError> {
    let rd = std::fs::read_dir(root).map_err(|e| GitError::Open {
        path: root.display().to_string(),
        reason: e.to_string(),
    })?;
    let mut out = Discovery::default();
    let mut seen = BTreeMap::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') || !path.is_dir() {
            continue;
        }
        if !looks_like_repo(&path) {
            out.skipped.push((path, "not a git repository".to_owned()));
            continue;
        }
        let name = file_name
            .strip_suffix(".git")
            .unwrap_or(&file_name)
            .to_owned();
        if !is_valid_project_name(&name) {
            out.skipped.push((
                path,
                "name must consist of letters, digits, '-', '_' and '.'".to_owned(),
            ));
            continue;
        }
        if let Some(other) = seen.insert(name.clone(), path.clone()) {
            out.skipped.push((
                path,
                format!("project name {name:?} already used by {}", other.display()),
            ));
            continue;
        }
        out.projects.push(Project { name, path });
    }
    out.projects.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// What a version name points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionKind {
    /// The commit `HEAD` points to, with the branch name if `HEAD` is a
    /// symbolic reference.
    Latest {
        /// Branch name, for example `main`.
        branch: Option<String>,
    },
    /// A tag (lightweight or annotated), peeled to its commit.
    Tag,
    /// A local branch (`main`) or remote-tracking branch (`origin/dev`).
    Branch,
    /// A single commit, addressed by its full id.
    Commit {
        /// First line of the commit message.
        summary: String,
    },
}

/// A browsable version of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// `latest` or the tag name.
    pub name: String,
    /// The commit.
    pub commit: CommitId,
    /// Committer time of the commit, seconds since the Unix epoch.
    pub time: i64,
    /// What the name refers to.
    pub kind: VersionKind,
}

/// Kind of a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    /// A subdirectory.
    Dir,
    /// A regular or executable file.
    File,
    /// A symbolic link (its target is not followed).
    Symlink,
    /// A git submodule (its content is not part of this repository).
    Submodule,
}

/// One entry of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// File name.
    pub name: String,
    /// Kind of entry.
    pub kind: EntryKind,
    /// Size in bytes for files.
    pub size: Option<u64>,
}

/// A file of a full tree walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkedFile {
    /// Path of the file.
    pub path: RepoPath,
    /// Content, or why it was not read.
    pub content: Result<Vec<u8>, String>,
}

/// Result of walking a whole tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    /// Regular files, sorted by path.
    pub files: Vec<WalkedFile>,
    /// Entries that are not regular files or whose names do not form a
    /// valid path, with the reason. Nothing is dropped silently.
    pub skipped: Vec<(String, String)>,
    /// Git submodules: path and the commit of the other repository they
    /// point at. Their content is not part of this repository.
    pub submodules: Vec<(RepoPath, CommitId)>,
    /// Symbolic links, wanted or not: path and target as recorded
    /// (untrusted text, at most [`MAX_LINK_TARGET`] bytes; longer targets
    /// are left out). Nothing follows them on a file system; they let
    /// build descriptions name files through a link, as a checkout would.
    pub symlinks: Vec<(RepoPath, String)>,
}

/// Longest symbolic link target that is reported.
pub const MAX_LINK_TARGET: usize = 1024;

/// Metadata of one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    /// The commit.
    pub id: CommitId,
    /// Author name, as recorded (untrusted text).
    pub author: String,
    /// Author e-mail, as recorded (untrusted text).
    pub email: String,
    /// Author time, seconds since the Unix epoch.
    pub time: i64,
    /// Committer name, if different from the author.
    pub committer: Option<String>,
    /// First line of the message.
    pub summary: String,
    /// Full message.
    pub message: String,
    /// Parent commits.
    pub parents: Vec<CommitId>,
}

/// Commits from one version back to another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitRange {
    /// Commits reachable from the newer version along first parents,
    /// newest first, stopping before the older one.
    pub commits: Vec<CommitInfo>,
    /// Whether the older version was reached (it is an ancestor).
    pub reached: bool,
    /// Whether the list was cut at the limit.
    pub truncated: bool,
}

/// How a path differs between two commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    /// Only in the new commit.
    Added,
    /// Only in the old commit.
    Deleted,
    /// In both, with different content or mode.
    Modified,
}

/// One changed file between two commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Path of the file (directories are expanded into their files).
    pub path: String,
    /// What happened to it.
    pub kind: ChangeKind,
}

/// A tree entry for diffing: is a tree, object id, mode bits.
type DiffEntry = (bool, gix::ObjectId, u16);

fn subtree(e: Option<&DiffEntry>) -> Option<gix::ObjectId> {
    e.filter(|e| e.0).map(|e| e.1)
}

fn blob(e: Option<&DiffEntry>) -> Option<&DiffEntry> {
    e.filter(|e| !e.0)
}

/// An opened repository. Cheap to share between threads.
#[derive(Clone)]
pub struct GitRepo {
    repo: gix::ThreadSafeRepository,
    limits: Limits,
}

impl std::fmt::Debug for GitRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitRepo")
            .field("path", &self.repo.path())
            .finish_non_exhaustive()
    }
}

fn commit_id(id: gix::ObjectId) -> Result<CommitId, GitError> {
    CommitId::new(id.to_string()).map_err(git)
}

fn object_id(c: &CommitId) -> Result<gix::ObjectId, GitError> {
    gix::ObjectId::from_hex(c.as_str().as_bytes()).map_err(git)
}

impl GitRepo {
    /// Opens the repository at `path` in isolated mode.
    ///
    /// # Errors
    ///
    /// [`GitError::Open`] if it is not a readable git repository.
    pub fn open(path: &Path, limits: Limits) -> Result<Self, GitError> {
        let repo =
            gix::open_opts(path, gix::open::Options::isolated()).map_err(|e| GitError::Open {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
        Ok(Self {
            repo: repo.into_sync(),
            limits,
        })
    }

    /// `latest` first (if `HEAD` resolves), then tags from newest to
    /// oldest commit, ties broken by name.
    ///
    /// Tags that cannot be peeled to a commit are left out (tags of trees
    /// or blobs have no source tree to browse).
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if the references cannot be read.
    pub fn versions(&self) -> Result<Vec<Version>, GitError> {
        let repo = self.repo.to_thread_local();
        let mut out = Vec::new();
        if let Ok(head) = repo.head_commit() {
            let branch = repo
                .head_name()
                .ok()
                .flatten()
                .map(|n| n.shorten().to_str_lossy().into_owned());
            out.push(Version {
                name: LATEST.to_owned(),
                commit: commit_id(head.id)?,
                time: head.time().map_or(0, |t| t.seconds),
                kind: VersionKind::Latest { branch },
            });
        }
        let platform = repo.references().map_err(git)?;
        let mut tags = Vec::new();
        for r in platform.tags().map_err(git)? {
            let Ok(mut r) = r else { continue };
            let name = r.name().shorten().to_str_lossy().into_owned();
            if name == LATEST || name.chars().any(char::is_control) {
                continue;
            }
            let Ok(commit) = r.peel_to_commit() else {
                continue;
            };
            tags.push(Version {
                name,
                commit: commit_id(commit.id)?,
                time: commit.time().map_or(0, |t| t.seconds),
                kind: VersionKind::Tag,
            });
        }
        tags.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.name.cmp(&a.name)));
        out.extend(tags);

        let mut branches = Vec::new();
        let local = platform.local_branches().map_err(git)?;
        let remote = platform.remote_branches().map_err(git)?;
        for r in local.chain(remote) {
            let Ok(mut r) = r else { continue };
            let name = r.name().shorten().to_str_lossy().into_owned();
            let taken = out.iter().any(|v: &Version| v.name == name);
            if name.ends_with("/HEAD") || taken || name.chars().any(char::is_control) {
                continue;
            }
            let Ok(commit) = r.peel_to_commit() else {
                continue;
            };
            branches.push(Version {
                name,
                commit: commit_id(commit.id)?,
                time: commit.time().map_or(0, |t| t.seconds),
                kind: VersionKind::Branch,
            });
        }
        branches.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
        out.extend(branches);
        Ok(out)
    }

    fn info_of(c: &gix::Commit<'_>) -> Result<CommitInfo, GitError> {
        let message = c.message_raw_sloppy().to_str_lossy().into_owned();
        let summary = message.lines().next().unwrap_or("").trim().to_owned();
        let (author, email, time) = match c.author() {
            Ok(a) => (
                a.name.to_str_lossy().trim().to_owned(),
                a.email.to_str_lossy().trim().to_owned(),
                a.seconds(),
            ),
            Err(_) => (String::new(), String::new(), 0),
        };
        let committer = c
            .committer()
            .ok()
            .map(|s| s.name.to_str_lossy().trim().to_owned())
            .filter(|n| *n != author);
        let parents = c
            .parent_ids()
            .map(|p| commit_id(p.detach()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CommitInfo {
            id: commit_id(c.id)?,
            author,
            email,
            time,
            committer,
            summary,
            message: message.trim_end().to_owned(),
            parents,
        })
    }

    /// Metadata of `commit`.
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if the commit cannot be read.
    pub fn commit_info(&self, commit: &CommitId) -> Result<CommitInfo, GitError> {
        let repo = self.repo.to_thread_local();
        let c = repo.find_commit(object_id(commit)?).map_err(git)?;
        Self::info_of(&c)
    }

    /// Commits from `new` back to (not including) `old` along first
    /// parents, at most `limit`. If `old` is not an ancestor of `new`, the
    /// walk stops at `limit` or the root and `reached` is false.
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if objects cannot be read.
    pub fn commits_between(
        &self,
        old: &CommitId,
        new: &CommitId,
        limit: usize,
    ) -> Result<CommitRange, GitError> {
        let repo = self.repo.to_thread_local();
        let stop = object_id(old)?;
        let mut c = repo.find_commit(object_id(new)?).map_err(git)?;
        let mut range = CommitRange::default();
        loop {
            if c.id == stop {
                range.reached = true;
                break;
            }
            if range.commits.len() >= limit {
                range.truncated = true;
                break;
            }
            range.commits.push(Self::info_of(&c)?);
            let Some(parent) = c.parent_ids().next() else {
                break;
            };
            let Ok(next) = repo.find_commit(parent.detach()) else {
                break;
            };
            c = next;
        }
        Ok(range)
    }

    fn commit_version(c: &gix::Commit<'_>) -> Result<Version, GitError> {
        let summary = c
            .message_raw_sloppy()
            .lines()
            .next()
            .map(|l| l.to_str_lossy().into_owned())
            .unwrap_or_default();
        Ok(Version {
            name: c.id.to_string(),
            commit: commit_id(c.id)?,
            time: c.time().map_or(0, |t| t.seconds),
            kind: VersionKind::Commit { summary },
        })
    }

    /// The last `limit` commits reachable from `HEAD` along first parents,
    /// newest first.
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if objects cannot be read.
    pub fn history(&self, limit: usize) -> Result<Vec<Version>, GitError> {
        let repo = self.repo.to_thread_local();
        let Ok(mut c) = repo.head_commit() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        while out.len() < limit {
            out.push(Self::commit_version(&c)?);
            let Some(parent) = c.parent_ids().next() else {
                break;
            };
            // In a shallow clone the parent object is missing: history
            // simply ends there.
            let Ok(next) = repo.find_commit(parent.detach()) else {
                break;
            };
            c = next;
        }
        Ok(out)
    }

    /// Resolves a version name to its commit.
    ///
    /// # Errors
    ///
    /// [`GitError::UnknownVersion`] if there is no such version.
    pub fn resolve(&self, version: &str) -> Result<Version, GitError> {
        if let Some(v) = self.versions()?.into_iter().find(|v| v.name == version) {
            return Ok(v);
        }
        // A full commit id.
        if let Ok(id) = CommitId::new(version) {
            let repo = self.repo.to_thread_local();
            if let Ok(c) = repo.find_commit(object_id(&id)?) {
                return Self::commit_version(&c);
            }
        }
        Err(GitError::UnknownVersion(version.to_owned()))
    }

    fn tree_at<'r>(
        repo: &'r gix::Repository,
        commit: &CommitId,
        dir: Option<&RepoPath>,
    ) -> Result<gix::Tree<'r>, GitError> {
        let root = repo
            .find_commit(object_id(commit)?)
            .map_err(git)?
            .tree()
            .map_err(git)?;
        let Some(dir) = dir else { return Ok(root) };
        let entry = root
            .lookup_entry_by_path(dir.as_str())
            .map_err(git)?
            .ok_or_else(|| GitError::NotFound(dir.to_string()))?;
        if !entry.mode().is_tree() {
            return Err(GitError::WrongKind(dir.to_string(), "directory"));
        }
        repo.find_tree(entry.object_id()).map_err(git)
    }

    /// Lists a directory (`None` for the root): directories first, then by
    /// name.
    ///
    /// # Errors
    ///
    /// [`GitError::NotFound`] or [`GitError::WrongKind`] if `dir` is not a
    /// directory of `commit`.
    pub fn list_dir(
        &self,
        commit: &CommitId,
        dir: Option<&RepoPath>,
    ) -> Result<Vec<DirEntry>, GitError> {
        let repo = self.repo.to_thread_local();
        let tree = Self::tree_at(&repo, commit, dir)?;
        let mut out = Vec::new();
        for e in tree.iter() {
            let e = e.map_err(git)?;
            let mode = e.mode();
            let name = e.filename().to_str_lossy().into_owned();
            let (kind, size) = if mode.is_tree() {
                (EntryKind::Dir, None)
            } else if mode.is_commit() {
                (EntryKind::Submodule, None)
            } else if mode.is_link() {
                (EntryKind::Symlink, None)
            } else {
                let size = repo.find_header(e.object_id()).map(|h| h.size()).ok();
                (EntryKind::File, size)
            };
            out.push(DirEntry { name, kind, size });
            if out.len() > self.limits.max_entries {
                return Err(GitError::Limit("directory has too many entries".to_owned()));
            }
        }
        out.sort_by(|a, b| {
            (a.kind != EntryKind::Dir)
                .cmp(&(b.kind != EntryKind::Dir))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    /// Whether `path` is a directory in `commit`.
    ///
    /// # Errors
    ///
    /// [`GitError::NotFound`] if the path does not exist.
    pub fn is_dir(&self, commit: &CommitId, path: &RepoPath) -> Result<bool, GitError> {
        let repo = self.repo.to_thread_local();
        let root = Self::tree_at(&repo, commit, None)?;
        let entry = root
            .lookup_entry_by_path(path.as_str())
            .map_err(git)?
            .ok_or_else(|| GitError::NotFound(path.to_string()))?;
        Ok(entry.mode().is_tree())
    }

    /// Reads a file.
    ///
    /// # Errors
    ///
    /// [`GitError::NotFound`], [`GitError::WrongKind`] (directory, link or
    /// submodule) or [`GitError::TooLarge`].
    pub fn read_file(&self, commit: &CommitId, path: &RepoPath) -> Result<Vec<u8>, GitError> {
        let repo = self.repo.to_thread_local();
        let root = Self::tree_at(&repo, commit, None)?;
        let entry = root
            .lookup_entry_by_path(path.as_str())
            .map_err(git)?
            .ok_or_else(|| GitError::NotFound(path.to_string()))?;
        let mode = entry.mode();
        if !mode.is_blob() || mode.is_link() {
            return Err(GitError::WrongKind(path.to_string(), "file"));
        }
        self.read_blob(&repo, entry.object_id(), path.as_str())
    }

    fn read_blob(
        &self,
        repo: &gix::Repository,
        id: gix::ObjectId,
        path: &str,
    ) -> Result<Vec<u8>, GitError> {
        let size = repo.find_header(id).map_err(git)?.size();
        if size > self.limits.max_file_bytes {
            return Err(GitError::TooLarge {
                path: path.to_owned(),
                size,
                limit: self.limits.max_file_bytes,
            });
        }
        Ok(repo.find_blob(id).map_err(git)?.take_data())
    }

    /// Commits that changed `path` (added, modified or deleted it), newest
    /// first, following first parents from `HEAD`. At most `limit` commits
    /// are returned and at most `scan` commits are examined. Renames are
    /// not followed.
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if objects cannot be read.
    pub fn file_history(
        &self,
        path: &RepoPath,
        limit: usize,
        scan: usize,
    ) -> Result<Vec<Version>, GitError> {
        let repo = self.repo.to_thread_local();
        let Ok(mut c) = repo.head_commit() else {
            return Ok(Vec::new());
        };
        let blob_at = |commit: &gix::Commit<'_>| -> Option<gix::ObjectId> {
            let tree = commit.tree().ok()?;
            tree.lookup_entry_by_path(path.as_str())
                .ok()
                .flatten()
                .map(|e| e.object_id())
        };
        let mut out = Vec::new();
        let mut here = blob_at(&c);
        for _ in 0..scan {
            let parent = c
                .parent_ids()
                .next()
                .and_then(|p| repo.find_commit(p.detach()).ok());
            let before = parent.as_ref().and_then(blob_at);
            if here != before {
                out.push(Self::commit_version(&c)?);
                if out.len() >= limit {
                    break;
                }
            }
            let Some(p) = parent else { break };
            c = p;
            here = before;
        }
        Ok(out)
    }

    /// Files that differ between `old` and `new`, sorted by path. A
    /// directory that appears or disappears contributes all its files.
    ///
    /// # Errors
    ///
    /// [`GitError::Limit`] if the trees are too large, [`GitError::Git`]
    /// if objects cannot be read.
    pub fn diff(&self, old: &CommitId, new: &CommitId) -> Result<Vec<Change>, GitError> {
        let repo = self.repo.to_thread_local();
        let old_tree = Self::tree_at(&repo, old, None)?.id;
        let new_tree = Self::tree_at(&repo, new, None)?.id;
        let mut out = Vec::new();
        let mut budget = self.limits.max_entries;
        self.diff_trees(
            &repo,
            Some(old_tree),
            Some(new_tree),
            "",
            0,
            &mut budget,
            &mut out,
        )?;
        out.sort_by(|x, y| x.path.cmp(&y.path));
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)] // recursion state; private helper
    fn diff_trees(
        &self,
        repo: &gix::Repository,
        old_tree: Option<gix::ObjectId>,
        new_tree: Option<gix::ObjectId>,
        prefix: &str,
        depth: usize,
        budget: &mut usize,
        out: &mut Vec<Change>,
    ) -> Result<(), GitError> {
        if old_tree == new_tree {
            return Ok(());
        }
        if depth > self.limits.max_depth {
            return Err(GitError::Limit(format!(
                "deeper than {} levels",
                self.limits.max_depth
            )));
        }
        // name -> (is_tree, id)
        let entries = |id: Option<gix::ObjectId>| -> Result<BTreeMap<String, DiffEntry>, GitError> {
            let mut m = BTreeMap::new();
            if let Some(id) = id {
                for e in repo.find_tree(id).map_err(git)?.iter() {
                    let e = e.map_err(git)?;
                    let mode = e.mode();
                    m.insert(
                        e.filename().to_str_lossy().into_owned(),
                        (mode.is_tree(), e.object_id(), mode.value()),
                    );
                }
            }
            Ok(m)
        };
        let (left, right) = (entries(old_tree)?, entries(new_tree)?);
        let names: std::collections::BTreeSet<&String> = left.keys().chain(right.keys()).collect();
        for name in names {
            *budget = budget.checked_sub(1).ok_or_else(|| {
                GitError::Limit(format!("more than {} entries", self.limits.max_entries))
            })?;
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let before = left.get(name);
            let after = right.get(name);
            // Subtrees on either side.
            if subtree(before).is_some() || subtree(after).is_some() {
                self.diff_trees(
                    repo,
                    subtree(before),
                    subtree(after),
                    &path,
                    depth + 1,
                    budget,
                    out,
                )?;
            }
            match (blob(before), blob(after)) {
                (Some(was), Some(now)) if was.1 != now.1 || was.2 != now.2 => out.push(Change {
                    path,
                    kind: ChangeKind::Modified,
                }),
                (Some(_), None) => out.push(Change {
                    path,
                    kind: ChangeKind::Deleted,
                }),
                (None, Some(_)) => out.push(Change {
                    path,
                    kind: ChangeKind::Added,
                }),
                _ => {}
            }
        }
        Ok(())
    }

    /// Walks the whole tree of `commit` and reads every regular file for
    /// which `want` returns true. Files that are not wanted are not read
    /// and not listed.
    ///
    /// # Errors
    ///
    /// [`GitError::Limit`] if the tree has too many entries or is too deep,
    /// [`GitError::Git`] if objects cannot be read.
    pub fn walk(
        &self,
        commit: &CommitId,
        mut want: impl FnMut(&RepoPath) -> bool,
    ) -> Result<Walk, GitError> {
        let repo = self.repo.to_thread_local();
        let root = Self::tree_at(&repo, commit, None)?;
        let mut out = Walk::default();
        let mut visited = 0usize;
        let mut stack = vec![(root.id, String::new(), 0usize)];
        while let Some((tree_id, prefix, depth)) = stack.pop() {
            if depth > self.limits.max_depth {
                return Err(GitError::Limit(format!(
                    "deeper than {} levels",
                    self.limits.max_depth
                )));
            }
            let tree = repo.find_tree(tree_id).map_err(git)?;
            for e in tree.iter() {
                let e = e.map_err(git)?;
                visited += 1;
                if visited > self.limits.max_entries {
                    return Err(GitError::Limit(format!(
                        "more than {} entries",
                        self.limits.max_entries
                    )));
                }
                let name = e.filename().to_str_lossy().into_owned();
                let full = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                };
                let mode = e.mode();
                if mode.is_tree() {
                    stack.push((e.object_id(), full, depth + 1));
                    continue;
                }
                let Ok(path) = RepoPath::new(full.clone()) else {
                    out.skipped
                        .push((full, "path is not a valid repository path".to_owned()));
                    continue;
                };
                // Submodules are reported whatever `want` says: a directory
                // name says nothing about the files inside.
                if mode.is_commit() {
                    match CommitId::new(e.object_id().to_hex().to_string()) {
                        Ok(c) => out.submodules.push((path, c)),
                        Err(_) => out
                            .skipped
                            .push((full, "submodule with an invalid commit id".to_owned())),
                    }
                    continue;
                }
                if mode.is_link()
                    && let Ok(obj) = repo.find_object(e.object_id())
                    && obj.data.len() <= MAX_LINK_TARGET
                {
                    out.symlinks.push((
                        path.clone(),
                        String::from_utf8_lossy(&obj.data).into_owned(),
                    ));
                }
                if !want(&path) {
                    continue;
                }
                if mode.is_link() {
                    out.skipped
                        .push((full, "symbolic link (not followed)".to_owned()));
                } else {
                    let content = self
                        .read_blob(&repo, e.object_id(), &full)
                        .map_err(|e| e.to_string());
                    out.files.push(WalkedFile { path, content });
                }
            }
        }
        out.files.sort_by(|a, b| a.path.cmp(&b.path));
        out.skipped.sort();
        out.submodules.sort();
        out.symlinks.sort();
        Ok(out)
    }

    /// Whether this repository has the commit `commit` (for matching a
    /// submodule of another repository; nothing is fetched).
    #[must_use]
    pub fn has_commit(&self, commit: &CommitId) -> bool {
        let repo = self.repo.to_thread_local();
        object_id(commit).is_ok_and(|id| repo.find_commit(id).is_ok())
    }

    /// The submodule `path` lies in (or is), if any: its path and the
    /// commit it points at.
    ///
    /// # Errors
    ///
    /// [`GitError::Git`] if objects cannot be read.
    pub fn gitlink(
        &self,
        commit: &CommitId,
        path: &RepoPath,
    ) -> Result<Option<(RepoPath, CommitId)>, GitError> {
        let repo = self.repo.to_thread_local();
        let root = Self::tree_at(&repo, commit, None)?;
        let mut prefix = String::new();
        for part in path.as_str().split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let Some(entry) = root.lookup_entry_by_path(&prefix).map_err(git)? else {
                return Ok(None);
            };
            let mode = entry.mode();
            if mode.is_commit() {
                let id = CommitId::new(entry.object_id().to_hex().to_string())
                    .map_err(|e| GitError::Git(e.to_string()))?;
                let at = RepoPath::new(prefix).map_err(|e| GitError::Git(e.to_string()))?;
                return Ok(Some((at, id)));
            }
            if !mode.is_tree() {
                return Ok(None);
            }
        }
        Ok(None)
    }

    /// The URLs `.gitmodules` gives for submodule paths (informational:
    /// nothing is ever fetched from them).
    #[must_use]
    pub fn submodule_urls(&self, commit: &CommitId) -> BTreeMap<String, String> {
        let Ok(path) = RepoPath::new(".gitmodules") else {
            return BTreeMap::new();
        };
        let Ok(bytes) = self.read_file(commit, &path) else {
            return BTreeMap::new();
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut out = BTreeMap::new();
        let (mut path, mut url) = (None::<String>, None::<String>);
        let mut flush = |path: &mut Option<String>, url: &mut Option<String>| {
            if let (Some(p), Some(u)) = (path.take(), url.take()) {
                out.insert(p, u);
            }
        };
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                flush(&mut path, &mut url);
            } else if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "path" => path = Some(v.trim().to_owned()),
                    "url" => url = Some(v.trim().to_owned()),
                    _ => {}
                }
            }
        }
        flush(&mut path, &mut url);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gix::objs::tree::{Entry, EntryKind as K};

    struct Fixture {
        dir: PathBuf,
        first: CommitId,
        second: CommitId,
    }

    fn sig(time: &'static str) -> gix::actor::SignatureRef<'static> {
        gix::actor::SignatureRef {
            name: "Test".into(),
            email: "test@example.org".into(),
            time,
        }
    }

    fn tree(repo: &gix::Repository, entries: Vec<(&str, K, gix::ObjectId)>) -> gix::ObjectId {
        let mut entries: Vec<Entry> = entries
            .into_iter()
            .map(|(n, k, oid)| Entry {
                mode: k.into(),
                filename: n.into(),
                oid,
            })
            .collect();
        entries.sort();
        repo.write_object(gix::objs::Tree { entries })
            .unwrap()
            .detach()
    }

    /// Bare repository with two commits on main, tag v1.0 on the first,
    /// annotated-free tag v2.0 on the second.
    fn fixture(tag: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("lutshark-git-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = gix::init_bare(dir.join("demo.git")).unwrap();
        let top = repo
            .write_blob(b"module top; endmodule\n")
            .unwrap()
            .detach();
        let sdc = repo
            .write_blob(b"create_clock -period 10 [get_ports clk]\n")
            .unwrap()
            .detach();
        let big = repo.write_blob(vec![b'x'; 2048]).unwrap().detach();
        let rtl = tree(&repo, vec![("top.v", K::Blob, top)]);
        let t1 = tree(
            &repo,
            vec![("rtl", K::Tree, rtl), ("top.sdc", K::Blob, sdc)],
        );
        let c1 = repo
            .commit_as(
                sig("1000 +0000"),
                sig("1000 +0000"),
                "refs/heads/main",
                "first",
                t1,
                Vec::<gix::ObjectId>::new(),
            )
            .unwrap()
            .detach();
        let t2 = tree(
            &repo,
            vec![
                ("rtl", K::Tree, rtl),
                ("top.sdc", K::Blob, sdc),
                ("big.bin", K::Blob, big),
                ("link", K::Link, top),
            ],
        );
        let c2 = repo
            .commit_as(
                sig("2000 +0000"),
                sig("2000 +0000"),
                "refs/heads/main",
                "second",
                t2,
                vec![c1],
            )
            .unwrap()
            .detach();
        repo.tag_reference(
            "v1.0",
            c1,
            gix::refs::transaction::PreviousValue::MustNotExist,
        )
        .unwrap();
        repo.tag_reference(
            "v2.0",
            c2,
            gix::refs::transaction::PreviousValue::MustNotExist,
        )
        .unwrap();
        repo.reference(
            "refs/heads/old",
            c1,
            gix::refs::transaction::PreviousValue::MustNotExist,
            "test",
        )
        .unwrap();
        Fixture {
            dir,
            first: CommitId::new(c1.to_string()).unwrap(),
            second: CommitId::new(c2.to_string()).unwrap(),
        }
    }

    fn p(s: &str) -> RepoPath {
        RepoPath::new(s).unwrap()
    }

    #[test]
    fn discovers_bare_repos_and_reports_others() {
        let f = fixture("discover");
        std::fs::create_dir_all(f.dir.join("not-a-repo")).unwrap();
        std::fs::create_dir_all(f.dir.join(".hidden")).unwrap();
        let d = discover(&f.dir).unwrap();
        assert_eq!(d.projects.len(), 1);
        assert_eq!(d.projects[0].name, "demo");
        assert_eq!(d.skipped.len(), 1);
        assert!(d.skipped[0].1.contains("not a git repository"));
    }

    #[test]
    fn versions_are_latest_then_tags_newest_first() {
        let f = fixture("versions");
        let r = GitRepo::open(&f.dir.join("demo.git"), Limits::default()).unwrap();
        let v = r.versions().unwrap();
        let names: Vec<_> = v.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["latest", "v2.0", "v1.0", "main", "old"]);
        assert_eq!(v[3].kind, VersionKind::Branch);
        let history = r.history(10).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].commit, f.second);
        assert!(matches!(&history[1].kind, VersionKind::Commit { summary } if summary == "first"));
        let by_id = r.resolve(f.first.as_str()).unwrap();
        assert_eq!(by_id.commit, f.first);
        assert!(r.resolve(&"0".repeat(40)).is_err());
        assert_eq!(v[0].commit, f.second);
        assert!(matches!(&v[0].kind, VersionKind::Latest { branch: Some(b) } if b == "main"));
        assert_eq!(r.resolve("v1.0").unwrap().commit, f.first);
        assert!(matches!(r.resolve("v9"), Err(GitError::UnknownVersion(_))));
    }

    #[test]
    fn lists_directories_and_reads_files() {
        let f = fixture("browse");
        let r = GitRepo::open(
            &f.dir.join("demo.git"),
            Limits {
                max_file_bytes: 1024,
                ..Limits::default()
            },
        )
        .unwrap();
        let root = r.list_dir(&f.second, None).unwrap();
        let names: Vec<_> = root.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            names,
            [
                ("rtl", EntryKind::Dir),
                ("big.bin", EntryKind::File),
                ("link", EntryKind::Symlink),
                ("top.sdc", EntryKind::File)
            ]
        );
        assert_eq!(
            r.read_file(&f.first, &p("rtl/top.v")).unwrap(),
            b"module top; endmodule\n"
        );
        assert!(r.is_dir(&f.first, &p("rtl")).unwrap());
        assert!(matches!(
            r.read_file(&f.first, &p("rtl")),
            Err(GitError::WrongKind(..))
        ));
        assert!(matches!(
            r.read_file(&f.first, &p("nope.v")),
            Err(GitError::NotFound(_))
        ));
        assert!(matches!(
            r.read_file(&f.second, &p("big.bin")),
            Err(GitError::TooLarge { .. })
        ));
        assert!(matches!(
            r.read_file(&f.second, &p("link")),
            Err(GitError::WrongKind(..))
        ));
    }

    #[test]
    fn walk_reads_wanted_files_and_reports_the_rest() {
        let f = fixture("walk");
        let r = GitRepo::open(
            &f.dir.join("demo.git"),
            Limits {
                max_file_bytes: 1024,
                ..Limits::default()
            },
        )
        .unwrap();
        let w = r.walk(&f.second, |_| true).unwrap();
        let files: Vec<_> = w
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.content.is_ok()))
            .collect();
        assert_eq!(
            files,
            [("big.bin", false), ("rtl/top.v", true), ("top.sdc", true)]
        );
        assert_eq!(
            w.skipped,
            [("link".to_owned(), "symbolic link (not followed)".to_owned())]
        );
        let only_v = r
            .walk(&f.second, |p| {
                Path::new(p.as_str()).extension().is_some_and(|e| e == "v")
            })
            .unwrap();
        assert_eq!(only_v.files.len(), 1);
        // Links are reported with their target even when not wanted.
        assert_eq!(only_v.symlinks.len(), 1);
        assert_eq!(only_v.symlinks[0].0.as_str(), "link");
        assert_eq!(
            only_v.symlinks[0].1,
            r.read_file(&f.second, &p("rtl/top.v"))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap()
        );
    }

    #[test]
    fn diff_lists_added_and_modified_files() {
        let f = fixture("diff");
        let r = GitRepo::open(&f.dir.join("demo.git"), Limits::default()).unwrap();
        let d = r.diff(&f.first, &f.second).unwrap();
        let got: Vec<_> = d.iter().map(|c| (c.path.as_str(), c.kind)).collect();
        assert_eq!(
            got,
            [("big.bin", ChangeKind::Added), ("link", ChangeKind::Added)]
        );
        let back = r.diff(&f.second, &f.first).unwrap();
        assert!(back.iter().all(|c| c.kind == ChangeKind::Deleted));
        assert_eq!(r.diff(&f.first, &f.first).unwrap(), vec![]);
    }

    #[test]
    fn file_history_lists_only_commits_touching_the_file() {
        let f = fixture("filehist");
        let r = GitRepo::open(&f.dir.join("demo.git"), Limits::default()).unwrap();
        let top = r.file_history(&p("rtl/top.v"), 10, 100).unwrap();
        assert_eq!(top.len(), 1, "top.v only added in the first commit");
        assert_eq!(top[0].commit, f.first);
        let big = r.file_history(&p("big.bin"), 10, 100).unwrap();
        assert_eq!(big.len(), 1);
        assert_eq!(big[0].commit, f.second);
        assert_eq!(r.file_history(&p("nope"), 10, 100).unwrap(), vec![]);
    }

    #[test]
    fn commit_metadata_and_ranges() {
        let f = fixture("range");
        let r = GitRepo::open(&f.dir.join("demo.git"), Limits::default()).unwrap();
        let info = r.commit_info(&f.second).unwrap();
        assert_eq!(info.author, "Test");
        assert_eq!(info.email, "test@example.org");
        assert_eq!(info.summary, "second");
        assert_eq!(info.parents, vec![f.first.clone()]);
        let range = r.commits_between(&f.first, &f.second, 10).unwrap();
        assert!(range.reached);
        assert_eq!(range.commits.len(), 1);
        assert_eq!(range.commits[0].id, f.second);
        let back = r.commits_between(&f.second, &f.first, 10).unwrap();
        assert!(!back.reached, "newer commit is not an ancestor");
    }

    #[test]
    fn project_names_are_url_safe() {
        for ok in ["neorv32", "my-proj_1.2"] {
            assert!(is_valid_project_name(ok));
        }
        for bad in ["", ".hidden", "a b", "a/b", "ą", "x%2F"] {
            assert!(!is_valid_project_name(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod submodule_tests {
    use super::*;
    use gix::objs::tree::{Entry, EntryKind as K};

    fn tree(repo: &gix::Repository, entries: Vec<(&str, K, gix::ObjectId)>) -> gix::ObjectId {
        let mut entries: Vec<Entry> = entries
            .into_iter()
            .map(|(n, k, oid)| Entry {
                mode: k.into(),
                filename: n.into(),
                oid,
            })
            .collect();
        entries.sort();
        repo.write_object(gix::objs::Tree { entries })
            .unwrap()
            .detach()
    }

    #[test]
    fn submodules_are_reported_located_and_matched() {
        let dir = std::env::temp_dir().join(format!("lutshark-git-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@example.org".into(),
            time: "1000 +0000",
        };
        // The library repository and one of its commits.
        let lib = gix::init_bare(dir.join("lib.git")).unwrap();
        let core = lib.write_blob(b"entity core is end;\n").unwrap().detach();
        let lib_tree = tree(&lib, vec![("core.vhd", K::Blob, core)]);
        let lib_commit = lib
            .commit_as(
                sig,
                sig,
                "refs/heads/main",
                "lib",
                lib_tree,
                Vec::<gix::ObjectId>::new(),
            )
            .unwrap()
            .detach();
        // The board repository: the library as submodule "ext/lib".
        let board = gix::init_bare(dir.join("board.git")).unwrap();
        let modules = board
            .write_blob(
                b"[submodule \"lib\"]\n\tpath = ext/lib\n\turl = https://example.org/lib.git\n",
            )
            .unwrap()
            .detach();
        let ext = tree(&board, vec![("lib", K::Commit, lib_commit)]);
        let t = tree(
            &board,
            vec![(".gitmodules", K::Blob, modules), ("ext", K::Tree, ext)],
        );
        let c = board
            .commit_as(
                sig,
                sig,
                "refs/heads/main",
                "board",
                t,
                Vec::<gix::ObjectId>::new(),
            )
            .unwrap()
            .detach();
        let board = GitRepo::open(&dir.join("board.git"), Limits::default()).unwrap();
        let lib = GitRepo::open(&dir.join("lib.git"), Limits::default()).unwrap();
        let commit = CommitId::new(c.to_hex().to_string()).unwrap();
        let lib_id = CommitId::new(lib_commit.to_hex().to_string()).unwrap();

        // Reported by the walk even though "lib" has no known extension.
        let walk = board.walk(&commit, |_| false).unwrap();
        assert_eq!(
            walk.submodules,
            [(RepoPath::new("ext/lib").unwrap(), lib_id.clone())]
        );
        // A path inside is located in the submodule.
        let inside = RepoPath::new("ext/lib/core.vhd").unwrap();
        assert_eq!(
            board.gitlink(&commit, &inside).unwrap(),
            Some((RepoPath::new("ext/lib").unwrap(), lib_id.clone()))
        );
        assert_eq!(
            board
                .gitlink(&commit, &RepoPath::new("ext").unwrap())
                .unwrap(),
            None
        );
        // Only the repository that has the commit matches it.
        assert!(lib.has_commit(&lib_id));
        assert!(!board.has_commit(&lib_id));
        assert_eq!(
            board
                .submodule_urls(&commit)
                .get("ext/lib")
                .map(String::as_str),
            Some("https://example.org/lib.git")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
