//! The 처음 설정 card of 내 에이전트 설정: what is done (명령줄 도구, Claude 실행 토큰, Claude
//! Code MCP 등록) and the one-click steps the app can do itself. Built on [`cli::setup`].

use crate::AppError;
use cli::setup::mcp_url;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The name of the command-line tool next to the app's executable (`Contents/MacOS/agent-room`;
/// `agent-room.exe` in the Windows install folder).
#[cfg(not(windows))]
pub const CLI_NAME: &str = "agent-room";
#[cfg(windows)]
pub const CLI_NAME: &str = "agent-room.exe";

/// One AI tool's row (read-only).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetup {
    /// `"claude"`, `"codex"` or `"gemini"`.
    pub id: String,
    /// `Claude Code`, `Codex`, `Gemini CLI`.
    pub label: String,
    /// Where its command resolves; none when not installed.
    pub path: Option<String>,
    /// `"registered"`, `"outdated"` or `"missing"`.
    pub mcp: String,
    /// `"ready"`, `"needs_login"`, `"not_supported"` (Gemini: send-only) or `"os_unsupported"`
    /// (Windows: this PC runs no requests).
    pub runner: String,
}

/// What the 연결하기 card shows. Never carries a token.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    /// Claude Code, Codex, Gemini CLI, in that order.
    pub agents: Vec<AgentSetup>,
    /// A Claude run token is saved.
    pub token_saved: bool,
    /// The local MCP address (`http://127.0.0.1:7421/mcp`).
    pub mcp_url: String,
    /// The `agent-room` command to put in copied commands (absolute); none when there is none.
    pub cli_path: Option<String>,
    /// The CLI shipped inside the app; none in a development build.
    pub bundled_cli: Option<String>,
    /// `~/.local/bin/agent-room` runs the app's CLI (or, without one, any working CLI). Windows:
    /// the folder of the app's `agent-room.exe` is in the user `PATH`.
    pub cli_linked: bool,
    /// Where the link goes (`~/.local/bin/agent-room`). Windows: the app's `agent-room.exe` itself
    /// (empty in a development build without one).
    pub link_path: String,
}

/// `~/.local/bin/agent-room`.
pub fn link_path(user_home: &Path) -> PathBuf {
    user_home.join(".local/bin").join(CLI_NAME)
}

/// The CLI next to the app's own executable, if the bundle has one.
pub fn bundled_cli(app_exe: Option<&Path>) -> Option<PathBuf> {
    // An app opened from a quarantined download runs from a temporary AppTranslocation copy;
    // a link or prompt pointing there would break once the app quits.
    app_exe?.parent().map(|d| d.join(CLI_NAME)).filter(|p| p.is_file() && !p.to_string_lossy().contains("/AppTranslocation/"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// Checks everything (runs `sh` to find `claude`: call off the async threads).
pub fn setup_status(home: &Path, user_home: &Path, app_exe: Option<&Path>) -> Result<SetupStatus, AppError> {
    let state = cli::setup::setup_state(home, user_home, cli::DEFAULT_MCP_PORT)?;
    let url = mcp_url(cli::DEFAULT_MCP_PORT);
    let bundled = bundled_cli(app_exe);
    if cfg!(windows) {
        // No link on Windows: the install folder goes on the user `PATH` instead.
        let cli_linked = bundled.as_deref().and_then(Path::parent).is_some_and(|d| read_user_path().is_some_and(|p| path_list_has(&p, d)));
        return Ok(SetupStatus {
            agents: agent_rows(&state),
            token_saved: cli::claude_token_saved(home),
            mcp_url: url,
            cli_path: bundled.clone().or_else(|| runner::resolve_ai_command(CLI_NAME)).map(|p| p.display().to_string()),
            link_path: bundled.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            bundled_cli: bundled.map(|p| p.display().to_string()),
            cli_linked,
        });
    }
    let link = link_path(user_home);
    let link_works = link.is_file();
    let cli_linked = match &bundled {
        Some(b) => same_file(&link, b),
        None => link_works,
    };
    // The app's own CLI matches the app; an older one elsewhere may lack `setup`.
    let cli_path = if cli_linked { Some(link.clone()) } else { bundled.clone().or_else(|| link_works.then(|| link.clone())).or_else(|| runner::resolve_ai_command(CLI_NAME)) };
    Ok(SetupStatus {
        agents: agent_rows(&state),
        token_saved: cli::claude_token_saved(home),
        mcp_url: url,
        cli_path: cli_path.map(|p| p.display().to_string()),
        bundled_cli: bundled.map(|p| p.display().to_string()),
        cli_linked,
        link_path: link.display().to_string(),
    })
}

fn agent_rows(state: &cli::setup::SetupState) -> Vec<AgentSetup> {
    state
        .agents
        .iter()
        .map(|a| AgentSetup { id: a.agent.id().into(), label: a.agent.label().into(), path: a.path.as_ref().map(|p| p.display().to_string()), mcp: a.mcp.as_str().into(), runner: a.runner.as_str().into() })
        .collect()
}

/// Whether `dir` is one of the folders in a Windows `PATH` value (`;`-separated): compared without
/// case, quotes or a trailing `\`.
pub fn path_list_has(path_list: &str, dir: &Path) -> bool {
    let norm = |s: &str| s.trim().trim_matches('"').trim_start_matches(r"\\?\").trim_end_matches(['\\', '/']).to_lowercase();
    let want = norm(&dir.to_string_lossy());
    !want.is_empty() && path_list.split(';').any(|e| norm(e) == want)
}

/// A Windows `PATH` value with `dir` added at the end, unless it is already there.
pub fn path_list_with(path_list: &str, dir: &Path) -> Option<String> {
    if path_list_has(path_list, dir) {
        return None;
    }
    let d = dir.to_string_lossy();
    let d = d.trim_start_matches(r"\\?\");
    let old = path_list.trim_end_matches(';');
    Some(if old.is_empty() { d.to_string() } else { format!("{old};{d}") })
}

/// PowerShell, without the user's profile scripts and with UTF-8 output (Korean folder names).
fn powershell(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new(member::windows_system_tool(r"WindowsPowerShell\v1.0\powershell.exe"));
    c.args(["-NoProfile", "-NonInteractive", "-Command"]).arg(format!("[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false; {script}"));
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW: no console flash from the app
    c
}

/// The user `PATH` (`HKCU\Environment`), unexpanded (`%USERPROFILE%\…` stays as written).
fn read_user_path() -> Option<String> {
    let out = powershell("$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment'); if ($k) { [Console]::Out.Write($k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')) }").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').to_string())
}

/// Windows: adds the folder of the app's `agent-room.exe` to the user `PATH`, kept as an
/// expandable string (REG_EXPAND_SZ), then tells running programs the environment changed. New
/// terminals then find `agent-room`.
fn add_to_user_path(dir: &Path) -> Result<(), AppError> {
    let fail = || AppError::msg(format!("{} 를 사용자 PATH 에 넣지 못했습니다.", dir.display()));
    let current = read_user_path().ok_or_else(fail)?;
    let Some(new) = path_list_with(&current, dir) else { return Ok(()) };
    // The value goes in through the environment, never inside the script text.
    let st = powershell("$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $k.SetValue('Path', $env:AGENT_ROOM_NEW_PATH, 'ExpandString'); $k.Close(); [Environment]::SetEnvironmentVariable('AGENT_ROOM_NEW_PATH', $null, 'User')")
        .env("AGENT_ROOM_NEW_PATH", new)
        .status()
        .map_err(|_| fail())?;
    if !st.success() {
        return Err(fail());
    }
    Ok(())
}

/// Points `~/.local/bin/agent-room` at the app's CLI. An existing link is replaced; a real file
/// is left alone (someone installed their own build there). Windows: puts the CLI's folder on the
/// user `PATH` instead and returns the CLI itself.
pub fn link_cli(user_home: &Path, bundled: &Path) -> Result<PathBuf, AppError> {
    if cfg!(windows) {
        add_to_user_path(bundled.parent().unwrap_or(bundled))?;
        return Ok(bundled.to_path_buf());
    }
    let link = link_path(user_home);
    let fail = |e: std::io::Error| AppError::msg(format!("{} 링크를 만들지 못했습니다: {e}", link.display()));
    match std::fs::symlink_metadata(&link) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&link).map_err(fail)?,
        Ok(_) => return Err(AppError::msg(format!("{}에 이미 다른 agent-room 파일이 있어 바꾸지 않았습니다. 그 파일을 지운 뒤 다시 눌러 주세요.", link.display()))),
        Err(_) => {}
    }
    std::fs::create_dir_all(link.parent().unwrap_or(user_home)).map_err(fail)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(bundled, &link).map_err(fail)?;
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_lists_match_without_case_or_trailing_slash() {
        let dir = Path::new(r"C:\Users\kim\AppData\Local\Agent Room");
        let list = r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;C:\USERS\KIM\APPDATA\LOCAL\AGENT ROOM\;";
        assert!(path_list_has(list, dir));
        assert!(path_list_has(r#""C:\Users\kim\AppData\Local\Agent Room""#, dir));
        assert!(!path_list_has(r"C:\Users\kim\AppData\Local\Agent Room 2", dir));
        assert!(!path_list_has("", dir));
        assert_eq!(path_list_with(list, dir), None);
        assert_eq!(path_list_with("", dir).as_deref(), Some(r"C:\Users\kim\AppData\Local\Agent Room"));
        assert_eq!(path_list_with(r"C:\bin;", dir).as_deref(), Some(r"C:\bin;C:\Users\kim\AppData\Local\Agent Room"));
        assert_eq!(path_list_with(r"%USERPROFILE%\bin", Path::new(r"\\?\D:\Agent Room\")).as_deref(), Some(r"%USERPROFILE%\bin;D:\Agent Room\"));
    }

    #[cfg(unix)]
    #[test]
    fn link_cli_replaces_links_but_not_files() {
        let dir = tempfile::tempdir().unwrap();
        let user_home = dir.path();
        let app = dir.path().join("Agent Room.app/Contents/MacOS");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("agent-room-app"), "").unwrap();
        std::fs::write(app.join(CLI_NAME), "#!/bin/sh\n").unwrap();
        let bundled = bundled_cli(Some(&app.join("agent-room-app"))).unwrap();

        let link = link_cli(user_home, &bundled).unwrap();
        assert!(same_file(&link, &bundled));
        // Again over its own link.
        link_cli(user_home, &bundled).unwrap();
        assert!(same_file(&link, &bundled));

        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "mine").unwrap();
        let e = link_cli(user_home, &bundled).unwrap_err().message;
        assert!(e.contains("바꾸지 않았습니다"), "{e}");
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "mine");
    }

    #[cfg(unix)]
    #[test]
    fn status_prefers_the_bundled_cli_until_linked() {
        let dir = tempfile::tempdir().unwrap();
        let (home, user_home) = (dir.path().join("ar"), dir.path().join("u"));
        std::fs::create_dir_all(&user_home).unwrap();
        let app = dir.path().join("MacOS");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join(CLI_NAME), "").unwrap();
        let exe = app.join("agent-room-app");

        let s = setup_status(&home, &user_home, Some(&exe)).unwrap();
        assert!(!s.cli_linked && !s.token_saved);
        assert_eq!(s.agents.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["claude", "codex", "gemini"]);
        assert!(s.agents.iter().all(|a| a.mcp == "missing"));
        assert_eq!(s.agents[2].runner, "not_supported");
        assert_eq!(s.mcp_url, "http://127.0.0.1:7421/mcp");
        assert_eq!(s.cli_path.as_deref(), Some(app.join(CLI_NAME).to_str().unwrap()));

        link_cli(&user_home, &app.join(CLI_NAME)).unwrap();
        let s = setup_status(&home, &user_home, Some(&exe)).unwrap();
        assert!(s.cli_linked);
        assert_eq!(s.cli_path, Some(link_path(&user_home).display().to_string()));
    }
}
