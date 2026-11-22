// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Web UI and JSON API of lutshark-index.
//!
//! Routes:
//!
//! | Route | Permission | Purpose |
//! |---|---|---|
//! | `GET /healthz` | none | liveness probe |
//! | `GET /api/v1/about` | none | version, commit, source URL (AGPL section 13) |
//! | `GET /` | `Browse` | index page with symbol search |
//! | `GET/POST /login`, `POST /logout` | none | session handling (mode `local`) |
//! | `GET /api/v1/whoami` | authenticated | current principal |
//! | `GET /api/v1/symbols?q=` | `Search` | symbol search |
//! | `GET /api/v1/coverage` | `ViewCoverage` | coverage report |
//! | `GET /api/v1/comments` | `ViewComments` | review threads with history |
//! | `GET /p/{project}/comments` | `ViewComments` | review threads of a project |
//! | `POST /p/{project}/comment`, `POST /review/...` | `Comment` | write review comments |
//!
//! # Invariants
//!
//! * Handlers check [`Permission`] values through [`access`], never role
//!   names.
//! * Every HTML page carries the source link footer ([`html::footer`]).
//! * All dynamic HTML content is escaped ([`html::escape`]).
//! * Passwords, hashes, tokens and cookie values are never logged.

pub mod catalog;
pub mod config;
mod constraints;
pub mod criteria;
mod hdl_link;
pub mod html;
pub mod isolate;
pub mod markdown;
mod platform;
mod routes;
pub mod server;
mod submodules;
pub mod tls;

use std::sync::Arc;

use axum::Router;
use axum::http::{HeaderMap, header};
use lutshark_auth::{AuthError, Authenticator, Permission, Principal};
use lutshark_model::Frontend;
use lutshark_store::{IndexStore, ReviewStore};
use serde::Serialize;

pub use config::{Config, ConfigError, ReviewConfig, ServerConfig, StorageConfig, TlsConfig};
pub use server::{ServeError, serve, serve_on};

/// Version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Git commit of this build (`unknown` if it could not be determined).
pub const BUILD_COMMIT: &str = env!("LUTSHARK_BUILD_COMMIT");

/// The index and the review data, in one store.
#[derive(Clone)]
pub struct Storage {
    /// The index.
    pub index: Arc<dyn IndexStore>,
    /// Review comments.
    pub review: Arc<dyn ReviewStore>,
}

impl Storage {
    /// A new in-memory store (contents are lost on restart).
    #[must_use]
    pub fn memory() -> Self {
        let m = Arc::new(lutshark_store::MemoryStore::new());
        Self {
            index: m.clone(),
            review: m,
        }
    }
}

/// Opens the store configured in `[storage]`: the SQLite database at
/// `path`, or an in-memory store when no path is set.
///
/// # Errors
///
/// The store's error if the database cannot be opened or migrated, or was
/// written by a newer lutshark.
pub fn open_store(config: &StorageConfig) -> Result<Storage, lutshark_store::StoreError> {
    Ok(match &config.path {
        Some(path) => {
            let s = Arc::new(lutshark_store::SqliteStore::open(path)?);
            Storage {
                index: s.clone(),
                review: s,
            }
        }
        None => Storage::memory(),
    })
}

/// Name of the session cookie.
pub const SESSION_COOKIE: &str = "lutshark_session";

/// Facts about the running build, shown in `/api/v1/about` and the footer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct About {
    /// Product name.
    pub name: String,
    /// Version of this build.
    pub version: String,
    /// Git commit of this build.
    pub commit: String,
    /// Repository URL from the configuration.
    pub source_url: String,
    /// Link to the source of exactly this build.
    pub source_link: String,
    /// SPDX licence identifier.
    pub license: String,
}

impl About {
    /// Builds the record for this binary and `source_url`.
    #[must_use]
    pub fn new(source_url: &str) -> Self {
        let base = source_url.trim_end_matches('/');
        let source_link = if BUILD_COMMIT == "unknown" {
            base.to_owned()
        } else {
            format!("{base}/tree/{BUILD_COMMIT}")
        };
        Self {
            name: "lutshark-index".to_owned(),
            version: VERSION.to_owned(),
            commit: BUILD_COMMIT.to_owned(),
            source_url: base.to_owned(),
            source_link,
            license: "AGPL-3.0-only".to_owned(),
        }
    }
}

/// Shared state of all handlers.
#[derive(Clone)]
pub struct AppState {
    /// Authentication and sessions.
    pub auth: Arc<Authenticator>,
    /// The index.
    pub store: Arc<dyn IndexStore>,
    /// Review comments.
    pub review: Arc<dyn ReviewStore>,
    /// Criteria catalogues findings are tagged with.
    pub criteria: Arc<criteria::Catalogues>,
    /// Build facts.
    pub about: Arc<About>,
    /// Projects of the repository directory.
    pub catalog: Arc<catalog::Catalog>,
    /// Language frontends, in the order they are offered files.
    pub frontends: Arc<Vec<Arc<dyn Frontend>>>,
}

impl AppState {
    /// Creates the state from a validated configuration and an index
    /// store; review comments are kept in memory (see
    /// [`AppState::with_review`]).
    ///
    /// # Errors
    ///
    /// [`AuthError`] if the authentication setup is invalid.
    pub fn new(config: &Config, store: Arc<dyn IndexStore>) -> Result<Self, AuthError> {
        Ok(Self {
            auth: Arc::new(Authenticator::new(config.auth.clone())?),
            store,
            review: Arc::new(lutshark_store::MemoryStore::new()),
            criteria: Arc::new(criteria::Catalogues::built_in()),
            about: Arc::new(About::new(&config.server.source_url)),
            catalog: Arc::new(catalog::Catalog::new()),
            frontends: Arc::new(default_frontends()),
        })
    }

    /// Creates the state from a validated configuration and a store
    /// opened with [`open_store`].
    ///
    /// # Errors
    ///
    /// [`AuthError`] if the authentication setup is invalid.
    pub fn with_storage(config: &Config, storage: Storage) -> Result<Self, AuthError> {
        Ok(Self::new(config, storage.index)?.with_review(storage.review))
    }

    /// Uses `criteria` as the catalogues (default: the built-in ones).
    #[must_use]
    pub fn with_criteria(mut self, criteria: criteria::Catalogues) -> Self {
        self.criteria = Arc::new(criteria);
        self
    }

    /// Runs the frontends named in [`isolate::ISOLATED`] in helper
    /// processes started as `exe frontend <name>`, with resource limits.
    #[must_use]
    pub fn with_isolated_frontends(mut self, exe: &std::path::Path) -> Self {
        self.frontends = Arc::new(isolate::isolate(default_frontends(), exe));
        self
    }

    /// Uses `frontends` instead of [`default_frontends`] (tests that must
    /// not depend on the tools installed on the machine).
    #[must_use]
    pub fn with_frontends(mut self, frontends: Vec<Arc<dyn Frontend>>) -> Self {
        self.frontends = Arc::new(frontends);
        self
    }

    /// Uses `review` for review comments.
    #[must_use]
    pub fn with_review(mut self, review: Arc<dyn ReviewStore>) -> Self {
        self.review = review;
        self
    }

    /// Scans the repository directory and indexes new commits now
    /// (blocking).
    #[must_use = "the report says what was skipped"]
    pub fn scan_repos(&self, config: &catalog::ReposConfig) -> catalog::ScanReport {
        self.catalog
            .scan(config, self.store.as_ref(), self.frontends.as_slice())
    }
}

/// The frontends of this build.
#[must_use]
pub fn default_frontends() -> Vec<Arc<dyn Frontend>> {
    // Each file goes to the first frontend that accepts it: Quartus Tcl
    // files to the sandbox, Platform Designer systems to the XML reader,
    // VHDL to the VHDL frontend and Verilog/SystemVerilog to slang (each
    // accepts nothing when its libraries or binary are missing), the rest
    // (and HDL without a semantic frontend), C/C++ and other Tcl to the
    // lexical index.
    vec![
        Arc::new(lutshark_tcl::TclFrontend::new()),
        Arc::new(lutshark_qsys::QsysFrontend::new()),
        Arc::new(lutshark_hdl_vhdl::VhdlFrontend::new()),
        Arc::new(lutshark_hdl_verilog::VerilogFrontend::new()),
        Arc::new(lutshark_lexical::LexicalFrontend::new()),
    ]
}

/// Why a request was not served.
#[derive(Debug)]
pub enum Denied {
    /// No valid session (mode `local`).
    Unauthenticated,
    /// Authenticated, but lacking a permission.
    Forbidden(Permission),
    /// Internal failure; details are logged, not returned.
    Internal,
}

/// The session token from the request cookies, if any.
#[must_use]
pub fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == SESSION_COOKIE)
        .map(|(_, v)| v.to_owned())
}

/// Resolves the principal of a request and checks `permission` (if any).
///
/// # Errors
///
/// [`Denied`] if the request is not authenticated, lacks the permission,
/// or the session table is unusable.
pub fn access(
    state: &AppState,
    headers: &HeaderMap,
    permission: Option<Permission>,
) -> Result<Principal, Denied> {
    let principal = if let Some(p) = state.auth.anonymous() {
        p
    } else {
        let token = session_token(headers).ok_or(Denied::Unauthenticated)?;
        match state.auth.session(&token) {
            Ok(Some(p)) => p,
            Ok(None) => return Err(Denied::Unauthenticated),
            Err(e) => {
                tracing::error!(error = %e, "session lookup failed");
                return Err(Denied::Internal);
            }
        }
    };
    match permission {
        Some(p) if !principal.can(p) => Err(Denied::Forbidden(p)),
        _ => Ok(principal),
    }
}

/// Builds the router with all routes and security headers.
pub fn router(state: AppState) -> Router {
    routes::router(state)
}
