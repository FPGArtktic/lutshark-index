// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The `lutshark` command: `serve`, `check-config`, `user`, `hash-password`
//! and `healthcheck`.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use lutshark_auth::{AuthError, Role, UserConfig, UsersFile, check_password_policy, hash_password};
use lutshark_store::MemoryStore;
use lutshark_web::{AppState, Config, ConfigError, ServeError};
use thiserror::Error;

#[derive(Parser)]
#[command(
    name = "lutshark",
    version,
    about = "Cross-referencer for Quartus FPGA projects"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the web server.
    Serve {
        /// Configuration file (TOML).
        #[arg(long)]
        config: PathBuf,
    },
    /// Validate a configuration file and exit.
    CheckConfig {
        /// Configuration file (TOML).
        #[arg(long)]
        config: PathBuf,
    },
    /// Manage accounts in `auth.users_file`. Passwords are read from the
    /// first line of stdin. A running server picks up changes without a
    /// restart.
    User {
        /// Configuration file (TOML) that names `auth.users_file`.
        #[arg(long)]
        config: PathBuf,
        #[command(subcommand)]
        action: UserAction,
    },
    /// Read a password from the first line of stdin and print its Argon2id
    /// hash for `[[auth.users]] password_hash`.
    HashPassword,
    /// Exit 0 if the server configured in `--config` answers (for container
    /// health checks).
    Healthcheck {
        /// Configuration file (TOML).
        #[arg(long)]
        config: PathBuf,
    },
    /// Internal: run one frontend with resource limits, input and output
    /// as JSON on stdin and stdout (started by the server).
    #[command(hide = true)]
    Frontend {
        /// Frontend name, for example `hdl-vhdl`.
        name: String,
    },
}

#[derive(Subcommand)]
enum UserAction {
    /// Create an account.
    Add {
        /// Login name.
        name: String,
        /// viewer, auditor or admin.
        #[arg(long, value_parser = parse_role)]
        role: Role,
    },
    /// Set a new password (ends the user's sessions).
    Passwd {
        /// Login name.
        name: String,
    },
    /// Change the role of an account.
    SetRole {
        /// Login name.
        name: String,
        /// viewer, auditor or admin.
        #[arg(value_parser = parse_role)]
        role: Role,
    },
    /// Delete an account (ends the user's sessions).
    Del {
        /// Login name.
        name: String,
    },
    /// List accounts (names and roles, never hashes).
    List,
}

fn parse_role(s: &str) -> Result<Role, String> {
    Role::ALL
        .into_iter()
        .find(|r| r.as_str() == s)
        .ok_or_else(|| format!("unknown role {s:?} (viewer, auditor, admin)"))
}

#[derive(Debug, Error)]
enum CliError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error("{context}: {source}")]
    Io {
        context: &'static str,
        source: std::io::Error,
    },
    #[error(transparent)]
    Serve(#[from] ServeError),
    #[error("index store: {0}")]
    Store(#[from] lutshark_store::StoreError),
    #[error(transparent)]
    Catalogue(#[from] lutshark_web::criteria::CatalogueError),
    #[error("empty password")]
    EmptyPassword,
    #[error("{0}")]
    Usage(String),
    #[error("server not healthy: {0}")]
    Unhealthy(String),
    #[error("frontend helper: {0}")]
    Frontend(String),
}

fn io(context: &'static str) -> impl FnOnce(std::io::Error) -> CliError {
    move |source| CliError::Io { context, source }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Serve { config } => serve(&config),
        Command::CheckConfig { config } => check_config(&config),
        Command::User { config, action } => user(&config, action),
        Command::HashPassword => hash_from_stdin(),
        Command::Healthcheck { config } => healthcheck(&config),
        Command::Frontend { name } => {
            lutshark_web::isolate::helper(&name).map_err(CliError::Frontend)
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lutshark: {e}");
            ExitCode::FAILURE
        }
    }
}

fn check_config(path: &Path) -> Result<(), CliError> {
    let config = Config::load(path)?;
    // Building the state also loads the users file and validates every
    // password hash.
    let state = AppState::new(&config, Arc::new(MemoryStore::new()))?;
    let catalogues =
        lutshark_web::criteria::Catalogues::load(config.review.catalogue_dir.as_deref())?;
    if let Some(tls) = &config.server.tls {
        lutshark_web::tls::server_config(tls).map_err(ServeError::from)?;
    }
    // The database itself is not opened: that would migrate it.
    let storage = match &config.storage.path {
        Some(p) => {
            let dir = p.parent().filter(|d| d.is_dir()).ok_or_else(|| {
                CliError::Usage(format!(
                    "storage.path {}: the directory does not exist",
                    p.display()
                ))
            })?;
            format!(
                "sqlite:{}",
                dir.join(p.file_name().unwrap_or_default()).display()
            )
        }
        None => "memory".to_owned(),
    };
    for w in config.warnings() {
        eprintln!("warning: {w}");
    }
    println!(
        "configuration OK: bind={}, auth.mode={:?}, users={}, storage={storage}, catalogues={}",
        config.server.bind,
        config.auth.mode,
        state.auth.accounts()?.len(),
        catalogues.all().len()
    );
    Ok(())
}

/// Reads a new password from the first line of stdin and hashes it.
fn new_password_hash() -> Result<String, CliError> {
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(io("reading password from stdin"))?;
    let password = line.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        return Err(CliError::EmptyPassword);
    }
    check_password_policy(password)?;
    Ok(hash_password(password)?)
}

fn hash_from_stdin() -> Result<(), CliError> {
    let hash = new_password_hash()?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{hash}").map_err(io("writing hash"))?;
    Ok(())
}

fn user(config: &Path, action: UserAction) -> Result<(), CliError> {
    let config = Config::load(config)?;
    let path = config.auth.users_file.clone().ok_or_else(|| {
        CliError::Usage("auth.users_file is not set in the configuration".to_owned())
    })?;
    let inline = |name: &str| config.auth.users.iter().any(|u| u.name == name);
    let mut file = UsersFile::load(&path)?;
    let missing = |name: &str| {
        if inline(name) {
            CliError::Usage(format!(
                "user {name:?} is defined in the configuration file; edit it there"
            ))
        } else {
            CliError::Usage(format!("no such user {name:?}"))
        }
    };
    match action {
        UserAction::List => {
            let mut out = std::io::stdout().lock();
            for u in &config.auth.users {
                writeln!(out, "{}\t{}\t(configuration)", u.name, u.role).map_err(io("writing"))?;
            }
            for u in &file.users {
                writeln!(out, "{}\t{}", u.name, u.role).map_err(io("writing"))?;
            }
            return Ok(());
        }
        UserAction::Add { name, role } => {
            if inline(&name) || file.get(&name).is_some() {
                return Err(CliError::Usage(format!("user {name:?} already exists")));
            }
            let password_hash = new_password_hash()?;
            file.users.push(UserConfig {
                name,
                password_hash,
                role,
            });
        }
        UserAction::Passwd { name } => {
            let hash = new_password_hash()?;
            file.get_mut(&name)
                .ok_or_else(|| missing(&name))?
                .password_hash = hash;
        }
        UserAction::SetRole { name, role } => {
            file.get_mut(&name).ok_or_else(|| missing(&name))?.role = role;
        }
        UserAction::Del { name } => {
            if !file.remove(&name) {
                return Err(missing(&name));
            }
        }
    }
    file.save(&path)?;
    eprintln!("saved {}", path.display());
    Ok(())
}

fn healthcheck(config: &Path) -> Result<(), CliError> {
    use std::io::Read as _;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
    use std::time::Duration;

    let config = Config::load(config)?;
    let mut addr = config.server.bind;
    if addr.ip().is_unspecified() {
        let lo = match addr.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        };
        addr = SocketAddr::new(lo, addr.port());
    }
    let timeout = Duration::from_secs(3);
    let mut s = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| CliError::Unhealthy(format!("connect {addr}: {e}")))?;
    if config.server.tls.is_some() {
        // Accepting the connection is enough; a TLS client here would need
        // the server's trust anchors.
        return Ok(());
    }
    s.set_read_timeout(Some(timeout)).map_err(io("socket"))?;
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|e| CliError::Unhealthy(e.to_string()))?;
    let mut resp = String::new();
    s.read_to_string(&mut resp)
        .map_err(|e| CliError::Unhealthy(e.to_string()))?;
    if resp.starts_with("HTTP/1.1 200") && resp.ends_with("ok") {
        Ok(())
    } else {
        Err(CliError::Unhealthy(
            resp.lines().next().unwrap_or("no response").to_owned(),
        ))
    }
}

fn init_tracing() {
    let level = std::env::var("LUTSHARK_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(tracing::Level::INFO);
    tracing_subscriber::fmt().with_max_level(level).init();
}

fn serve(path: &Path) -> Result<(), CliError> {
    let config = Config::load(path)?;
    init_tracing();
    for w in config.warnings() {
        tracing::warn!("{w}");
    }
    let store = lutshark_web::open_store(&config.storage)?;
    if let Some(p) = &config.storage.path {
        tracing::info!(path = %p.display(), "index and review comments stored in SQLite");
    } else {
        tracing::info!("index and review comments kept in memory");
    }
    let catalogues =
        lutshark_web::criteria::Catalogues::load(config.review.catalogue_dir.as_deref())?;
    tracing::info!(
        catalogues = catalogues.all().len(),
        "criteria catalogues loaded"
    );
    let exe = std::env::current_exe().map_err(io("locating the lutshark binary"))?;
    let state = AppState::with_storage(&config, store)?
        .with_criteria(catalogues)
        .with_isolated_frontends(&exe);
    tracing::info!(
        version = lutshark_web::VERSION,
        commit = lutshark_web::BUILD_COMMIT,
        source = %state.about.source_link,
        "starting lutshark"
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(io("starting runtime"))?;
    let scheme = if config.server.tls.is_some() {
        "https (TLS 1.3, X25519MLKEM768 preferred)"
    } else {
        "http"
    };
    tracing::info!(addr = %config.server.bind, scheme, "listening");
    runtime.block_on(lutshark_web::serve(&config, state, shutdown_signal()))?;
    Ok(())
}

/// Resolves on Ctrl-C or SIGTERM. Handling SIGTERM matters in containers,
/// where the server runs as PID 1 and the default action is ignored.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
    tracing::info!("shutting down");
}
