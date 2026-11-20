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
mod throttle;
mod users_file;

pub use config::{AuthConfig, AuthMode, UserConfig, validate_users};
pub use password::{
    MAX_PASSWORD_BYTES, MIN_PASSWORD_CHARS, check_hash_strength, check_password_policy,
    hash_password, verify_password,
};
pub use role::{Permission, Role};
pub use session::{SessionToken, Sessions};
pub use throttle::{LoginLimitConfig, LoginThrottle};
pub use users_file::UsersFile;

use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime};

use thiserror::Error;

/// Authentication failures and configuration errors.
#[derive(Debug, Error)]
pub enum AuthError {
    /// User name or password is wrong. Deliberately does not say which.
    #[error("invalid user name or password")]
    InvalidCredentials,
    /// Too many failed attempts for this user name or client address;
    /// the password was not checked.
    #[error("too many failed login attempts; retry in {} s", .retry_after.as_secs().max(1))]
    TooManyAttempts {
        /// How long until the lockout ends.
        retry_after: Duration,
    },
    /// A new password does not meet the password policy.
    #[error("password rejected: {0}")]
    WeakPassword(String),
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

/// Accounts currently in effect: the configuration's own users plus the
/// users file, and the file state they were read from.
#[derive(Debug, Default)]
struct UserTable {
    users: Arc<Vec<UserConfig>>,
    stamp: Option<FileStamp>,
}

/// Modification time, size and (on Unix) inode of the users file. The
/// file is replaced by rename on every save, so the inode alone detects a
/// change regardless of timestamp resolution.
type FileStamp = (SystemTime, u64, u64);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(&m);
    #[cfg(not(unix))]
    let ino = 0;
    Some((m.modified().ok()?, m.len(), ino))
}

fn merged_users(config: &AuthConfig, path: &Path) -> Result<Vec<UserConfig>, AuthError> {
    let mut all = config.users.clone();
    all.extend(UsersFile::load(path)?.users);
    validate_users(&all)?;
    Ok(all)
}

/// Validated authentication setup plus the live session table.
#[derive(Debug)]
pub struct Authenticator {
    config: AuthConfig,
    users: RwLock<UserTable>,
    sessions: Sessions,
    throttle: LoginThrottle,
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
        let table = match &config.users_file {
            Some(path) => UserTable {
                users: Arc::new(merged_users(&config, path)?),
                stamp: file_stamp(path),
            },
            None => UserTable {
                users: Arc::new(config.users.clone()),
                stamp: None,
            },
        };
        let sessions = Sessions::new(Duration::from_secs(config.session_ttl_secs));
        let throttle = LoginThrottle::new(config.login_limit);
        let dummy_hash = hash_password("lutshark-timing-equaliser")?;
        Ok(Self {
            config,
            users: RwLock::new(table),
            sessions,
            throttle,
            dummy_hash,
        })
    }

    /// The accounts in effect, after re-reading the users file if it
    /// changed. An unreadable or invalid file is logged and the previous
    /// accounts stay in effect.
    fn current_users(&self) -> Result<Arc<Vec<UserConfig>>, AuthError> {
        if let Some(path) = &self.config.users_file {
            let stamp = file_stamp(path);
            let stale = self.users.read().map_err(|_| AuthError::Poisoned)?.stamp != stamp;
            if stale {
                let mut table = self.users.write().map_err(|_| AuthError::Poisoned)?;
                if table.stamp != stamp {
                    match merged_users(&self.config, path) {
                        Ok(users) => {
                            tracing::info!(users = users.len(), "users file reloaded");
                            table.users = Arc::new(users);
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "users file not reloaded; keeping previous accounts");
                        }
                    }
                    table.stamp = stamp;
                }
            }
        }
        Ok(self
            .users
            .read()
            .map_err(|_| AuthError::Poisoned)?
            .users
            .clone())
    }

    /// Names and roles of all accounts in effect.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the user table is unusable.
    pub fn accounts(&self) -> Result<Vec<(String, Role)>, AuthError> {
        Ok(self
            .current_users()?
            .iter()
            .map(|u| (u.name.clone(), u.role))
            .collect())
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

    /// Checks credentials and opens a session. `addr` is the client
    /// address, used for attempt limiting.
    ///
    /// # Errors
    ///
    /// [`AuthError::LoginDisabled`] in mode `none`,
    /// [`AuthError::TooManyAttempts`] while the user name or address is
    /// locked out (the password is not checked),
    /// [`AuthError::InvalidCredentials`] if the user does not exist or the
    /// password is wrong, [`AuthError::Crypto`] or [`AuthError::Poisoned`]
    /// on internal failure.
    pub fn login(
        &self,
        user: &str,
        password: &str,
        addr: Option<IpAddr>,
    ) -> Result<SessionToken, AuthError> {
        if self.config.mode == AuthMode::None {
            return Err(AuthError::LoginDisabled);
        }
        if let Some(retry_after) = self.throttle.check(user, addr, Instant::now())? {
            return Err(AuthError::TooManyAttempts { retry_after });
        }
        let users = self.current_users()?;
        let found = users.iter().find(|u| u.name == user);
        // Always run one verification so that unknown users take as long
        // as known ones.
        let hash = found.map_or(self.dummy_hash.as_str(), |u| u.password_hash.as_str());
        let ok = verify_password(hash, password);
        match found {
            Some(u) if ok => {
                self.throttle.record_success(user)?;
                self.sessions.create(
                    Principal {
                        user: Some(u.name.clone()),
                        role: u.role,
                    },
                    u.password_hash.clone(),
                )
            }
            _ => {
                self.throttle.record_failure(user, addr, Instant::now())?;
                Err(AuthError::InvalidCredentials)
            }
        }
    }

    /// The principal of a live session, if `token` names one.
    ///
    /// The account is looked up again on every call: a session ends when
    /// its user is deleted or changes password, and a role change applies
    /// immediately.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the session table is unusable.
    pub fn session(&self, token: &str) -> Result<Option<Principal>, AuthError> {
        let Some((principal, credential)) = self.sessions.get(token)? else {
            return Ok(None);
        };
        let users = self.current_users()?;
        let current = principal
            .user
            .as_deref()
            .and_then(|name| users.iter().find(|u| u.name == name));
        match current {
            Some(u) if u.password_hash == credential => Ok(Some(Principal {
                user: Some(u.name.clone()),
                role: u.role,
            })),
            _ => {
                self.sessions.remove(token)?;
                Ok(None)
            }
        }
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
        assert!(matches!(
            a.login("x", "y", None),
            Err(AuthError::LoginDisabled)
        ));
    }

    #[test]
    fn local_login_creates_and_ends_session() {
        let a = Authenticator::new(local(vec![user("alice", "s3cret!", Role::Auditor)])).unwrap();
        assert_eq!(a.anonymous(), None);
        let token = a.login("alice", "s3cret!", None).unwrap();
        let p = a.session(token.as_str()).unwrap().unwrap();
        assert_eq!(p.user.as_deref(), Some("alice"));
        assert!(p.can(Permission::ViewCoverage));
        a.logout(token.as_str()).unwrap();
        assert_eq!(a.session(token.as_str()).unwrap(), None);
    }

    #[test]
    fn wrong_password_and_unknown_user_look_the_same() {
        let a = Authenticator::new(local(vec![user("alice", "right", Role::Viewer)])).unwrap();
        let e1 = a.login("alice", "wrong", None).unwrap_err().to_string();
        let e2 = a.login("bob", "right", None).unwrap_err().to_string();
        assert_eq!(e1, e2);
    }

    #[test]
    fn repeated_failures_lock_out_even_the_right_password() {
        let mut cfg = local(vec![user("alice", "right", Role::Viewer)]);
        cfg.login_limit.max_failures_per_user = 2;
        let a = Authenticator::new(cfg).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                a.login("alice", "wrong", None),
                Err(AuthError::InvalidCredentials)
            ));
        }
        assert!(matches!(
            a.login("alice", "right", None),
            Err(AuthError::TooManyAttempts { .. })
        ));
    }

    #[test]
    fn users_file_changes_apply_without_restart() {
        let dir = std::env::temp_dir().join(format!("lutshark-auth-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("users.toml");
        let cfg = AuthConfig {
            mode: AuthMode::Local,
            users_file: Some(path.clone()),
            ..AuthConfig::default()
        };
        let a = Authenticator::new(cfg).unwrap();
        assert!(matches!(
            a.login("alice", "first passphrase", None),
            Err(AuthError::InvalidCredentials)
        ));

        let mut f = UsersFile::default();
        f.users
            .push(user("alice", "first passphrase", Role::Viewer));
        f.save(&path).unwrap();
        let token = a.login("alice", "first passphrase", None).unwrap();
        assert_eq!(
            a.session(token.as_str()).unwrap().unwrap().role,
            Role::Viewer
        );

        // Role change applies to the live session.
        f.get_mut("alice").unwrap().role = Role::Auditor;
        f.save(&path).unwrap();
        assert_eq!(
            a.session(token.as_str()).unwrap().unwrap().role,
            Role::Auditor
        );

        // Password change ends the session.
        f.get_mut("alice").unwrap().password_hash = hash_password("second passphrase").unwrap();
        f.save(&path).unwrap();
        assert_eq!(a.session(token.as_str()).unwrap(), None);
        let token = a.login("alice", "second passphrase", None).unwrap();

        // Deleting the user ends the session.
        f.remove("alice");
        f.save(&path).unwrap();
        assert_eq!(a.session(token.as_str()).unwrap(), None);

        // A broken file keeps the previous accounts.
        f.users.push(user("bob", "bob passphrase", Role::Viewer));
        f.save(&path).unwrap();
        assert!(a.login("bob", "bob passphrase", None).is_ok());
        std::fs::write(&path, "not toml [[[").unwrap();
        assert!(a.login("bob", "bob passphrase", None).is_ok());
    }
}
