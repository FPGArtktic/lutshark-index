// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Server configuration (TOML).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use lutshark_auth::{AuthConfig, AuthError, AuthMode};
use serde::Deserialize;
use thiserror::Error;

/// Default repository URL used for the AGPL source link.
pub const DEFAULT_SOURCE_URL: &str = "https://github.com/FPGArtktic/lutshark-index";

/// Configuration error.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// Path of the configuration file.
        path: String,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The file is not valid TOML or does not match the schema.
    #[error("invalid configuration: {0}")]
    Parse(#[from] toml::de::Error),
    /// A value is not acceptable.
    #[error("invalid configuration: {0}")]
    Invalid(String),
    /// The `[auth]` section is not acceptable.
    #[error(transparent)]
    Auth(#[from] AuthError),
}

/// The `[server]` section.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    /// Address to listen on. Default: `127.0.0.1:8080`.
    pub bind: SocketAddr,
    /// Public URL of the source repository of this build. The UI links to
    /// `<source_url>/tree/<commit>` on every page (AGPL section 13).
    pub source_url: String,
    /// Serve HTTPS instead of HTTP (`[server.tls]`).
    pub tls: Option<TlsConfig>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 8080)),
            source_url: DEFAULT_SOURCE_URL.to_owned(),
            tls: None,
        }
    }
}

/// The `[server.tls]` section.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsConfig {
    /// PEM file with the certificate chain, leaf first.
    pub cert: PathBuf,
    /// PEM file with the private key (PKCS#8, PKCS#1 or SEC1).
    pub key: PathBuf,
    /// Also accept TLS 1.2 (no post-quantum key exchange). Default:
    /// `false`, TLS 1.3 only.
    #[serde(default)]
    pub allow_tls12: bool,
}

/// The `[storage]` section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StorageConfig {
    /// SQLite database file holding the index (created if missing,
    /// migrated automatically). Unset: the index is kept in memory and
    /// rebuilt on every start.
    pub path: Option<PathBuf>,
}

/// The `[review]` section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReviewConfig {
    /// Directory of additional criteria catalogues (`*.toml`), loaded at
    /// start next to the built-in CC 3.1 R5 and CC:2022.
    pub catalogue_dir: Option<PathBuf>,
}

/// The whole configuration file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// `[server]`.
    pub server: ServerConfig,
    /// `[auth]`.
    pub auth: AuthConfig,
    /// `[repos]`: directory of git repositories to index and browse.
    pub repos: Option<crate::catalog::ReposConfig>,
    /// `[storage]`: where the index is kept.
    pub storage: StorageConfig,
    /// `[review]`: review comments and findings.
    pub review: ReviewConfig,
}

impl Config {
    /// Parses and validates TOML text.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Parse`] for syntax or schema errors, otherwise the
    /// errors of [`Config::validate`].
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let c: Self = toml::from_str(text)?;
        c.validate()?;
        Ok(c)
    }

    /// Reads, parses and validates a configuration file.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Read`] if the file cannot be read, otherwise the
    /// errors of [`Config::from_toml`].
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_toml(&text)
    }

    /// Checks values that the schema cannot express.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] if `server.source_url` is not an http(s)
    /// URL; [`ConfigError::Auth`] for errors in `[auth]`.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let url = &self.server.source_url;
        let scheme_ok = url.starts_with("https://") || url.starts_with("http://");
        if !scheme_ok || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(ConfigError::Invalid(
                "server.source_url must be an http(s) URL; the AGPL source link cannot be disabled"
                    .to_owned(),
            ));
        }
        self.auth.validate()?;
        if let Some(r) = &self.repos {
            if !r.root.is_absolute() {
                return Err(ConfigError::Invalid(
                    "repos.root must be an absolute path".to_owned(),
                ));
            }
            if r.scan_interval_secs == 0 || r.max_versions == 0 || r.max_file_bytes == 0 {
                return Err(ConfigError::Invalid(
                    "repos.scan_interval_secs, max_versions and max_file_bytes must be positive"
                        .to_owned(),
                ));
            }
            for b in &r.builds {
                b.validate()
                    .map_err(|e| ConfigError::Invalid(format!("repos.builds: {e}")))?;
            }
        }
        if let Some(p) = &self.review.catalogue_dir
            && !p.is_absolute()
        {
            return Err(ConfigError::Invalid(
                "review.catalogue_dir must be an absolute path".to_owned(),
            ));
        }
        if let Some(p) = &self.storage.path
            && !p.is_absolute()
        {
            return Err(ConfigError::Invalid(
                "storage.path must be an absolute path".to_owned(),
            ));
        }
        Ok(())
    }

    /// Non-fatal problems worth logging at startup.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        if self.auth.mode == AuthMode::None && !self.server.bind.ip().is_loopback() {
            w.push(format!(
                "auth.mode = \"none\" on non-loopback address {}: everyone who can reach it gets role {}",
                self.server.bind, self.auth.anonymous_role
            ));
        }
        if self.repos.is_some() && self.storage.path.is_none() {
            w.push(
                "[storage] path is not set: the index is kept in memory and rebuilt on every \
                 start, and review comments are lost on restart"
                    .to_owned(),
            );
        }
        if self.auth.mode == AuthMode::Local && !self.auth.cookie_secure {
            w.push(
                "auth.cookie_secure = false: session cookies are sent over plain HTTP".to_owned(),
            );
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_path_must_be_absolute() {
        let c =
            Config::from_toml("[storage]\npath = \"/var/lib/lutshark/index.sqlite3\"\n").unwrap();
        assert_eq!(
            c.storage.path.as_deref(),
            Some(Path::new("/var/lib/lutshark/index.sqlite3"))
        );
        assert!(Config::from_toml("[storage]\npath = \"index.sqlite3\"\n").is_err());
        assert!(
            Config::from_toml("[storage]\nfile = \"/x\"\n").is_err(),
            "unknown key"
        );
    }

    #[test]
    fn empty_file_gives_safe_defaults() {
        let c = Config::from_toml("").unwrap();
        assert!(c.server.bind.ip().is_loopback());
        assert_eq!(c.auth.mode, AuthMode::None);
        assert_eq!(c.warnings(), Vec::<String>::new());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(Config::from_toml("[server]\nbindd = \"0.0.0.0:1\"\n").is_err());
    }

    #[test]
    fn source_link_cannot_be_disabled() {
        for bad in ["", "ftp://x", "https://a b", "javascript:alert(1)"] {
            let t = format!("[server]\nsource_url = {bad:?}\n");
            assert!(Config::from_toml(&t).is_err(), "{bad}");
        }
    }

    #[test]
    fn anonymous_admin_is_rejected_without_flag() {
        assert!(Config::from_toml("[auth]\nanonymous_role = \"admin\"\n").is_err());
        assert!(
            Config::from_toml("[auth]\nanonymous_role = \"admin\"\nallow_anonymous_admin = true\n")
                .is_ok()
        );
    }

    #[test]
    fn mode_none_on_public_address_warns() {
        let c = Config::from_toml("[server]\nbind = \"0.0.0.0:8080\"\n").unwrap();
        assert_eq!(c.warnings().len(), 1);
    }
}
