//! Self-signed host certificate, persisted so the fingerprint survives restarts.

use anyhow::{Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

const CERT_FILE: &str = "cert.der";
const KEY_FILE: &str = "key.der";

/// Loads the certificate from `dir` (creating and persisting it on first run) and returns
/// the rustls server config plus the SHA-256 fingerprint of the DER certificate.
pub fn load_or_create_cert(dir: &Path) -> Result<(ServerConfig, [u8; 32])> {
    std::fs::create_dir_all(dir)?;
    let (cert_path, key_path) = (dir.join(CERT_FILE), dir.join(KEY_FILE));
    let (cert_der, key_der) = if cert_path.exists() && key_path.exists() {
        (std::fs::read(&cert_path)?, std::fs::read(&key_path)?)
    } else {
        let key = rcgen::generate_simple_self_signed(vec!["agent-room".to_string()])?;
        let cert_der = key.cert.der().to_vec();
        let key_der = key.signing_key.serialize_der();
        write_private(&key_path, &key_der)?;
        std::fs::write(&cert_path, &cert_der)?;
        (cert_der, key_der)
    };
    let fingerprint: [u8; 32] = Sha256::digest(&cert_der).into();
    let provider = ring_provider();
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
        )
        .context("stored certificate and key do not match")?;
    Ok((config, fingerprint))
}

/// The ring provider. rustls deprecated `default_provider` because it lacks post-quantum
/// key exchange; classical TLS 1.3 is enough for a LAN-only, fingerprint-pinned channel.
#[allow(deprecated)]
pub fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(bytes)?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_persists_in_dir() {
        let dir = tempfile::tempdir().unwrap();
        let (_, a) = load_or_create_cert(dir.path()).unwrap();
        let (_, b) = load_or_create_cert(dir.path()).unwrap();
        assert_eq!(a, b);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(a, load_or_create_cert(other.path()).unwrap().1);
    }
}
