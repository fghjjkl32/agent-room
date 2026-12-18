//! Files that must not leave this PC in a pull request (spec §12.1): secret-looking file names
//! (`.env`, keys, credentials) and contents holding token shapes or a private key.

use regex::Regex;
use std::sync::OnceLock;

/// Contents beyond this many bytes are not scanned (the name check still applies).
pub const SCAN_MAX_BYTES: usize = 1024 * 1024;

/// Templates that are meant to be committed; their contents are still scanned.
const ENV_TEMPLATES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];

/// Why a file name looks like a secret, or `None`. Matched on the last path component,
/// ignoring case.
pub fn name_reason(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ends = |ext: &str| name.ends_with(ext);
    if name == ".env" || (name.starts_with(".env.") && !ENV_TEMPLATES.contains(&name.as_str())) {
        return Some("환경 변수 파일(.env)");
    }
    if ends(".pem") || ends(".key") || ends(".p12") || ends(".pfx") || ends(".keystore") {
        return Some("키·인증서 파일");
    }
    if name.starts_with("id_rsa") || name.starts_with("id_ed25519") {
        return Some("SSH 키 파일");
    }
    if name == ".npmrc" || name == ".pypirc" {
        return Some("패키지 저장소 인증 파일");
    }
    if name.starts_with("credentials") {
        return Some("인증 정보 파일(credentials)");
    }
    if name.contains("secret") {
        return Some("이름에 secret 이 들어간 파일");
    }
    None
}

fn private_key() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY( BLOCK)?-----").expect("valid pattern"))
}

/// Why the contents look like they hold a secret, or `None`.
pub fn content_reason(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(SCAN_MAX_BYTES)]);
    let mut kinds: Vec<&str> = Vec::new();
    if private_key().is_match(&text) {
        kinds.push("개인 키");
    }
    for k in crate::worklog::secret_kinds(&text) {
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    }
    (!kinds.is_empty()).then(|| format!("내용에 {} 로 보이는 값이 있음", kinds.join(", ")))
}

/// [`content_reason`] over all of `bytes`, not only the first [`SCAN_MAX_BYTES`]: scanned in
/// chunks cut at line ends (a token never spans lines), so added lines beyond the first megabyte
/// are checked too.
pub fn content_reason_all(bytes: &[u8]) -> Option<String> {
    let mut kinds: Vec<String> = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let mut end = rest.len().min(SCAN_MAX_BYTES);
        if end < rest.len() {
            // Cut after the last newline in the chunk (or at the limit for a single huge line).
            if let Some(nl) = rest[..end].iter().rposition(|b| *b == b'\n') {
                end = nl + 1;
            }
        }
        if let Some(r) = content_reason(&rest[..end]) {
            if !kinds.contains(&r) {
                kinds.push(r);
            }
        }
        rest = &rest[end..];
    }
    (!kinds.is_empty()).then(|| kinds.join("; "))
}

/// Why a file (by name, then by contents) must not be pushed, or `None`.
pub fn reason(path: &str, contents: Option<&[u8]>) -> Option<String> {
    if let Some(r) = name_reason(path) {
        return Some(r.to_string());
    }
    contents.and_then(content_reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_names() {
        for p in [".env", "app/.env.local", "certs/server.PEM", "a.key", "x.p12", "x.pfx", "id_rsa", ".ssh/id_ed25519.pub", "release.keystore", ".npmrc", ".pypirc", "credentials.json", "aws/credentials", "my_Secret_config.yml"] {
            assert!(name_reason(p).is_some(), "{p}");
        }
        for p in ["README.md", "src/env.rs", ".env.example", "keys.txt", "src/monkey.rs", "docs/credential-flow.md"] {
            assert_eq!(name_reason(p), None, "{p}");
        }
    }

    #[test]
    fn secret_contents() {
        let r = content_reason(b"token = ghp_0123456789abcdefghijABCDEFGHIJ012345\n").unwrap();
        assert!(r.contains("GitHub 토큰") && !r.contains("ghp_"), "{r}");
        assert!(content_reason(b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n").unwrap().contains("개인 키"));
        assert!(content_reason(b"url = https://bob:hunter2@example.com/x\n").is_some());
        // Not secrets: a certificate, a plain URL with a user name, ordinary code.
        assert_eq!(content_reason(b"-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----\n"), None);
        assert_eq!(content_reason(b"see https://git@example.com/x and fn main() {}\n"), None);
        assert!(reason(".env.example", Some(b"KEY=sk-abcdefghijklmnopqrstuvwxyz")).is_some(), "templates are still scanned");
        assert_eq!(reason(".env.example", Some(b"KEY=\n")), None);
    }

    #[test]
    fn tokens_after_the_first_megabyte_are_found() {
        let mut big = "let x = 1;\n".repeat(SCAN_MAX_BYTES / 10);
        assert_eq!(content_reason_all(big.as_bytes()), None);
        big.push_str("token = ghp_0123456789abcdefghijABCDEFGHIJ012345\n");
        assert!(big.len() > SCAN_MAX_BYTES);
        assert_eq!(content_reason(big.as_bytes()), None, "the single-chunk scan stops at 1 MB");
        assert!(content_reason_all(big.as_bytes()).unwrap().contains("GitHub 토큰"));
    }
}
