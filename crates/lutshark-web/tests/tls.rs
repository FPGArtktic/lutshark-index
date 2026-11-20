// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! End-to-end HTTPS: a real listener, a rustls client, and checks on the
//! negotiated protocol and key exchange group.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::Arc;

use lutshark_store::MemoryStore;
use lutshark_web::{AppState, Config, serve_on, tls};
use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair};
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{ClientConfig, NamedGroup, ProtocolVersion, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;

struct Pki {
    ca: CertificateDer<'static>,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

fn pki() -> Pki {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let leaf_key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .signed_by(&leaf_key, &ca, &ca_key)
        .unwrap();
    Pki {
        ca: ca.der().clone(),
        chain: vec![leaf.der().clone()],
        key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
    }
}

fn start(allow_tls12: bool) -> (SocketAddr, CertificateDer<'static>, oneshot::Sender<()>) {
    let pki = pki();
    let server_cfg = tls::build(pki.chain, pki.key, allow_tls12).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = AppState::new(&Config::default(), Arc::new(MemoryStore::new())).unwrap();
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        serve_on(listener, Some(server_cfg), state, async {
            let _ = rx.await;
        })
        .await
        .unwrap();
    });
    (addr, pki.ca, tx)
}

fn client(
    ca: &CertificateDer<'static>,
    groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
    tls12_only: bool,
) -> TlsConnector {
    let mut roots = RootCertStore::empty();
    roots.add(ca.clone()).unwrap();
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = groups;
    let versions: &[&rustls::SupportedProtocolVersion] = if tls12_only {
        &[&rustls::version::TLS12]
    } else {
        &[&rustls::version::TLS13]
    };
    let cfg = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(versions)
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(cfg))
}

async fn get_healthz(
    connector: &TlsConnector,
    addr: SocketAddr,
) -> std::io::Result<(Option<NamedGroup>, Option<ProtocolVersion>, String)> {
    let tcp = TcpStream::connect(addr).await?;
    let name = ServerName::try_from("localhost").unwrap();
    let mut tls = connector.connect(name, tcp).await?;
    let (_, conn) = tls.get_ref();
    let group = conn
        .negotiated_key_exchange_group()
        .map(rustls::crypto::SupportedKxGroup::name);
    let version = conn.protocol_version();
    tls.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await?;
    let mut response = String::new();
    tls.read_to_string(&mut response).await?;
    Ok((group, version, response))
}

#[tokio::test]
async fn https_negotiates_post_quantum_hybrid_key_exchange() {
    let (addr, ca, stop) = start(false);
    let connector = client(&ca, vec![kx_group::X25519MLKEM768, kx_group::X25519], false);
    let (group, version, response) = get_healthz(&connector, addr).await.unwrap();
    assert_eq!(group, Some(NamedGroup::X25519MLKEM768));
    assert_eq!(version, Some(ProtocolVersion::TLSv1_3));
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("strict-transport-security: max-age=31536000"));
    assert!(response.ends_with("ok"));
    let _ = stop.send(());
}

#[tokio::test]
async fn classic_clients_still_connect() {
    let (addr, ca, stop) = start(false);
    let connector = client(&ca, vec![kx_group::X25519], false);
    let (group, _, response) = get_healthz(&connector, addr).await.unwrap();
    assert_eq!(group, Some(NamedGroup::X25519));
    assert!(response.ends_with("ok"));
    let _ = stop.send(());
}

#[tokio::test]
async fn tls12_is_refused_by_default() {
    let (addr, ca, stop) = start(false);
    let connector = client(&ca, vec![kx_group::X25519], true);
    assert!(get_healthz(&connector, addr).await.is_err());
    let _ = stop.send(());
}

#[tokio::test]
async fn tls12_can_be_allowed() {
    let (addr, ca, stop) = start(true);
    let connector = client(&ca, vec![kx_group::X25519], true);
    let (_, version, response) = get_healthz(&connector, addr).await.unwrap();
    assert_eq!(version, Some(ProtocolVersion::TLSv1_2));
    assert!(response.ends_with("ok"));
    let _ = stop.send(());
}
