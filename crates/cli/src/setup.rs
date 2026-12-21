//! First-time setup helpers (`agent-room setup`, `status`, `claude-login`, and the desktop app's
//! 설정 상태): registering the local MCP with Claude Code, making the Claude run token with
//! `claude setup-token` without the user copying it by hand, and reporting what is still missing.
//!
//! Tokens are never printed: callers get only "saved" / "registered" answers.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The MCP server name Agent Room registers in Claude Code.
pub const MCP_NAME: &str = "agent-room";

/// The local MCP address for `port`.
pub fn mcp_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Removes terminal escape sequences (CSI `ESC [ … letter`, OSC `ESC ] … BEL|ESC \`, and
/// two-byte `ESC x`) and carriage returns, so a recorded terminal session reads as plain text.
pub fn strip_terminal_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => {
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && it.peek() == Some(&'\\')) {
                            if c == '\u{1b}' {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' | '\u{8}' | '\u{4}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Finds the Claude token (`sk-ant-…`) in text such as the output of `claude setup-token` or a
/// pasted message. The last one wins (a re-drawn screen may show it more than once).
pub fn extract_claude_token(text: &str) -> Option<String> {
    let clean = strip_terminal_codes(text);
    let is_tok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let mut found = None;
    let mut rest = clean.as_str();
    while let Some(i) = rest.find("sk-ant-") {
        let tail = &rest[i..];
        let end = tail.find(|c: char| !is_tok(c)).unwrap_or(tail.len());
        if end >= 20 {
            found = Some(tail[..end].to_string());
        }
        rest = &tail[end.max(1)..];
    }
    found
}

/// The token in pasted text: an `sk-ant-…` value anywhere in it, or else the whole text when it
/// is one word (other token formats).
pub fn parse_pasted_token(text: &str) -> Option<String> {
    if let Some(t) = extract_claude_token(text) {
        return Some(t);
    }
    let t = text.trim();
    (!t.is_empty() && !t.contains(char::is_whitespace)).then(|| t.to_string())
}

/// Where Claude Code keeps its user settings, MCP servers included (`$CLAUDE_CONFIG_DIR/.claude.json`
/// when that is set, else `~/.claude.json`).
pub fn claude_config_path(user_home: &Path) -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d).join(".claude.json"),
        None => user_home.join(".claude.json"),
    }
}

/// Whether Claude Code can reach this PC's Agent Room MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpRegistration {
    /// Registered for every folder (user scope) with the current address and token.
    Registered,
    /// An `agent-room` entry exists but with another address or token, or only in one folder.
    Outdated,
    /// No `agent-room` entry.
    Missing,
}

impl McpRegistration {
    /// The wire name the desktop app uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Outdated => "outdated",
            Self::Missing => "missing",
        }
    }
}

/// Reads Claude Code's settings file and checks the `agent-room` MCP entry against `url` and the
/// bearer `token`. A missing or unreadable file counts as not registered.
pub fn claude_mcp_registration(claude_json: &Path, url: &str, token: &str) -> McpRegistration {
    let Ok(text) = std::fs::read_to_string(claude_json) else { return McpRegistration::Missing };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return McpRegistration::Missing };
    let matches = |e: &serde_json::Value| {
        e.get("url").and_then(|u| u.as_str()) == Some(url)
            && e.get("headers").and_then(|h| h.get("Authorization")).and_then(|a| a.as_str()) == Some(&format!("Bearer {token}"))
    };
    if let Some(e) = v.get("mcpServers").and_then(|m| m.get(MCP_NAME)) {
        return if matches(e) { McpRegistration::Registered } else { McpRegistration::Outdated };
    }
    let in_a_folder = v.get("projects").and_then(|p| p.as_object()).is_some_and(|p| p.values().any(|proj| proj.get("mcpServers").and_then(|m| m.get(MCP_NAME)).is_some()));
    if in_a_folder {
        McpRegistration::Outdated
    } else {
        McpRegistration::Missing
    }
}

fn run_quiet(cmd: &mut Command) -> Result<std::process::Output> {
    Ok(cmd.stdin(Stdio::null()).output()?)
}

/// Registers the local MCP in Claude Code for every folder (`claude mcp add -s user`), replacing
/// an older `agent-room` entry. The token goes on `claude`'s command line only (Claude Code
/// refuses JSON on stdin inside a Claude Code session); nothing is printed.
pub fn register_claude_mcp(claude: &Path, url: &str, token: &str) -> Result<()> {
    // An existing entry (another token or address) blocks `add`; the remove may find nothing.
    for scope in ["user", "local"] {
        let _ = run_quiet(Command::new(claude).args(["mcp", "remove", MCP_NAME, "-s", scope]));
    }
    let out = run_quiet(Command::new(claude).args(["mcp", "add", "--transport", "http", "-s", "user", MCP_NAME, url, "--header"]).arg(format!("Authorization: Bearer {token}")))
        .with_context(|| format!("{} 을 실행하지 못했습니다", claude.display()))?;
    if !out.status.success() {
        // `claude` redacts the header in its own output, but keep only the first line anyway.
        let why = String::from_utf8_lossy(&out.stderr).lines().chain(String::from_utf8_lossy(&out.stdout).lines()).next().unwrap_or("").replace(token, "(토큰)");
        bail!("Claude Code 에 MCP 를 등록하지 못했습니다: {why}");
    }
    Ok(())
}

/// Runs `claude setup-token` on this terminal and saves the token it prints, so nobody has to
/// copy it. The session is recorded with `script` into a private temporary file that is deleted
/// right after; the window is made very wide so the token is not wrapped.
pub fn claude_login(claude: &Path, home: &Path) -> Result<PathBuf> {
    let dir = private_temp_dir()?;
    let rec = dir.join("setup-token.txt");
    let status = Command::new("/usr/bin/script")
        .arg("-q")
        .arg(&rec)
        .args(["/bin/sh", "-c", r#"stty cols 1000 2>/dev/null; exec "$0" setup-token"#])
        .arg(claude)
        .status()
        .context("claude setup-token 을 실행하지 못했습니다");
    let text = std::fs::read(&rec).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    let status = status?;
    match extract_claude_token(&text) {
        Some(t) => crate::save_claude_token(home, &t),
        None if status.success() => bail!("claude setup-token 의 출력에서 토큰을 찾지 못했습니다. 화면에 나온 토큰을 복사한 뒤 `agent-room claude-token --from-clipboard` 를 실행해 주세요."),
        None => bail!("claude setup-token 이 끝나지 않았습니다 (로그인을 취소했거나 실패했습니다). 다시 실행해 주세요."),
    }
}

/// A new 0700 folder under the system temporary folder (per user on macOS).
fn private_temp_dir() -> Result<PathBuf> {
    let base = std::env::temp_dir();
    for n in 0..100u32 {
        let dir = base.join(format!("agent-room-login-{}-{n}", std::process::id()));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        match b.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).context("임시 폴더를 만들지 못했습니다"),
        }
    }
    bail!("임시 폴더를 만들지 못했습니다")
}

/// Single-quotes `s` for `sh`.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Opens a new Terminal window that runs `agent-room claude-login --here` (for callers without a
/// terminal of their own, such as Claude Code or the desktop app). Uses a one-shot `.command`
/// file that deletes itself, so no Automation permission is needed.
pub fn open_login_terminal(cli: &Path, home: &Path) -> Result<()> {
    std::fs::create_dir_all(home)?;
    let file = home.join("claude-login.command");
    let script = format!(
        "#!/bin/sh\nrm -f \"$0\"\nclear\n{} --home {} claude-login --here\necho\necho '이 창은 닫아도 됩니다.'\n",
        sh_quote(&cli.display().to_string()),
        sh_quote(&home.display().to_string())
    );
    let _ = std::fs::remove_file(&file);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o700);
    std::io::Write::write_all(&mut opts.open(&file)?, script.as_bytes())?;
    let st = Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&file).stdin(Stdio::null()).status().context("터미널을 열지 못했습니다")?;
    if !st.success() {
        let _ = std::fs::remove_file(&file);
        bail!("터미널을 열지 못했습니다");
    }
    Ok(())
}

/// What is set up on this PC (shown by `agent-room status` and the desktop app).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupState {
    /// A Claude run token is saved.
    pub token_saved: bool,
    /// The MCP entry in Claude Code.
    pub mcp: McpRegistration,
    /// Where `claude` resolves, if anywhere.
    pub claude: Option<PathBuf>,
}

/// Checks the token file, Claude Code's settings and the `claude` command.
pub fn setup_state(home: &Path, user_home: &Path, port: u16) -> Result<SetupState> {
    let token = mcp::load_or_create_mcp_token(home).context("로컬 MCP 토큰을 만들지 못했습니다")?;
    Ok(SetupState {
        token_saved: crate::claude_token_saved(home),
        mcp: claude_mcp_registration(&claude_config_path(user_home), &mcp_url(port), &token),
        claude: runner::resolve_ai_command("claude"),
    })
}

/// The Korean lines `agent-room status` prints.
pub fn setup_state_text(s: &SetupState) -> String {
    let mcp = match s.mcp {
        McpRegistration::Registered => "등록됨",
        McpRegistration::Outdated => "다시 등록 필요 (주소나 토큰이 바뀌었거나 한 폴더에만 등록됨)",
        McpRegistration::Missing => "등록되지 않음",
    };
    let claude = match &s.claude {
        Some(p) => format!("찾음 ({})", p.display()),
        None => "찾지 못함 (Claude Code 를 먼저 설치해 주세요)".into(),
    };
    format!(
        "Claude 실행 토큰: {}\nClaude Code MCP 등록: {mcp}\nclaude 명령: {claude}\n",
        if s.token_saved { "저장됨" } else { "저장되지 않음" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOK: &str = "sk-ant-oat01-AbC_d-1234567890abcdefXYZ";

    #[test]
    fn extracts_token_from_recorded_terminal_output() {
        let rec = format!("\u{4}\u{8}\u{8}\u{1b}[?25l\u{1b}]0;claude\u{7}\u{1b}[32mYour OAuth token (valid for 1 year):\u{1b}[0m\r\r\n\r\n{TOK}\r\r\n\r\nStore this token securely.\r\n");
        assert_eq!(extract_claude_token(&rec).as_deref(), Some(TOK));
    }

    #[test]
    fn last_full_token_wins_and_short_fragments_are_ignored() {
        let text = format!("sk-ant-x\nold: sk-ant-oat01-old0000000000000000\nnew: {TOK}.");
        assert_eq!(extract_claude_token(&text).as_deref(), Some(TOK));
        assert_eq!(extract_claude_token("no token here"), None);
    }

    #[test]
    fn pasted_token_accepts_one_word_or_embedded_token() {
        assert_eq!(parse_pasted_token(&format!("  {TOK}\n")).as_deref(), Some(TOK));
        assert_eq!(parse_pasted_token(&format!("토큰은 {TOK} 입니다")).as_deref(), Some(TOK));
        assert_eq!(parse_pasted_token("other-format-token").as_deref(), Some("other-format-token"));
        assert_eq!(parse_pasted_token("two words"), None);
        assert_eq!(parse_pasted_token("  \n"), None);
    }

    #[test]
    fn mcp_registration_reads_user_and_folder_entries() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(".claude.json");
        let url = "http://127.0.0.1:7421/mcp";
        assert_eq!(claude_mcp_registration(&f, url, "t1"), McpRegistration::Missing);
        std::fs::write(&f, r#"{"mcpServers":{"other":{}}}"#).unwrap();
        assert_eq!(claude_mcp_registration(&f, url, "t1"), McpRegistration::Missing);
        std::fs::write(&f, r#"{"mcpServers":{"agent-room":{"type":"http","url":"http://127.0.0.1:7421/mcp","headers":{"Authorization":"Bearer t1"}}}}"#).unwrap();
        assert_eq!(claude_mcp_registration(&f, url, "t1"), McpRegistration::Registered);
        assert_eq!(claude_mcp_registration(&f, url, "t2"), McpRegistration::Outdated);
        assert_eq!(claude_mcp_registration(&f, "http://127.0.0.1:9/mcp", "t1"), McpRegistration::Outdated);
        std::fs::write(&f, r#"{"projects":{"/x":{"mcpServers":{"agent-room":{}}}}}"#).unwrap();
        assert_eq!(claude_mcp_registration(&f, url, "t1"), McpRegistration::Outdated);
        std::fs::write(&f, "not json").unwrap();
        assert_eq!(claude_mcp_registration(&f, url, "t1"), McpRegistration::Missing);
    }

    #[test]
    fn sh_quote_escapes_single_quotes() {
        assert_eq!(sh_quote("/Applications/Agent Room.app"), "'/Applications/Agent Room.app'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }
}
