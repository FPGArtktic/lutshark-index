// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Running the server over HTTP or HTTPS.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, header};
use axum::middleware;
use axum::response::Response;
use axum_server::tls_rustls::RustlsConfig;
use rustls::ServerConfig;
use thiserror::Error;

use crate::tls::{self, TlsError};
use crate::{AppState, Config, router};

/// How long open connections may finish after a shutdown signal.
const GRACE: Duration = Duration::from_secs(10);

/// Failure to start or run the server.
#[derive(Debug, Error)]
pub enum ServeError {
    /// Binding or serving failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: &'static str,
        /// Underlying error.
        source: std::io::Error,
    },
    /// The TLS configuration is not usable.
    #[error(transparent)]
    Tls(#[from] TlsError),
}

fn io(context: &'static str) -> impl FnOnce(std::io::Error) -> ServeError {
    move |source| ServeError::Io { context, source }
}

/// Binds `config.server.bind` and serves until `shutdown` resolves.
///
/// # Errors
///
/// [`ServeError`] if the TLS files are unusable, the address cannot be
/// bound, or serving fails.
pub async fn serve(
    config: &Config,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    // Load TLS material before binding, so a bad certificate fails fast.
    let tls = config
        .server
        .tls
        .as_ref()
        .map(tls::server_config)
        .transpose()?;
    let listener = std::net::TcpListener::bind(config.server.bind).map_err(io("binding"))?;
    serve_on(listener, tls, state, shutdown).await
}

async fn hsts(mut res: Response) -> Response {
    res.headers_mut().insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=31536000"),
    );
    res
}

/// Serves on an already bound listener, over HTTPS if `tls` is given.
///
/// # Errors
///
/// [`ServeError::Io`] if the listener cannot be used or serving fails.
pub async fn serve_on(
    listener: std::net::TcpListener,
    tls: Option<Arc<ServerConfig>>,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    listener
        .set_nonblocking(true)
        .map_err(io("configuring listener"))?;
    let app = router(state);
    match tls {
        None => {
            let listener =
                tokio::net::TcpListener::from_std(listener).map_err(io("configuring listener"))?;
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown)
            .await
            .map_err(io("serving HTTP"))
        }
        Some(cfg) => {
            let app = app.layer(middleware::map_response(hsts));
            let handle = axum_server::Handle::new();
            let trigger = handle.clone();
            tokio::spawn(async move {
                shutdown.await;
                trigger.graceful_shutdown(Some(GRACE));
            });
            axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(cfg))
                .map_err(io("configuring listener"))?
                .handle(handle)
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await
                .map_err(io("serving HTTPS"))
        }
    }
}
