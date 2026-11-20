// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Login attempt limiting.
//!
//! Failed logins are counted per user name and per client address. When
//! either counter reaches its limit within the window, that key is locked
//! for a lockout period that doubles with every further lockout, up to a
//! maximum. While locked, logins for the key are refused *before* the
//! password is checked, so a locked account cannot be probed and does not
//! cost Argon2 work.
//!
//! Unknown user names are counted exactly like known ones, so lockouts do
//! not reveal which accounts exist. The table is bounded: stale entries are
//! purged, and when it is full new user-name keys are not tracked (address
//! keys still are).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::AuthError;

/// Upper bound on tracked keys.
const MAX_ENTRIES: usize = 100_000;

/// The `[auth.login_limit]` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LoginLimitConfig {
    /// Failures per user name before a lockout. Default: 5.
    pub max_failures_per_user: u32,
    /// Failures per client address before a lockout. Higher than the user
    /// limit because addresses may be shared (NAT). Default: 20.
    pub max_failures_per_address: u32,
    /// Failures older than this are forgotten. Default: 900 (15 min).
    pub window_secs: u64,
    /// First lockout. Default: 60.
    pub lockout_secs: u64,
    /// Longest lockout. Default: 900 (15 min).
    pub max_lockout_secs: u64,
}

impl Default for LoginLimitConfig {
    fn default() -> Self {
        Self {
            max_failures_per_user: 5,
            max_failures_per_address: 20,
            window_secs: 15 * 60,
            lockout_secs: 60,
            max_lockout_secs: 15 * 60,
        }
    }
}

impl LoginLimitConfig {
    /// Checks the values.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if a value is zero or the maximum lockout is
    /// shorter than the first one.
    pub fn validate(&self) -> Result<(), AuthError> {
        let positive = self.max_failures_per_user > 0
            && self.max_failures_per_address > 0
            && self.window_secs > 0
            && self.lockout_secs > 0;
        if !positive {
            return Err(AuthError::Config(
                "auth.login_limit values must be positive".to_owned(),
            ));
        }
        if self.max_lockout_secs < self.lockout_secs {
            return Err(AuthError::Config(
                "auth.login_limit.max_lockout_secs must be >= lockout_secs".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    User(String),
    Address(IpAddr),
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
    lockouts: u32,
    last_seen: Instant,
}

/// Counts failed logins and decides when to refuse attempts.
#[derive(Debug)]
pub struct LoginThrottle {
    config: LoginLimitConfig,
    table: Mutex<HashMap<Key, Entry>>,
}

impl LoginThrottle {
    /// Creates an empty throttle.
    #[must_use]
    pub fn new(config: LoginLimitConfig) -> Self {
        Self {
            config,
            table: Mutex::new(HashMap::new()),
        }
    }

    fn keys(user: &str, addr: Option<IpAddr>) -> Vec<Key> {
        let mut k = vec![Key::User(user.to_owned())];
        if let Some(a) = addr {
            k.push(Key::Address(a));
        }
        k
    }

    fn limit(&self, key: &Key) -> u32 {
        match key {
            Key::User(_) => self.config.max_failures_per_user,
            Key::Address(_) => self.config.max_failures_per_address,
        }
    }

    /// Whether an attempt may proceed now; if not, how long to wait.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn check(
        &self,
        user: &str,
        addr: Option<IpAddr>,
        now: Instant,
    ) -> Result<Option<Duration>, AuthError> {
        let table = self.table.lock().map_err(|_| AuthError::Poisoned)?;
        let wait = Self::keys(user, addr)
            .iter()
            .filter_map(|k| table.get(k)?.locked_until)
            .filter(|until| *until > now)
            .map(|until| until - now)
            .max();
        Ok(wait)
    }

    /// Records a failed attempt.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn record_failure(
        &self,
        user: &str,
        addr: Option<IpAddr>,
        now: Instant,
    ) -> Result<(), AuthError> {
        let window = Duration::from_secs(self.config.window_secs);
        let mut table = self.table.lock().map_err(|_| AuthError::Poisoned)?;
        if table.len() >= MAX_ENTRIES {
            table.retain(|_, e| {
                e.locked_until.is_some_and(|u| u > now) || now - e.last_seen < window
            });
        }
        for key in Self::keys(user, addr) {
            let limit = self.limit(&key);
            if !table.contains_key(&key) && table.len() >= MAX_ENTRIES {
                if matches!(key, Key::User(_)) {
                    continue;
                }
                // Address keys are bounded by the number of clients; make
                // room by dropping one unlocked entry.
                let victim = table
                    .iter()
                    .find(|(_, e)| e.locked_until.is_none_or(|u| u <= now))
                    .map(|(k, _)| k.clone());
                if let Some(v) = victim {
                    table.remove(&v);
                }
            }
            let e = table.entry(key).or_insert(Entry {
                failures: 0,
                window_start: now,
                locked_until: None,
                lockouts: 0,
                last_seen: now,
            });
            if now - e.window_start >= window {
                e.failures = 0;
                e.window_start = now;
                if e.locked_until.is_none_or(|u| u <= now) {
                    e.lockouts = 0;
                }
            }
            e.failures += 1;
            e.last_seen = now;
            if e.failures >= limit {
                let factor = 1u64 << e.lockouts.min(20);
                let secs = self
                    .config
                    .lockout_secs
                    .saturating_mul(factor)
                    .min(self.config.max_lockout_secs);
                e.locked_until = Some(now + Duration::from_secs(secs));
                e.lockouts += 1;
                e.failures = 0;
                e.window_start = now;
            }
        }
        Ok(())
    }

    /// Forgets the failures of `user` after a successful login. The address
    /// counter is kept, so one valid account cannot be used to reset the
    /// limit for guessing others from the same address.
    ///
    /// # Errors
    ///
    /// [`AuthError::Poisoned`] if the table is unusable.
    pub fn record_success(&self, user: &str) -> Result<(), AuthError> {
        self.table
            .lock()
            .map_err(|_| AuthError::Poisoned)?
            .remove(&Key::User(user.to_owned()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn cfg() -> LoginLimitConfig {
        LoginLimitConfig {
            max_failures_per_user: 3,
            max_failures_per_address: 5,
            window_secs: 100,
            lockout_secs: 10,
            max_lockout_secs: 25,
        }
    }

    const A: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
    const B: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));

    #[test]
    fn user_is_locked_after_limit_with_growing_backoff() {
        let t = LoginThrottle::new(cfg());
        let now = Instant::now();
        for _ in 0..2 {
            t.record_failure("alice", Some(A), now).unwrap();
        }
        assert_eq!(t.check("alice", Some(B), now).unwrap(), None);
        t.record_failure("alice", Some(A), now).unwrap();
        assert_eq!(
            t.check("alice", Some(B), now).unwrap(),
            Some(Duration::from_secs(10))
        );
        let later = now + Duration::from_secs(11);
        assert_eq!(t.check("alice", Some(B), later).unwrap(), None);
        for _ in 0..3 {
            t.record_failure("alice", Some(B), later).unwrap();
        }
        assert_eq!(
            t.check("alice", None, later).unwrap(),
            Some(Duration::from_secs(20))
        );
        let later2 = later + Duration::from_secs(21);
        for _ in 0..3 {
            t.record_failure("alice", None, later2).unwrap();
        }
        // Capped at max_lockout_secs.
        assert_eq!(
            t.check("alice", None, later2).unwrap(),
            Some(Duration::from_secs(25))
        );
    }

    #[test]
    fn address_is_locked_across_user_names() {
        let t = LoginThrottle::new(cfg());
        let now = Instant::now();
        for i in 0..5 {
            t.record_failure(&format!("user{i}"), Some(A), now).unwrap();
        }
        assert!(t.check("someone-else", Some(A), now).unwrap().is_some());
        assert_eq!(t.check("someone-else", Some(B), now).unwrap(), None);
    }

    #[test]
    fn old_failures_are_forgotten() {
        let t = LoginThrottle::new(cfg());
        let now = Instant::now();
        t.record_failure("bob", None, now).unwrap();
        t.record_failure("bob", None, now).unwrap();
        let later = now + Duration::from_secs(101);
        t.record_failure("bob", None, later).unwrap();
        assert_eq!(t.check("bob", None, later).unwrap(), None);
    }

    #[test]
    fn success_clears_user_but_not_address() {
        let t = LoginThrottle::new(cfg());
        let now = Instant::now();
        for _ in 0..2 {
            t.record_failure("carol", Some(A), now).unwrap();
        }
        t.record_success("carol").unwrap();
        t.record_failure("carol", Some(A), now).unwrap();
        assert_eq!(t.check("carol", None, now).unwrap(), None);
        for _ in 0..2 {
            t.record_failure("dave", Some(A), now).unwrap();
        }
        assert!(t.check("x", Some(A), now).unwrap().is_some());
    }

    #[test]
    fn config_validation() {
        assert!(LoginLimitConfig::default().validate().is_ok());
        let mut c = cfg();
        c.max_failures_per_user = 0;
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.max_lockout_secs = 1;
        assert!(c.validate().is_err());
    }
}
