// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Roles and the permissions they grant.
//!
//! The mapping below is the single source of truth. Handlers check
//! [`Permission`] values; they never compare roles.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A role. Ordered by privilege: `Viewer < Auditor < Admin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Browse and search the index.
    Viewer,
    /// Viewer plus coverage and unresolved-reference reports, and review
    /// comments.
    Auditor,
    /// Auditor plus index and server administration.
    Admin,
}

/// Something a principal may be allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// View source files, symbols and references.
    Browse,
    /// Use symbol search.
    Search,
    /// View per-file coverage reports.
    ViewCoverage,
    /// View the list of unresolved references.
    ViewUnresolved,
    /// Start or delete indexing runs.
    ManageIndex,
    /// Read review comments. Not granted to viewers: comments of an
    /// evaluation team may describe vulnerabilities.
    ViewComments,
    /// Write review comments: open threads, reply, edit and delete one's
    /// own comments, resolve and reopen threads.
    Comment,
}

const VIEWER: &[Permission] = &[Permission::Browse, Permission::Search];
const AUDITOR: &[Permission] = &[
    Permission::Browse,
    Permission::Search,
    Permission::ViewCoverage,
    Permission::ViewUnresolved,
    Permission::ViewComments,
    Permission::Comment,
];
const ADMIN: &[Permission] = &[
    Permission::Browse,
    Permission::Search,
    Permission::ViewCoverage,
    Permission::ViewUnresolved,
    Permission::ViewComments,
    Permission::Comment,
    Permission::ManageIndex,
];

impl Role {
    /// All roles, least privileged first.
    pub const ALL: [Self; 3] = [Self::Viewer, Self::Auditor, Self::Admin];

    /// Permissions granted by this role.
    #[must_use]
    pub fn permissions(self) -> &'static [Permission] {
        match self {
            Self::Viewer => VIEWER,
            Self::Auditor => AUDITOR,
            Self::Admin => ADMIN,
        }
    }

    /// Whether this role grants `permission`.
    #[must_use]
    pub fn has(self, permission: Permission) -> bool {
        self.permissions().contains(&permission)
    }

    /// Stable lowercase name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Auditor => "auditor",
            Self::Admin => "admin",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn higher_roles_include_lower_role_permissions() {
        for pair in Role::ALL.windows(2) {
            let (lo, hi) = (pair[0], pair[1]);
            assert!(lo < hi);
            for p in lo.permissions() {
                assert!(hi.has(*p), "{hi} lacks {p:?} of {lo}");
            }
            assert!(hi.permissions().len() > lo.permissions().len());
        }
    }

    #[test]
    fn viewer_cannot_see_reports_or_manage() {
        assert!(Role::Viewer.has(Permission::Browse));
        assert!(!Role::Viewer.has(Permission::ViewCoverage));
        assert!(!Role::Auditor.has(Permission::ManageIndex));
        assert!(Role::Admin.has(Permission::ManageIndex));
    }

    #[test]
    fn review_comments_need_auditor() {
        for p in [Permission::ViewComments, Permission::Comment] {
            assert!(!Role::Viewer.has(p));
            assert!(Role::Auditor.has(p));
            assert!(Role::Admin.has(p));
        }
    }
}
