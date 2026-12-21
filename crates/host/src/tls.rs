//! Self-signed host certificate, persisted so the fingerprint survives restarts.

use anyhow::{anyhow, bail, Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

const CERT_FILE: &str = "cert.der";
const KEY_FILE: &str = "key.der";

/// Loads the certificate from `dir` (creating and persisting it on first run) and returns
/// the rustls server config plus the SHA-256 fingerprint of the DER certificate.
///
/// A stored certificate is never silently replaced: a new one has a new fingerprint, which breaks
/// every invite and every member's saved room. If the stored files are missing half of the pair
/// or cannot be read, this fails with a Korean explanation of how to reset on purpose.
pub fn load_or_create_cert(dir: &Path) -> Result<(ServerConfig, [u8; 32])> {
    std::fs::create_dir_all(dir)?;
    let (cert_path, key_path) = (dir.join(CERT_FILE), dir.join(KEY_FILE));
    let (cert_der, key_der) = match (cert_path.exists(), key_path.exists()) {
        (true, true) => (
            std::fs::read(&cert_path).with_context(|| format!("방 인증서를 읽지 못했습니다: {}", cert_path.display()))?,
            std::fs::read(&key_path).with_context(|| format!("방 인증서 키를 읽지 못했습니다: {}", key_path.display()))?,
        ),
        (false, false) => {
            let key = rcgen::generate_simple_self_signed(vec!["agent-room".to_string()])?;
            let cert_der = key.cert.der().to_vec();
            let key_der = key.signing_key.serialize_der();
            write_private(&key_path, &key_der)?;
            std::fs::write(&cert_path, &cert_der)?;
            (cert_der, key_der)
        }
        (has_cert, _) => {
            let missing = if has_cert { &key_path } else { &cert_path };
            bail!("{}", broken_cert_message(dir, &format!("{} 파일이 없습니다", missing.display())));
        }
    };
    let fingerprint: [u8; 32] = Sha256::digest(&cert_der).into();
    let provider = ring_provider();
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(cert_der)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)))
        .map_err(|e| anyhow!("{}", broken_cert_message(dir, &format!("인증서나 키를 읽을 수 없습니다 ({e})"))))?;
    Ok((config, fingerprint))
}

fn broken_cert_message(dir: &Path, why: &str) -> String {
    format!(
        "저장된 방 인증서를 쓸 수 없습니다: {why}.\n\
         새 인증서를 자동으로 만들지 않았습니다. 새 인증서는 지문이 달라서 지금까지 나눠 준 초대 코드를 쓸 수 없게 되고 \
         참여한 모든 PC의 연결이 끊어지기 때문입니다.\n\
         백업이 있으면 {dir}/{CERT_FILE}, {dir}/{KEY_FILE} 두 파일을 되돌려 주세요. \
         처음부터 다시 시작하려면 두 파일을 모두 지우고 방을 다시 연 뒤, 모든 참여자에게 새 초대 코드를 보내 다시 참여하게 해 주세요.",
        dir = dir.display()
    )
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

    #[test]
    fn broken_or_half_missing_cert_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        load_or_create_cert(dir.path()).unwrap();
        let cert = dir.path().join(CERT_FILE);

        // Unreadable certificate: refuse, keep the file as it is.
        std::fs::write(&cert, b"garbage").unwrap();
        let err = load_or_create_cert(dir.path()).map(|_| ()).expect_err("must fail").to_string();
        assert!(err.contains("새 인증서를 자동으로 만들지 않았습니다") && err.contains("두 파일을 모두 지우고"), "{err}");
        assert_eq!(std::fs::read(&cert).unwrap(), b"garbage");

        // Key gone: refuse too, and do not write a new pair.
        std::fs::remove_file(&cert).unwrap();
        let err = load_or_create_cert(dir.path()).map(|_| ()).expect_err("must fail").to_string();
        assert!(err.contains("cert.der 파일이 없습니다"), "{err}");
        assert!(!cert.exists());

        // Both gone: a deliberate reset makes a new pair.
        std::fs::remove_file(dir.path().join(KEY_FILE)).unwrap();
        load_or_create_cert(dir.path()).unwrap();
    }
}
