// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The `[auth]` configuration section.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{AuthError, LoginLimitConfig, Role, check_hash_strength};

/// Authentication mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// No login; every request gets the anonymous role.
    #[default]
    None,
    /// Login against users listed in the configuration.
    Local,
}

/// A user of mode `local`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConfig {
    /// Login name.
    pub name: String,
    /// Argon2id hash in PHC string format (`lutshark hash-password`).
    pub password_hash: String,
    /// Role granted after login.
    pub role: Role,
}

impl fmt::Debug for UserConfig {
    /// Never prints the password hash.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserConfig")
            .field("name", &self.name)
            .field("password_hash", &"<redacted>")
            .field("role", &self.role)
            .finish()
    }
}

/// The `[auth]` section.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AuthConfig {
    /// `none` or `local`. Default: `none`.
    pub mode: AuthMode,
    /// Role of every request in mode `none`. Default: `viewer`.
    pub anonymous_role: Role,
    /// Must be `true` to allow `anonymous_role = "admin"`. Default: `false`.
    pub allow_anonymous_admin: bool,
    /// Session lifetime in seconds. Default: 28800 (8 hours).
    pub session_ttl_secs: u64,
    /// Whether the session cookie carries the `Secure` attribute.
    /// Default: `true`.
    pub cookie_secure: bool,
    /// Limits on failed logins (`[auth.login_limit]`).
    pub login_limit: LoginLimitConfig,
    /// File with further users, managed by `lutshark user` and re-read by
    /// the server when it changes. Default: none.
    pub users_file: Option<PathBuf>,
    /// Users of mode `local` defined in the configuration itself.
    pub users: Vec<UserConfig>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            mode: AuthMode::None,
            anonymous_role: Role::Viewer,
            allow_anonymous_admin: false,
            session_ttl_secs: 8 * 60 * 60,
            cookie_secure: true,
            login_limit: LoginLimitConfig::default(),
            users_file: None,
            users: Vec::new(),
        }
    }
}

impl AuthConfig {
    /// Checks the configuration.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if `admin` is granted anonymously without
    /// `allow_anonymous_admin`, if mode `local` has no users, if a user
    /// name is empty or duplicated, if a password hash is not an Argon2id
    /// PHC string with at least the minimum parameters, if the session
    /// lifetime is zero, or if `[auth.login_limit]` is invalid.
    pub fn validate(&self) -> Result<(), AuthError> {
        let err = |m: String| Err(AuthError::Config(m));
        if self.mode == AuthMode::None
            && self.anonymous_role == Role::Admin
            && !self.allow_anonymous_admin
        {
            return err(
                "anonymous_role = \"admin\" requires allow_anonymous_admin = true".to_owned(),
            );
        }
        self.login_limit.validate()?;
        if self.session_ttl_secs == 0 {
            return err("session_ttl_secs must be positive".to_owned());
        }
        if self.mode == AuthMode::Local && self.users.is_empty() && self.users_file.is_none() {
            return err(
                "mode \"local\" needs [[auth.users]] entries or auth.users_file".to_owned(),
            );
        }
        validate_users(&self.users)
    }
}

/// Checks a list of accounts: names non-empty, unique and free of control
/// characters; hashes Argon2id with at least the minimum parameters.
///
/// # Errors
///
/// [`AuthError::Config`] naming the first offending user (never the hash).
pub fn validate_users(users: &[UserConfig]) -> Result<(), AuthError> {
    let err = |m: String| Err(AuthError::Config(m));
    let mut names = BTreeSet::new();
    for u in users {
        if u.name.trim().is_empty() || u.name.chars().any(char::is_control) || u.name.len() > 128 {
            return err(format!("invalid user name {:?}", u.name));
        }
        if !names.insert(u.name.as_str()) {
            return err(format!("duplicate user {:?}", u.name));
        }
        if let Err(reason) = check_hash_strength(&u.password_hash) {
            return err(format!(
                "password_hash of user {:?} rejected: {reason}",
                u.name
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash_password;

    #[test]
    fn default_is_mode_none_with_viewer() {
        let c = AuthConfig::default();
        assert_eq!(c.mode, AuthMode::None);
        assert_eq!(c.anonymous_role, Role::Viewer);
        assert!(c.cookie_secure);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn anonymous_admin_needs_explicit_flag() {
        let mut c = AuthConfig {
            anonymous_role: Role::Admin,
            ..AuthConfig::default()
        };
        assert!(c.validate().is_err());
        c.allow_anonymous_admin = true;
        assert!(c.validate().is_ok());
    }

    #[test]
    fn local_mode_needs_valid_users() {
        let mut c = AuthConfig {
            mode: AuthMode::Local,
            ..AuthConfig::default()
        };
        assert!(c.validate().is_err());
        c.users.push(UserConfig {
            name: "alice".into(),
            password_hash: "plaintext".into(),
            role: Role::Viewer,
        });
        let msg = c.validate().unwrap_err().to_string();
        assert!(!msg.contains("plaintext"));
        c.users[0].password_hash = hash_password("pw").unwrap();
        assert!(c.validate().is_ok());
        c.users.push(c.users[0].clone());
        assert!(c.validate().is_err());
    }

    #[test]
    fn debug_output_redacts_hash() {
        let u = UserConfig {
            name: "alice".into(),
            password_hash: "$argon2id$secret".into(),
            role: Role::Viewer,
        };
        let s = format!("{u:?}");
        assert!(!s.contains("secret"));
        assert!(s.contains("redacted"));
    }
}
