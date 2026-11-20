// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Argon2id password hashing and verification.

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2};

use crate::AuthError;

/// Hashes `password` with Argon2id (default parameters of the `argon2`
/// crate) and a random salt; returns a PHC string.
///
/// # Errors
///
/// [`AuthError::Crypto`] if hashing fails.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Crypto(e.to_string()))
}

/// Whether `password` matches the Argon2id PHC string `hash`.
///
/// Returns `false` for malformed hashes and for hashes of any other
/// algorithm, so a configuration cannot downgrade to a weaker scheme.
#[must_use]
pub fn verify_password(hash: &str, password: &str) -> bool {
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
    fn round_trip() {
        let h = hash_password("correct horse").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password(&h, "correct horse"));
        assert!(!verify_password(&h, "wrong horse"));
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
        assert!(!verify_password("not a hash", "pw"));
        assert!(!verify_password("", ""));
    }
}
