//! Test helpers: a reqwest client that trusts exactly one certificate fingerprint.
#![allow(dead_code)]

use host::{start_host, HostConfig, HostHandle};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier};
use rustls::SignatureScheme;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Debug)]
struct PinVerifier {
    expected: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let got: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if got == self.expected {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("fingerprint mismatch".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

pub fn pinned_tls_config(fingerprint: [u8; 32]) -> ClientConfig {
    let provider = host::tls::ring_provider();
    ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { expected: fingerprint, provider }))
        .with_no_client_auth()
}

pub fn pinned_client(fingerprint: [u8; 32]) -> reqwest::Client {
    reqwest::Client::builder().use_preconfigured_tls(pinned_tls_config(fingerprint)).build().unwrap()
}

pub type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens `GET /v1/events` over TLS (fingerprint-pinned) with the member's bearer token.
pub async fn ws_connect(h: &HostHandle, token: &str) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = format!("wss://{}/v1/events", h.addr).into_client_request().unwrap();
    req.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
    let connector = tokio_tungstenite::Connector::Rustls(Arc::new(pinned_tls_config(h.fingerprint)));
    let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector)).await?;
    Ok(ws)
}

/// Joins with a fresh invite, approves, and returns (member id, bearer token).
pub async fn join_member(h: &HostHandle, c: &reqwest::Client, name: &str) -> (proto::MemberId, String) {
    let inv = h.create_invite();
    let body: serde_json::Value = c
        .post(url(h, "/v1/join"))
        .json(&serde_json::json!({"secret": inv.secret, "member_name": name}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = proto::MemberId(body["member_id"].as_str().unwrap().to_string());
    h.approve(&id).unwrap();
    let st: serde_json::Value = c
        .get(url(h, &format!("/v1/join/{id}?poll_token={}", body["poll_token"].as_str().unwrap())))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (id, st["token"].as_str().unwrap().to_string())
}

pub async fn start(dir: &std::path::Path) -> HostHandle {
    start_host(HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into()))
        .await
        .unwrap()
}

pub fn url(h: &HostHandle, path: &str) -> String {
    format!("https://{}{}", h.addr, path)
}
