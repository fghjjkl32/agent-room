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

pub fn pinned_client(fingerprint: [u8; 32]) -> reqwest::Client {
    let provider = host::tls::ring_provider();
    let cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { expected: fingerprint, provider }))
        .with_no_client_auth();
    reqwest::Client::builder().use_preconfigured_tls(cfg).build().unwrap()
}

pub async fn start(dir: &std::path::Path) -> HostHandle {
    start_host(HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into()))
        .await
        .unwrap()
}

pub fn url(h: &HostHandle, path: &str) -> String {
    format!("https://{}{}", h.addr, path)
}
