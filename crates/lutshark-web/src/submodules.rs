// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Git submodules mounted from other projects (ADR-0015).
//!
//! A submodule is a pointer in a commit: a path and the commit of another
//! repository. When a project in the repositories directory has that
//! commit, its tree is mounted read-only at the submodule's path, for
//! indexing and for browsing; the commit id identifies the content, so
//! the URL in `.gitmodules` (repository content, hostile) only appears in
//! messages and nothing is ever fetched. Submodules inside a mounted tree
//! are followed up to [`MAX_DEPTH`] levels.

use std::sync::Arc;

use lutshark_git::{DirEntry, GitError};
use lutshark_model::{CommitId, RepoPath};

use crate::catalog::{Catalog, ProjectInfo};

/// Levels of submodules within submodules that are followed.
pub(crate) const MAX_DEPTH: usize = 3;

/// Where a path of a commit really lives.
pub(crate) struct Place {
    pub(crate) info: Arc<ProjectInfo>,
    pub(crate) commit: CommitId,
    /// Path in that project's commit; `None` for its root.
    pub(crate) path: Option<RepoPath>,
}

/// Follows submodules from `path` of `info` at `commit` to the project and
/// commit that hold it.
///
/// # Errors
///
/// [`GitError::NotFound`] naming the submodule if no project has its
/// commit, or the error reading the trees.
pub(crate) fn locate(
    catalog: &Catalog,
    info: &Arc<ProjectInfo>,
    commit: &CommitId,
    path: Option<&RepoPath>,
) -> Result<Place, GitError> {
    let mut place = Place {
        info: Arc::clone(info),
        commit: commit.clone(),
        path: path.cloned(),
    };
    for _ in 0..=MAX_DEPTH {
        let Some(p) = place.path.clone() else {
            return Ok(place);
        };
        let Some((at, sub)) = place.info.repo.gitlink(&place.commit, &p)? else {
            return Ok(place);
        };
        let Some(owner) = catalog.owner_of(&sub) else {
            let url = place
                .info
                .repo
                .submodule_urls(&place.commit)
                .remove(at.as_str())
                .unwrap_or_else(|| "(no URL in .gitmodules)".to_owned());
            return Err(GitError::NotFound(format!(
                "{at} is the git submodule {url} at commit {}, and no project in the \
                 repositories directory has that commit",
                sub.short()
            )));
        };
        let inner = p
            .as_str()
            .strip_prefix(at.as_str())
            .and_then(|r| r.strip_prefix('/'))
            .filter(|r| !r.is_empty())
            .map(RepoPath::new)
            .transpose()
            .map_err(|e| GitError::Git(e.to_string()))?;
        place = Place {
            info: owner,
            commit: sub,
            path: inner,
        };
    }
    Err(GitError::Limit(format!(
        "more than {MAX_DEPTH} levels of submodules"
    )))
}

/// Reads a file, also inside mounted submodules.
///
/// # Errors
///
/// As [`locate`] and [`lutshark_git::GitRepo::read_file`].
pub(crate) fn read_file(
    catalog: &Catalog,
    info: &Arc<ProjectInfo>,
    commit: &CommitId,
    path: &RepoPath,
) -> Result<Vec<u8>, GitError> {
    let p = locate(catalog, info, commit, Some(path))?;
    match &p.path {
        Some(inner) => p.info.repo.read_file(&p.commit, inner),
        None => Err(GitError::WrongKind(path.to_string(), "file")),
    }
}

/// Lists a directory, also inside mounted submodules.
///
/// # Errors
///
/// As [`locate`] and [`lutshark_git::GitRepo::list_dir`].
pub(crate) fn list_dir(
    catalog: &Catalog,
    info: &Arc<ProjectInfo>,
    commit: &CommitId,
    dir: Option<&RepoPath>,
) -> Result<Vec<DirEntry>, GitError> {
    let p = locate(catalog, info, commit, dir)?;
    p.info.repo.list_dir(&p.commit, p.path.as_ref())
}

/// Whether `path` is a directory (a mounted submodule is one).
///
/// # Errors
///
/// As [`locate`] and [`lutshark_git::GitRepo::is_dir`].
pub(crate) fn is_dir(
    catalog: &Catalog,
    info: &Arc<ProjectInfo>,
    commit: &CommitId,
    path: &RepoPath,
) -> Result<bool, GitError> {
    let p = locate(catalog, info, commit, Some(path))?;
    match &p.path {
        Some(inner) => p.info.repo.is_dir(&p.commit, inner),
        None => Ok(true),
    }
}

/// A note for a directory inside a mounted submodule: where its files
/// come from.
pub(crate) fn mount_note(
    catalog: &Catalog,
    info: &Arc<ProjectInfo>,
    commit: &CommitId,
    dir: Option<&RepoPath>,
) -> Option<(String, CommitId)> {
    let p = locate(catalog, info, commit, dir).ok()?;
    (p.commit != *commit).then(|| (p.info.name.clone(), p.commit))
}
