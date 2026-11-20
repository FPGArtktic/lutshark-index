// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The users file: accounts kept outside the configuration.
//!
//! In a container the configuration is part of the deployment (read-only)
//! while accounts are data. `auth.users_file` points to a TOML file in the
//! data volume that `lutshark user ...` edits and the server re-reads when
//! it changes, so upgrading the image never touches accounts.
//!
//! Writes are atomic (temporary file in the same directory, then rename)
//! and the file is created with mode 0600 on Unix.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{AuthError, UserConfig, validate_users};

const HEADER: &str = "# lutshark users file. Managed by `lutshark user`; edit with care.\n\
# Contains password hashes: keep it readable by the server user only.\n\n";

/// Contents of the users file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsersFile {
    /// The accounts.
    #[serde(default)]
    pub users: Vec<UserConfig>,
}

fn io_err(path: &Path, e: &std::io::Error) -> AuthError {
    AuthError::Config(format!("users file {}: {e}", path.display()))
}

impl UsersFile {
    /// Parses and validates file contents.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] for TOML errors or invalid accounts.
    pub fn parse(text: &str) -> Result<Self, AuthError> {
        let f: Self = toml::from_str(text)
            .map_err(|e| AuthError::Config(format!("users file: {}", e.message())))?;
        validate_users(&f.users)?;
        Ok(f)
    }

    /// Serialises the accounts, with an explanatory header.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if serialisation fails.
    pub fn render(&self) -> Result<String, AuthError> {
        let body =
            toml::to_string(self).map_err(|e| AuthError::Config(format!("users file: {e}")))?;
        Ok(format!("{HEADER}{body}"))
    }

    /// Loads the file; a missing file is an empty account list.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if the file cannot be read or is invalid.
    pub fn load(path: &Path) -> Result<Self, AuthError> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(io_err(path, &e)),
        }
    }

    /// Validates and writes the file atomically.
    ///
    /// # Errors
    ///
    /// [`AuthError::Config`] if the accounts are invalid or the file cannot
    /// be written.
    pub fn save(&self, path: &Path) -> Result<(), AuthError> {
        validate_users(&self.users)?;
        let text = self.render()?;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path.file_name().ok_or_else(|| {
            AuthError::Config(format!("users file {}: no file name", path.display()))
        })?;
        let tmp = dir.join(format!(
            ".{}.tmp.{}",
            name.to_string_lossy(),
            std::process::id()
        ));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let result = (|| {
            let mut f = opts.open(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(io_err(path, &e));
        }
        Ok(())
    }

    /// The account named `name`, if any.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&UserConfig> {
        self.users.iter().find(|u| u.name == name)
    }

    /// Mutable access to the account named `name`, if any.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut UserConfig> {
        self.users.iter_mut().find(|u| u.name == name)
    }

    /// Removes the account named `name`; returns whether it existed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.users.len();
        self.users.retain(|u| u.name != name);
        self.users.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Role, hash_password};

    fn user(name: &str, role: Role) -> UserConfig {
        UserConfig {
            name: name.into(),
            password_hash: hash_password("a long passphrase").unwrap(),
            role,
        }
    }

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lutshark-users-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn missing_file_is_empty() {
        let d = tmpdir("missing");
        assert_eq!(
            UsersFile::load(&d.join("users.toml")).unwrap(),
            UsersFile::default()
        );
    }

    #[test]
    fn save_and_load_round_trip_with_private_mode() {
        let d = tmpdir("roundtrip");
        let p = d.join("users.toml");
        let mut f = UsersFile::default();
        f.users.push(user("alice", Role::Auditor));
        f.users.push(user("bob", Role::Viewer));
        f.save(&p).unwrap();
        let back = UsersFile::load(&p).unwrap();
        assert_eq!(back, f);
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("# lutshark users file"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // No temporary files left behind.
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[test]
    fn invalid_contents_are_rejected() {
        assert!(
            UsersFile::parse("[[users]]\nname = \"a\"\npassword_hash = \"x\"\nrole = \"viewer\"\n")
                .is_err()
        );
        assert!(UsersFile::parse("bogus = 1\n").is_err());
        let mut f = UsersFile::default();
        f.users.push(user("a", Role::Viewer));
        f.users.push(user("a", Role::Admin));
        assert!(f.save(&tmpdir("dup").join("u.toml")).is_err());
    }

    #[test]
    fn edit_helpers() {
        let mut f = UsersFile::default();
        f.users.push(user("alice", Role::Viewer));
        f.get_mut("alice").unwrap().role = Role::Admin;
        assert_eq!(f.get("alice").unwrap().role, Role::Admin);
        assert!(f.remove("alice"));
        assert!(!f.remove("alice"));
    }
}
