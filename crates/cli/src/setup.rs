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
        // The longest run wins (the last on a tie): a redraw can repeat a cut-off copy.
        if end >= 20 && found.as_ref().is_none_or(|f: &String| end >= f.len()) {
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

/// An AI tool Agent Room connects to. Claude Code and Codex can also receive work as a runner;
/// Gemini CLI can only send requests (the runner does not run it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Gemini];

    /// The command and wire name (`claude`, `codex`, `gemini`).
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Gemini => "gemini",
        }
    }

    /// The product name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Gemini => "Gemini CLI",
        }
    }

    pub fn parse(s: &str) -> Result<Agent> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claudecode" => Ok(Agent::Claude),
            "codex" => Ok(Agent::Codex),
            "gemini" | "gemini-cli" => Ok(Agent::Gemini),
            other => bail!("알 수 없는 AI 도구입니다: '{other}'. claude, codex, gemini 중 하나를 적어 주세요."),
        }
    }

    /// Where this tool keeps its MCP servers (user level).
    pub fn config_path(self, user_home: &Path) -> PathBuf {
        match self {
            Agent::Claude => std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| user_home.to_path_buf()).join(".claude.json"),
            Agent::Codex => codex_home(user_home).join("config.toml"),
            Agent::Gemini => user_home.join(".gemini").join("settings.json"),
        }
    }
}

/// `$CODEX_HOME`, else `~/.codex` (the runner's rule).
pub fn codex_home(user_home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| user_home.join(".codex"))
}

/// Where Claude Code keeps its user settings, MCP servers included.
pub fn claude_config_path(user_home: &Path) -> PathBuf {
    Agent::Claude.config_path(user_home)
}

/// Whether a tool can reach this PC's Agent Room MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpRegistration {
    /// Registered for every folder with the current address and token.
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

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Checks a JSON settings file (Claude Code's `~/.claude.json`, Gemini's `settings.json`) for an
/// `agent-room` entry with `url` (Gemini may write `httpUrl`) and the bearer `token`. Claude
/// Code's per-folder entries (`projects.*.mcpServers`) count as outdated. Unreadable is missing.
pub fn json_mcp_registration(path: &Path, url: &str, token: &str) -> McpRegistration {
    let Ok(text) = std::fs::read_to_string(path) else { return McpRegistration::Missing };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return McpRegistration::Missing };
    let auth = bearer(token);
    let matches = |e: &serde_json::Value| {
        let u = e.get("url").or_else(|| e.get("httpUrl")).and_then(|u| u.as_str());
        u == Some(url) && e.get("headers").and_then(|h| h.get("Authorization")).and_then(|a| a.as_str()) == Some(auth.as_str())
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

/// Claude Code's registration (see [`json_mcp_registration`]).
pub fn claude_mcp_registration(claude_json: &Path, url: &str, token: &str) -> McpRegistration {
    json_mcp_registration(claude_json, url, token)
}

/// Checks Codex's `config.toml` for `[mcp_servers.agent-room]` with `url` and the bearer header.
pub fn codex_mcp_registration(config_toml: &Path, url: &str, token: &str) -> McpRegistration {
    let Ok(text) = std::fs::read_to_string(config_toml) else { return McpRegistration::Missing };
    let Ok(v) = text.parse::<toml::Table>() else { return McpRegistration::Missing };
    let Some(e) = v.get("mcp_servers").and_then(|m| m.get(MCP_NAME)) else { return McpRegistration::Missing };
    let ok = e.get("url").and_then(|u| u.as_str()) == Some(url) && e.get("http_headers").and_then(|h| h.get("Authorization")).and_then(|a| a.as_str()) == Some(bearer(token).as_str());
    if ok {
        McpRegistration::Registered
    } else {
        McpRegistration::Outdated
    }
}

/// `agent`'s registration of this PC's MCP.
pub fn mcp_registration(agent: Agent, user_home: &Path, url: &str, token: &str) -> McpRegistration {
    let path = agent.config_path(user_home);
    match agent {
        Agent::Codex => codex_mcp_registration(&path, url, token),
        Agent::Claude | Agent::Gemini => json_mcp_registration(&path, url, token),
    }
}

/// Whether a TOML header line opens the `agent-room` server table or one of its sub-tables.
fn is_agent_room_header(line: &str) -> bool {
    let name: String = line.trim().trim_start_matches('[').split(']').next().unwrap_or("").chars().filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'').collect();
    name == "mcp_servers.agent-room" || name.starts_with("mcp_servers.agent-room.")
}

/// `config.toml` text with the `agent-room` server replaced (or added) and everything else,
/// comments included, left as it was. Errors when the result would not be valid TOML or would
/// not hold the entry (an inline `mcp_servers = { … }`, for example), so the file is never broken.
pub fn upsert_codex_mcp(text: &str, url: &str, token: &str) -> Result<String> {
    let mut out = String::new();
    let mut skipping = false;
    // Comments and blank lines met while skipping: they may belong to the next table.
    let mut held = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with('[') {
            let was = skipping;
            skipping = is_agent_room_header(line);
            if was && !skipping {
                out.push_str(&held);
            }
            held.clear();
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        } else {
            let t = line.trim_start();
            if t.is_empty() || t.starts_with('#') {
                held.push_str(line);
                held.push('\n');
            } else {
                held.clear();
            }
        }
    }
    out.truncate(out.trim_end().len());
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    out.push_str(&format!("[mcp_servers.agent-room]\nurl = {}\n\n[mcp_servers.agent-room.http_headers]\nAuthorization = {}\n", q(url), q(&bearer(token))));
    let parsed = out.parse::<toml::Table>().map_err(|e| anyhow::anyhow!("Codex 설정(config.toml)을 고치면 형식이 깨지므로 고치지 않았습니다: {e}"))?;
    let got = parsed.get("mcp_servers").and_then(|m| m.get(MCP_NAME)).and_then(|e| e.get("url")).and_then(|u| u.as_str());
    if got != Some(url) {
        bail!("Codex 설정(config.toml)에 agent-room 을 넣지 못했습니다. 파일의 [mcp_servers] 부분을 확인해 주세요.");
    }
    Ok(out)
}

/// Registers the MCP in Codex by editing `config.toml` (`codex mcp add` takes a bearer token only
/// from an environment variable, which a Codex started elsewhere would not have). Keeps the old
/// file as `config.toml.bak` and the file's mode (0600 when new; unix only: on Windows both files
/// keep the owner-only ACL they inherit from the user's profile).
pub fn register_codex_mcp(config_toml: &Path, url: &str, token: &str) -> Result<()> {
    let old = match std::fs::read_to_string(config_toml) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("{} 을 읽지 못했습니다", config_toml.display())),
    };
    let text = upsert_codex_mcp(old.as_deref().unwrap_or(""), url, token)?;
    // A config.toml that is a link (dotfiles) stays a link: write where it points.
    let target = config_toml.canonicalize().unwrap_or_else(|_| config_toml.to_path_buf());
    let config_toml = target.as_path();
    let save = || -> std::io::Result<()> {
        if let Some(d) = config_toml.parent() {
            std::fs::create_dir_all(d)?;
        }
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(config_toml).map(|m| m.permissions().mode() & 0o600).unwrap_or(0o600) // the file now holds a token: never group/world readable
        };
        if let Some(old) = &old {
            let bak = config_toml.with_extension("toml.bak");
            std::fs::write(&bak, old)?;
            #[cfg(unix)]
            std::fs::set_permissions(&bak, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
        }
        let tmp = config_toml.with_extension("toml.agent-room-tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, mode);
        std::io::Write::write_all(&mut opts.open(&tmp)?, text.as_bytes())?;
        std::fs::rename(&tmp, config_toml)
    };
    save().with_context(|| format!("{} 을 저장하지 못했습니다", config_toml.display()))
}

fn run_quiet(cmd: &mut Command) -> Result<std::process::Output> {
    // No console window flashing up when the desktop app registers the MCP on Windows.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(cmd, 0x0800_0000); // CREATE_NO_WINDOW
    Ok(cmd.stdin(Stdio::null()).output()?)
}

/// First non-empty line of a failed command's output, with the token masked.
fn failure_line(out: &std::process::Output, token: &str) -> String {
    let (e, o) = (String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    e.lines().chain(o.lines()).find(|l| !l.trim().is_empty()).unwrap_or("").replace(token, "(토큰)")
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
        bail!("Claude Code 에 MCP 를 등록하지 못했습니다: {}", failure_line(&out, token));
    }
    Ok(())
}

/// Registers the local MCP in Gemini CLI for every folder (`gemini mcp add -s user`).
pub fn register_gemini_mcp(gemini: &Path, url: &str, token: &str) -> Result<()> {
    let _ = run_quiet(Command::new(gemini).args(["mcp", "remove", "-s", "user", MCP_NAME]));
    let out = run_quiet(Command::new(gemini).args(["mcp", "add", "-s", "user", "--transport", "http", "--header"]).arg(format!("Authorization: Bearer {token}")).args([MCP_NAME, url]))
        .with_context(|| format!("{} 을 실행하지 못했습니다", gemini.display()))?;
    if !out.status.success() {
        bail!("Gemini CLI 에 MCP 를 등록하지 못했습니다: {}", failure_line(&out, token));
    }
    Ok(())
}

/// Registers this PC's MCP in `agent` (`cmd` is where its command resolves).
pub fn register_mcp(agent: Agent, cmd: &Path, user_home: &Path, url: &str, token: &str) -> Result<()> {
    match agent {
        Agent::Claude => register_claude_mcp(cmd, url, token),
        Agent::Codex => register_codex_mcp(&agent.config_path(user_home), url, token),
        Agent::Gemini => register_gemini_mcp(cmd, url, token),
    }
}

/// Whether `agent` can take work as this PC's runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerReady {
    /// Claude: run token saved. Codex: logged in (or an API key in the environment).
    Ready,
    /// A login is missing (`agent-room login --agent …`).
    NeedsLogin,
    /// The runner does not run this tool (Gemini CLI): it can only send requests.
    NotSupported,
    /// This PC's OS has no sandbox the runner trusts (Windows): no tool takes work here, every
    /// tool can only send requests ([`runner::WINDOWS_SEND_ONLY`]).
    OsUnsupported,
}

impl RunnerReady {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NeedsLogin => "needs_login",
            Self::NotSupported => "not_supported",
            Self::OsUnsupported => "os_unsupported",
        }
    }
}

/// Runner readiness of `agent`, by the runner's own rules (`<home>/claude-token` or a login in the
/// environment for Claude; Codex's `auth.json` or `OPENAI_API_KEY`). Windows: always
/// [`RunnerReady::OsUnsupported`].
pub fn runner_ready(agent: Agent, home: &Path, user_home: &Path) -> RunnerReady {
    if cfg!(windows) {
        return RunnerReady::OsUnsupported;
    }
    let env_set = |k: &str| std::env::var(k).is_ok_and(|v| !v.trim().is_empty());
    let ready = match agent {
        Agent::Claude => crate::claude_token_saved(home) || ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"].iter().any(|k| env_set(k)),
        Agent::Codex => codex_home(user_home).join("auth.json").is_file() || env_set("OPENAI_API_KEY"),
        Agent::Gemini => return RunnerReady::NotSupported,
    };
    if ready {
        RunnerReady::Ready
    } else {
        RunnerReady::NeedsLogin
    }
}

/// Runs `claude setup-token` on this terminal and saves the token it prints, so nobody has to
/// copy it. The session is recorded with `script` into a private temporary file that is deleted
/// right after; the window is made very wide so the token is not wrapped.
pub fn claude_login(claude: &Path, home: &Path) -> Result<PathBuf> {
    if cfg!(windows) {
        bail!("{}", runner::WINDOWS_SEND_ONLY);
    }
    let dir = private_temp_dir()?;
    let rec = dir.join("setup-token.txt");
    let status = Command::new("/usr/bin/script")
        .arg("-q")
        .arg(&rec)
        .args(["/bin/sh", "-c", r#"stty cols 1000 2>/dev/null; exec "$0" setup-token"#])
        .arg(claude)
        // `script` needs a terminal or nothing on stdin (a socket or pipe makes it fail).
        .stdin(if std::io::IsTerminal::is_terminal(&std::io::stdin()) { Stdio::inherit() } else { Stdio::null() })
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
    // A login whose process was killed (its Terminal window closed) may have left its capture
    // behind; nothing takes an hour, so older ones are leftovers holding a token.
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > std::time::Duration::from_secs(3600));
            if old && e.file_name().to_string_lossy().starts_with("agent-room-login-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    for n in 0..100u32 {
        let dir = base.join(format!("agent-room-login-{}-{n}", std::process::id()));
        #[cfg_attr(not(unix), allow(unused_mut))]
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

/// Opens a new Terminal window that runs `agent-room login --agent <agent> --here` (for callers
/// without a terminal of their own, such as Claude Code, Codex, Gemini or the desktop app). Uses
/// a one-shot `.command` file that deletes itself, so no Automation permission is needed.
pub fn open_login_terminal(cli: &Path, home: &Path, agent: Agent) -> Result<()> {
    if cfg!(windows) {
        bail!("{}", runner::WINDOWS_SEND_ONLY);
    }
    std::fs::create_dir_all(home)?;
    let file = home.join(format!("{}-login.command", agent.id()));
    let script = format!(
        "#!/bin/sh\nrm -f \"$0\"\nclear\n{} --home {} login --agent {} --here\necho\necho '이 창은 닫아도 됩니다.'\n",
        sh_quote(&cli.display().to_string()),
        sh_quote(&home.display().to_string()),
        agent.id()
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

/// Runs `codex login` on this terminal (browser sign-in; Codex saves its own `auth.json`).
pub fn codex_login(codex: &Path) -> Result<()> {
    let st = Command::new(codex).arg("login").status().context("codex login 을 실행하지 못했습니다")?;
    if !st.success() {
        bail!("codex login 이 끝나지 않았습니다 (로그인을 취소했거나 실패했습니다). 다시 실행해 주세요.");
    }
    Ok(())
}

/// One tool's state on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentState {
    pub agent: Agent,
    /// Where its command resolves; none when it is not installed.
    pub path: Option<PathBuf>,
    pub mcp: McpRegistration,
    pub runner: RunnerReady,
}

/// What is set up on this PC (shown by `agent-room status` and the desktop app).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupState {
    /// Claude Code, Codex, Gemini CLI, in that order.
    pub agents: Vec<AgentState>,
}

impl SetupState {
    pub fn get(&self, agent: Agent) -> &AgentState {
        self.agents.iter().find(|a| a.agent == agent).expect("every agent is listed")
    }
}

/// Checks every tool (runs `sh` to find the commands: call off async threads).
pub fn setup_state(home: &Path, user_home: &Path, port: u16) -> Result<SetupState> {
    let token = mcp::load_or_create_mcp_token(home).context("로컬 MCP 토큰을 만들지 못했습니다")?;
    let url = mcp_url(port);
    let agents = Agent::ALL
        .iter()
        .map(|&agent| AgentState { agent, path: runner::resolve_ai_command(agent.id()), mcp: mcp_registration(agent, user_home, &url, &token), runner: runner_ready(agent, home, user_home) })
        .collect();
    Ok(SetupState { agents })
}

/// The Korean lines `agent-room status` prints for `agents`.
pub fn setup_state_text(s: &SetupState, agents: &[Agent]) -> String {
    let mut out = String::new();
    for a in s.agents.iter().filter(|a| agents.contains(&a.agent)) {
        let label = a.agent.label();
        let Some(path) = &a.path else {
            out.push_str(&format!("{label}: 설치되어 있지 않음\n"));
            continue;
        };
        let mcp = match a.mcp {
            McpRegistration::Registered => "등록됨",
            McpRegistration::Outdated => "다시 등록 필요 (주소나 토큰이 바뀌었거나 한 폴더에만 등록됨)",
            McpRegistration::Missing => "등록되지 않음",
        };
        let runner = match (a.agent, a.runner) {
            (_, RunnerReady::OsUnsupported) => "이 Windows PC 는 동료의 요청을 실행하지 않습니다 (방에 요청을 보내고 결과를 받는 것만 할 수 있습니다)",
            (Agent::Claude, RunnerReady::Ready) => "준비됨 (Claude 실행 토큰: 저장됨)",
            (Agent::Claude, _) => "로그인 필요 (Claude 실행 토큰: 저장되지 않음)",
            (_, RunnerReady::Ready) => "준비됨 (로그인됨)",
            (_, RunnerReady::NeedsLogin) => "로그인 필요",
            (_, RunnerReady::NotSupported) => "지원하지 않음 (방에 요청을 보낼 수만 있습니다. 일을 받으려면 Claude Code 나 Codex 가 필요합니다)",
        };
        out.push_str(&format!("{label} ({})\n  MCP 등록: {mcp}\n  일 받기: {runner}\n", path.display()));
    }
    out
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
    fn codex_upsert_replaces_only_agent_room_and_keeps_comments() {
        let old = "# my settings\nmodel = \"o3\"\n\n[mcp_servers.agent-room]\nurl = \"http://old\"\n\n[mcp_servers.agent-room.http_headers]\nAuthorization = \"Bearer old\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let new = upsert_codex_mcp(old, "http://127.0.0.1:7421/mcp", "t1").unwrap();
        assert!(new.starts_with("# my settings\nmodel = \"o3\"\n"), "{new}");
        assert!(new.contains("[mcp_servers.other]\ncommand = \"x\""), "{new}");
        assert!(!new.contains("old"), "{new}");
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("config.toml");
        std::fs::write(&f, &new).unwrap();
        assert_eq!(codex_mcp_registration(&f, "http://127.0.0.1:7421/mcp", "t1"), McpRegistration::Registered);
        assert_eq!(codex_mcp_registration(&f, "http://127.0.0.1:7421/mcp", "t2"), McpRegistration::Outdated);
        // Running it again changes nothing.
        assert_eq!(upsert_codex_mcp(&new, "http://127.0.0.1:7421/mcp", "t1").unwrap(), new);
        assert!(upsert_codex_mcp("", "u", "t").unwrap().starts_with("[mcp_servers.agent-room]"));
    }

    #[test]
    fn codex_upsert_keeps_the_next_tables_comments() {
        let old = "[mcp_servers.agent-room]\nurl = \"http://old\"\n\n# work server\n[mcp_servers.other]\ncommand = \"x\"\n";
        let new = upsert_codex_mcp(old, "u", "t").unwrap();
        assert!(new.contains("# work server\n[mcp_servers.other]\n") && !new.contains("old"), "{new}");
    }

    #[cfg(unix)]
    #[test]
    fn codex_register_writes_through_a_link_and_keeps_the_token_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles-config.toml");
        std::fs::write(&real, "model = \"o3\"\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        register_codex_mcp(&link, "u", "t").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("[mcp_servers.agent-room]"));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn codex_upsert_refuses_to_break_the_file() {
        assert!(upsert_codex_mcp("mcp_servers = { other = { command = \"x\" } }\n", "u", "t").is_err());
        assert!(upsert_codex_mcp("not = [valid\n", "u", "t").is_err());
    }

    #[test]
    fn gemini_settings_accept_http_url() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"theme":"x","mcpServers":{"agent-room":{"httpUrl":"http://127.0.0.1:7421/mcp","headers":{"Authorization":"Bearer t1"}}}}"#).unwrap();
        assert_eq!(json_mcp_registration(&f, "http://127.0.0.1:7421/mcp", "t1"), McpRegistration::Registered);
    }

    #[test]
    fn agent_names_parse() {
        assert_eq!(Agent::parse("Claude").unwrap(), Agent::Claude);
        assert_eq!(Agent::parse("gemini-cli").unwrap(), Agent::Gemini);
        assert_eq!(Agent::parse("codex").unwrap(), Agent::Codex);
        assert!(Agent::parse("cursor").is_err());
    }

    #[test]
    fn status_text_for_a_send_only_windows_pc() {
        let s = SetupState { agents: vec![AgentState { agent: Agent::Claude, path: Some(PathBuf::from("claude")), mcp: McpRegistration::Registered, runner: RunnerReady::OsUnsupported }] };
        let t = setup_state_text(&s, &[Agent::Claude]);
        assert!(t.contains("일 받기: 이 Windows PC 는 동료의 요청을 실행하지 않습니다") && !t.contains("로그인"), "{t}");
        assert_eq!(RunnerReady::OsUnsupported.as_str(), "os_unsupported");
    }

    #[test]
    fn sh_quote_escapes_single_quotes() {
        assert_eq!(sh_quote("/Applications/Agent Room.app"), "'/Applications/Agent Room.app'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }
}
