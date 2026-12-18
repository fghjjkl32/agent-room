//! The Claude login token the runner uses for built-in Claude runs (`agent-room claude-token`,
//! and the desktop app).

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

/// Saves `token` to `<home>/claude-token` (mode 0600, written atomically). Rejects an empty
/// token or one containing whitespace.
pub fn save_claude_token(home: &Path, token: &str) -> Result<PathBuf> {
    if token.is_empty() || token.contains(char::is_whitespace) {
        bail!("토큰이 비어 있거나 형식이 올바르지 않습니다.");
    }
    std::fs::create_dir_all(home)?;
    let path = home.join(runner::CLAUDE_TOKEN_FILE);
    let tmp = home.join(format!("{}.tmp", runner::CLAUDE_TOKEN_FILE));
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(&tmp)?, format!("{token}\n").as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// True when a non-empty Claude run token is saved under `home` (what the runner would use).
pub fn claude_token_saved(home: &Path) -> bool {
    std::fs::read_to_string(home.join(runner::CLAUDE_TOKEN_FILE)).is_ok_and(|t| !t.trim().is_empty())
}
