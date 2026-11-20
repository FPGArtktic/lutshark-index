// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Authentication and authorisation.
//!
//! Two modes exist ([`AuthMode`]):
//!
//! * `none`: no login; every request is served as an anonymous
//!   [`Principal`] with the configured `anonymous_role`. Granting `admin`
//!   anonymously requires `allow_anonymous_admin = true`.
//! * `local`: users come from the configuration with Argon2id password
//!   hashes (PHC strings); a successful login creates a server-side
//!   session identified by a random token.
//!
//! Authorisation is role based ([`Role`]: viewer < auditor < admin), but
//! callers check [`Permission`] values, never role names.
//!
//! # Invariants
//!
//! * Passwords, password hashes and session tokens never appear in `Debug`
//!   output or error messages of this crate.
//! * Unknown users cost the same Argon2 work as known users, so response
//!   time does not reveal which user names exist.

mod config;
mod password;
mod role;
mod session;

pub use config::{AuthConfig, AuthMode, UserConfig};
pub use password::{hash_password, verify_password};
pub use role::{Permission, Role};
pub use session::{SessionToken, Sessions};

use std::time::Duration;

use thiserror::Error;

/// Authentication failures and configuration errors.
#[derive(Debug, Error)]
pub enum AuthError {
    /// User name or password is wrong. Deliberately does not say which.
    #[error("invalid user name or password")]
    InvalidCredentials,
    /// Login was attempted in mode `none`.
    #[error("login is disabled (auth.mode = \"none\")")]
    LoginDisabled,
    /// The configuration is not acceptable.
    #[error("invalid auth configuration: {0}")]
    Config(String),
    /// Hashing failed or the operating system random generator failed.
    #[error("cryptographic operation failed: {0}")]
    Crypto(String),
    /// The session table lock is poisoned.
    #[error("session store unavailable")]
    Poisoned,
}

/// The identity a request is served as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    /// User name, or `None` for the anonymous principal of mode `none`.
    pub user: Option<String>,
    /// Role of the principal.
    pub role: Role,
}

impl Principal {
    /// Whether the principal has `permission`.
    #[must_use]
    pub fn can(&self, permission: Permission) -> bool {
        self.role.has(permission)
    }
}

/// Validated authentication setup plus the live session table.
#[derive(Debug)]
pub struct Authenticator {
    config: AuthConfig,
    sessions: Sessions,
    dummy_hash: String,
}

impl Authenticator {
    /// Validates `config` and creates an authenticator with an empty
    /// session table.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if the configuration is invalid (see
    /// [`AuthConfig::validate`]); [`AuthError::Crypto`] if the timing
    /// equalisation hash cannot be computed.
    pub fn new(config: AuthConfig) -> Result<Self, AuthError> {
        config.validate()?;
        let sessions = Sessions::new(Duration::from_secs(config.session_ttl_secs));
        let dummy_hash = hash_password("lutshark-timing-equaliser")?;
        Ok(Self {
            config,
            sessions,
            dummy_hash,
        })
    }

    /// The configured mode.
    #[must_use]
    pub fn mode(&self) -> AuthMode {
        self.config.mode
    }

    /// The configuration this authenticator was built from.
    #[must_use]
    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// The anonymous principal in mode `none`; `None` in mode `local`.
    #[must_use]
    pub fn anonymous(&self) -> Option<Principal> {
        match self.config.mode {
            AuthMode::None => Some(Principal {
                user: None,
                role: self.config.anonymous_role,
            }),
            AuthMode::Local => None,
        }
    }

    /// Checks credentials and opens a session.
    ///
    /// # Errors
    ///
    /// [`AuthError::LoginDisabled`] in mode `none`,
    /// [`AuthError::InvalidCredentials`] if the user does not exist or the
    /// password is wrong, [`AuthError::Crypto`] or [`AuthError::Poisoned`]
    /// on internal failure.
    pub fn login(&self, user: &str, password: &str) -> Result<SessionToken, AuthError> {
        if self.config.mode == AuthMode::None {
            return Err(AuthError::LoginDisabled);
        }
        let found = self.config.users.iter().find(|u| u.name == user);
        // Always run one verification so that unknown users take as long
        // as known ones.
        let hash = found.map_or(self.dummy_hash.as_str(), |u| u.password_hash.as_str());
        let ok = verify_password(hash, password);
        match found {
            Some(u) if ok => self.sessions.create(Principal {
                user: Some(u.name.clone()),
                role: u.role,
            }),
            _ => Err(AuthError::InvalidCredentials),
        }
    }

    /// The principal of a live session, if `token` names one.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the session table is unusable.
    pub fn session(&self, token: &str) -> Result<Option<Principal>, AuthError> {
        self.sessions.get(token)
    }

    /// Ends the session named by `token`, if any.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the session table is unusable.
    pub fn logout(&self, token: &str) -> Result<(), AuthError> {
        self.sessions.remove(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(users: Vec<UserConfig>) -> AuthConfig {
        AuthConfig {
            mode: AuthMode::Local,
            users,
            ..AuthConfig::default()
        }
    }

    fn user(name: &str, password: &str, role: Role) -> UserConfig {
        UserConfig {
            name: name.into(),
            password_hash: hash_password(password).unwrap(),
            role,
        }
    }

    #[test]
    fn mode_none_serves_anonymous_viewer_and_refuses_login() {
        let a = Authenticator::new(AuthConfig::default()).unwrap();
        assert_eq!(
            a.anonymous(),
            Some(Principal {
                user: None,
                role: Role::Viewer
            })
        );
        assert!(matches!(a.login("x", "y"), Err(AuthError::LoginDisabled)));
    }

    #[test]
    fn local_login_creates_and_ends_session() {
        let a = Authenticator::new(local(vec![user("alice", "s3cret!", Role::Auditor)])).unwrap();
        assert_eq!(a.anonymous(), None);
        let token = a.login("alice", "s3cret!").unwrap();
        let p = a.session(token.as_str()).unwrap().unwrap();
        assert_eq!(p.user.as_deref(), Some("alice"));
        assert!(p.can(Permission::ViewCoverage));
        a.logout(token.as_str()).unwrap();
        assert_eq!(a.session(token.as_str()).unwrap(), None);
    }

    #[test]
    fn wrong_password_and_unknown_user_look_the_same() {
        let a = Authenticator::new(local(vec![user("alice", "right", Role::Viewer)])).unwrap();
        let e1 = a.login("alice", "wrong").unwrap_err().to_string();
        let e2 = a.login("bob", "right").unwrap_err().to_string();
        assert_eq!(e1, e2);
    }
}
