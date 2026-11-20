// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Argon2id password hashing and verification.
//!
//! New hashes use the second recommended parameter set of RFC 9106
//! (section 4): Argon2id, 64 MiB memory, 3 passes, 4 lanes, 16-byte random
//! salt, 32-byte tag. Verification reads the parameters from the PHC
//! string, so existing hashes keep working when the defaults change, but
//! hashes below [`MIN_MEMORY_KIB`] / [`MIN_ITERATIONS`] (the OWASP minimum)
//! are rejected by the configuration check.

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};

use crate::AuthError;

/// Memory cost of new hashes in KiB (64 MiB).
pub const MEMORY_KIB: u32 = 64 * 1024;
/// Passes of new hashes.
pub const ITERATIONS: u32 = 3;
/// Lanes of new hashes.
pub const PARALLELISM: u32 = 4;

/// Weakest accepted memory cost in KiB (OWASP: 19 MiB).
pub const MIN_MEMORY_KIB: u32 = 19 * 1024;
/// Weakest accepted number of passes (OWASP: 2).
pub const MIN_ITERATIONS: u32 = 2;

/// Minimum length of a new password, in characters.
pub const MIN_PASSWORD_CHARS: usize = 12;
/// Maximum length of any password, in bytes. Longer input is rejected
/// before hashing so that it cannot be used to burn CPU.
pub const MAX_PASSWORD_BYTES: usize = 1024;

fn hasher() -> Result<Argon2<'static>, AuthError> {
    let params = Params::new(MEMORY_KIB, ITERATIONS, PARALLELISM, None)
        .map_err(|e| AuthError::Crypto(e.to_string()))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

/// Checks a new password against the policy (length only; composition
/// rules make passwords weaker in practice).
///
/// # Errors
///
/// [`AuthError::WeakPassword`] with the reason.
pub fn check_password_policy(password: &str) -> Result<(), AuthError> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(AuthError::WeakPassword(format!(
            "must have at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(AuthError::WeakPassword(format!(
            "must not exceed {MAX_PASSWORD_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Hashes `password` with Argon2id and a random salt; returns a PHC
/// string. Does not apply [`check_password_policy`].
///
/// # Errors
///
/// [`AuthError::Crypto`] if hashing fails.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    hasher()?
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Crypto(e.to_string()))
}

/// Checks that `hash` is an Argon2id PHC string at least as strong as the
/// accepted minimum. The error text never contains the hash.
///
/// # Errors
///
/// A short reason why the hash is not acceptable.
pub fn check_hash_strength(hash: &str) -> Result<(), &'static str> {
    let parsed = PasswordHash::new(hash).map_err(|_| "not a PHC string")?;
    if parsed.algorithm != Algorithm::Argon2id.ident() {
        return Err("not Argon2id");
    }
    let params = Params::try_from(&parsed).map_err(|_| "invalid Argon2 parameters")?;
    if params.m_cost() < MIN_MEMORY_KIB || params.t_cost() < MIN_ITERATIONS {
        return Err("Argon2 parameters below the accepted minimum (m=19456, t=2)");
    }
    Ok(())
}

/// Whether `password` matches the Argon2id PHC string `hash`.
///
/// Returns `false` for malformed hashes, hashes of any other algorithm (so
/// a configuration cannot downgrade the scheme) and passwords longer than
/// [`MAX_PASSWORD_BYTES`].
#[must_use]
pub fn verify_password(hash: &str, password: &str) -> bool {
    if password.len() > MAX_PASSWORD_BYTES {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    if parsed.algorithm != Algorithm::Argon2id.ident() {
        return false;
    }
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_rfc9106_parameters() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$v=19$m=65536,t=3,p=4$"), "{h}");
        assert!(verify_password(&h, "correct horse battery"));
        assert!(!verify_password(&h, "wrong horse battery"));
        assert_eq!(check_hash_strength(&h), Ok(()));
    }

    #[test]
    fn salts_differ() {
        assert_ne!(hash_password("x").unwrap(), hash_password("x").unwrap());
    }

    #[test]
    fn rejects_other_algorithms_and_garbage() {
        let h = hash_password("pw").unwrap();
        let argon2i = h.replacen("$argon2id$", "$argon2i$", 1);
        assert!(!verify_password(&argon2i, "pw"));
        assert!(check_hash_strength(&argon2i).is_err());
        assert!(!verify_password("not a hash", "pw"));
        assert!(!verify_password("", ""));
    }

    #[test]
    fn weak_parameters_are_rejected() {
        let weak = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(4096, 1, 1, None).unwrap(),
        )
        .hash_password(b"pw", &SaltString::generate(&mut OsRng))
        .unwrap()
        .to_string();
        assert!(verify_password(&weak, "pw"));
        assert!(check_hash_strength(&weak).is_err());
    }

    #[test]
    fn password_policy() {
        assert!(check_password_policy("short").is_err());
        assert!(check_password_policy("twelve chars").is_ok());
        assert!(check_password_policy(&"x".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
        let h = hash_password("pw").unwrap();
        assert!(!verify_password(&h, &"x".repeat(MAX_PASSWORD_BYTES + 1)));
    }
}
