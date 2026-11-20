// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! TLS setup.
//!
//! rustls with the aws-lc-rs crypto provider only. Key exchange prefers
//! the hybrid post-quantum group X25519MLKEM768 (ML-KEM-768 combined with
//! X25519, so the connection stays at least as strong as classic X25519
//! even if ML-KEM were broken), then X25519, P-256 and P-384 for clients
//! without post-quantum support. TLS 1.3 only unless `allow_tls12` is set.

use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, SupportedProtocolVersion};
use thiserror::Error;

use crate::config::TlsConfig;

/// TLS setup failure.
#[derive(Debug, Error)]
pub enum TlsError {
    /// The certificate file cannot be read or contains no certificate.
    #[error("cannot load certificate chain from {path}: {reason}")]
    Certificate {
        /// File name.
        path: String,
        /// What went wrong.
        reason: String,
    },
    /// The key file cannot be read or contains no private key. The key
    /// material itself is never part of the message.
    #[error("cannot load private key from {path}: {reason}")]
    Key {
        /// File name.
        path: String,
        /// What went wrong.
        reason: String,
    },
    /// rustls rejected the configuration (for example key and certificate
    /// do not match).
    #[error("invalid TLS configuration: {0}")]
    Rustls(#[from] rustls::Error),
}

/// The crypto provider: aws-lc-rs with post-quantum hybrid key exchange
/// first.
#[must_use]
pub fn provider() -> CryptoProvider {
    let mut p = aws_lc_rs::default_provider();
    p.kx_groups = vec![
        kx_group::X25519MLKEM768,
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
    ];
    p
}

/// Builds the rustls server configuration from PEM files.
///
/// # Errors
///
/// [`TlsError`] if a file cannot be read or parsed, or rustls rejects the
/// certificate/key pair.
pub fn server_config(cfg: &TlsConfig) -> Result<Arc<ServerConfig>, TlsError> {
    let cert_path = cfg.cert.display().to_string();
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(&cfg.cert)
        .and_then(Iterator::collect)
        .map_err(|e| TlsError::Certificate {
            path: cert_path.clone(),
            reason: e.to_string(),
        })?;
    if certs.is_empty() {
        return Err(TlsError::Certificate {
            path: cert_path,
            reason: "no certificate found".to_owned(),
        });
    }
    let key = PrivateKeyDer::from_pem_file(&cfg.key).map_err(|e| TlsError::Key {
        path: cfg.key.display().to_string(),
        reason: e.to_string(),
    })?;
    build(certs, key, cfg.allow_tls12)
}

/// Builds the rustls server configuration from parsed certificates.
///
/// # Errors
///
/// [`TlsError::Rustls`] if rustls rejects the certificate/key pair.
pub fn build(
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    allow_tls12: bool,
) -> Result<Arc<ServerConfig>, TlsError> {
    let versions: &[&SupportedProtocolVersion] = if allow_tls12 {
        &[&rustls::version::TLS13, &rustls::version::TLS12]
    } else {
        &[&rustls::version::TLS13]
    };
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(versions)?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_quantum_group_is_preferred() {
        let p = provider();
        assert_eq!(p.kx_groups[0].name(), rustls::NamedGroup::X25519MLKEM768);
        assert!(
            p.kx_groups
                .iter()
                .any(|g| g.name() == rustls::NamedGroup::X25519)
        );
    }

    #[test]
    fn missing_files_are_reported_without_contents() {
        let cfg = TlsConfig {
            cert: "/nonexistent/cert.pem".into(),
            key: "/nonexistent/key.pem".into(),
            allow_tls12: false,
        };
        let e = server_config(&cfg).unwrap_err().to_string();
        assert!(e.contains("/nonexistent/cert.pem"));
    }
}
