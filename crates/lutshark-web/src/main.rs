// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The `lutshark` command: `serve`, `check-config` and `hash-password`.

use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use lutshark_auth::{AuthError, check_password_policy, hash_password};
use lutshark_store::MemoryStore;
use lutshark_web::{AppState, Config, ConfigError};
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
    /// Read a password from the first line of stdin and print its Argon2id
    /// hash for `[[auth.users]] password_hash`.
    HashPassword,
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
    #[error("empty password")]
    EmptyPassword,
}

fn io(context: &'static str) -> impl FnOnce(std::io::Error) -> CliError {
    move |source| CliError::Io { context, source }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Serve { config } => serve(&config),
        Command::CheckConfig { config } => check_config(&config),
        Command::HashPassword => hash_from_stdin(),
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
    // Building the state also validates every password hash.
    AppState::new(&config, Arc::new(MemoryStore::new()))?;
    for w in config.warnings() {
        eprintln!("warning: {w}");
    }
    println!(
        "configuration OK: bind={}, auth.mode={:?}, users={}",
        config.server.bind,
        config.auth.mode,
        config.auth.users.len()
    );
    Ok(())
}

fn hash_from_stdin() -> Result<(), CliError> {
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
    let hash = hash_password(password)?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{hash}").map_err(io("writing hash"))?;
    Ok(())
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
    let state = AppState::new(&config, Arc::new(MemoryStore::new()))?;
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
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(config.server.bind)
            .await
            .map_err(io("binding listen address"))?;
        tracing::info!(addr = %config.server.bind, "listening");
        let app = lutshark_web::router(state).into_make_service_with_connect_info::<SocketAddr>();
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .map_err(io("serving"))
    })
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
