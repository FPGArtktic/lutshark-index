// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Server-side sessions.
//!
//! A session is identified by 256 random bits from the operating system,
//! hex encoded. Sessions expire a fixed time after login and are kept in
//! memory only: a restart logs everybody out.

use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::{OsRng, RngCore};

use crate::{AuthError, Principal};

/// An opaque session token. Its `Debug` output is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    fn generate() -> Result<Self, AuthError> {
        let mut bytes = [0u8; 32];
        OsRng
            .try_fill_bytes(&mut bytes)
            .map_err(|e| AuthError::Crypto(e.to_string()))?;
        let mut s = String::with_capacity(64);
        for b in bytes {
            // Writing to a String cannot fail.
            let _ = write!(s, "{b:02x}");
        }
        Ok(Self(s))
    }

    /// The token value, to be placed in the session cookie.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(<redacted>)")
    }
}

struct Session {
    principal: Principal,
    /// Password hash at login time; the session ends when it changes.
    credential: String,
    expires: Instant,
}

/// The session table.
pub struct Sessions {
    ttl: Duration,
    table: Mutex<HashMap<String, Session>>,
}

impl fmt::Debug for Sessions {
    /// Prints only the lifetime, never the tokens.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions")
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

impl Sessions {
    /// Creates an empty table whose sessions live for `ttl`.
    #[must_use]
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            table: Mutex::new(HashMap::new()),
        }
    }

    /// Opens a session for `principal`. Expired sessions are purged.
    ///
    /// # Errors
    ///
    /// [`AuthError::Crypto`] if no random token can be generated,
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn create(
        &self,
        principal: Principal,
        credential: String,
    ) -> Result<SessionToken, AuthError> {
        let token = SessionToken::generate()?;
        let now = Instant::now();
        let mut t = self.table.lock().map_err(|_| AuthError::Poisoned)?;
        t.retain(|_, s| s.expires > now);
        t.insert(
            token.0.clone(),
            Session {
                principal,
                credential,
                expires: now + self.ttl,
            },
        );
        Ok(token)
    }

    /// The principal of a live session and the credential it was opened
    /// with.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn get(&self, token: &str) -> Result<Option<(Principal, String)>, AuthError> {
        let now = Instant::now();
        let mut t = self.table.lock().map_err(|_| AuthError::Poisoned)?;
        match t.get(token) {
            Some(s) if s.expires > now => Ok(Some((s.principal.clone(), s.credential.clone()))),
            Some(_) => {
                t.remove(token);
                Ok(None)
            }
            None => Ok(None),
        }
    }

    /// Ends a session; unknown tokens are ignored.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn remove(&self, token: &str) -> Result<(), AuthError> {
        self.table
            .lock()
            .map_err(|_| AuthError::Poisoned)?
            .remove(token);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Role;

    fn p() -> Principal {
        Principal {
            user: Some("u".into()),
            role: Role::Viewer,
        }
    }

    #[test]
    fn tokens_are_long_random_and_redacted() {
        let a = SessionToken::generate().unwrap();
        let b = SessionToken::generate().unwrap();
        assert_eq!(a.as_str().len(), 64);
        assert_ne!(a, b);
        assert!(!format!("{a:?}").contains(a.as_str()));
    }

    #[test]
    fn sessions_expire() {
        let s = Sessions::new(Duration::ZERO);
        let t = s.create(p(), "h".into()).unwrap();
        assert_eq!(s.get(t.as_str()).unwrap(), None);
    }

    #[test]
    fn live_session_is_found_until_removed() {
        let s = Sessions::new(Duration::from_secs(60));
        let t = s.create(p(), "h".into()).unwrap();
        assert_eq!(s.get(t.as_str()).unwrap(), Some((p(), "h".into())));
        assert_eq!(s.get("nope").unwrap(), None);
        s.remove(t.as_str()).unwrap();
        assert_eq!(s.get(t.as_str()).unwrap(), None);
    }
}
