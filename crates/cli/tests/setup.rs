//! First-time setup paths with a fake `claude` (no browser, no real token, no real Claude Code
//! settings): `claude-login` capture, MCP registration, `claude-token` from a pipe, `status`.

use cli::setup::{claude_login, claude_mcp_registration, register_claude_mcp, McpRegistration};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOK: &str = "sk-ant-oat01-FakeTokenForTests_0123456789-abcdef";

fn fake_claude(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join("claude");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn claude_login_saves_the_token_setup_token_prints() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    // Like the real command: colours, carriage returns, text around the token.
    let claude = fake_claude(dir.path(), &format!(r#"[ "$1" = setup-token ] || exit 9; printf '\033[32mYour OAuth token (valid for 1 year):\033[0m\r\n\r\n{TOK}\r\n\r\nStore this token securely.\r\n'"#));
    let path = claude_login(&claude, &home).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{TOK}\n"));
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn claude_login_without_a_token_fails_and_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let claude = fake_claude(dir.path(), "echo '로그인 취소'; exit 1");
    let e = claude_login(&claude, &home).unwrap_err().to_string();
    assert!(e.contains("끝나지 않았습니다"), "{e}");
    assert!(!cli::claude_token_saved(&home));
}

#[test]
fn register_replaces_old_entry_and_adds_user_scope_http_server() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("args.log");
    let claude = fake_claude(dir.path(), &format!(r#"printf '%s|' "$@" >> '{}'; echo >> '{}'"#, log.display(), log.display()));
    register_claude_mcp(&claude, "http://127.0.0.1:7421/mcp", "tok123").unwrap();
    let lines: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(String::from).collect();
    assert_eq!(lines[0], "mcp|remove|agent-room|-s|user|");
    assert_eq!(lines[1], "mcp|remove|agent-room|-s|local|");
    assert_eq!(lines[2], "mcp|add|--transport|http|-s|user|agent-room|http://127.0.0.1:7421/mcp|--header|Authorization: Bearer tok123|");
}

#[test]
fn register_failure_hides_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let claude = fake_claude(dir.path(), r#"[ "$2" = add ] && { echo "bad header $9 ${10}" >&2; exit 1; }; exit 0"#);
    let e = register_claude_mcp(&claude, "http://127.0.0.1:7421/mcp", "secret-tok").unwrap_err().to_string();
    assert!(e.contains("등록하지 못했습니다"), "{e}");
    assert!(!e.contains("secret-tok"), "{e}");
}

#[test]
fn registration_check_matches_what_claude_mcp_add_writes() {
    // The shape `claude mcp add --transport http -s user …` writes to ~/.claude.json (2.1.x).
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(".claude.json");
    std::fs::write(&f, r#"{"mcpServers":{"agent-room":{"type":"http","url":"http://127.0.0.1:7421/mcp","headers":{"Authorization":"Bearer tok123"}}}}"#).unwrap();
    assert_eq!(claude_mcp_registration(&f, "http://127.0.0.1:7421/mcp", "tok123"), McpRegistration::Registered);
}

fn agent_room(home: &Path, args: &[&str], stdin: &str) -> std::process::Output {
    use std::io::Write;
    let mut c = Command::new(env!("CARGO_BIN_EXE_agent-room"))
        .arg("--home")
        .arg(home)
        .args(args)
        .env("HOME", home.parent().unwrap())
        .env_remove("CLAUDE_CONFIG_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

#[test]
fn claude_token_from_a_pipe_finds_the_token_and_never_prints_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let out = agent_room(&home, &["claude-token"], &format!("Your OAuth token:\n\n{TOK}\n\nStore this token securely.\n"));
    assert!(out.status.success(), "{out:?}");
    let shown = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(shown.contains("저장했습니다"), "{shown}");
    assert!(!shown.contains(TOK), "{shown}");
    assert_eq!(std::fs::read_to_string(home.join("claude-token")).unwrap(), format!("{TOK}\n"));

    let out = agent_room(&home, &["claude-token"], "two words\n");
    assert!(!out.status.success());
}

#[test]
fn status_reports_token_and_registration() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let out = agent_room(&home, &["status"], "");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{out:?}");
    assert!(text.contains("Claude 실행 토큰: 저장되지 않음"), "{text}");
    assert!(text.contains("Claude Code MCP 등록: 등록되지 않음"), "{text}");

    let token = std::fs::read_to_string(home.join("mcp-token")).unwrap();
    std::fs::write(
        dir.path().join(".claude.json"),
        format!(r#"{{"mcpServers":{{"agent-room":{{"type":"http","url":"http://127.0.0.1:7421/mcp","headers":{{"Authorization":"Bearer {}"}}}}}}}}"#, token.trim()),
    )
    .unwrap();
    agent_room(&home, &["claude-token"], TOK);
    let text = String::from_utf8_lossy(&agent_room(&home, &["status"], "").stdout).into_owned();
    assert!(text.contains("Claude 실행 토큰: 저장됨"), "{text}");
    assert!(text.contains("Claude Code MCP 등록: 등록됨"), "{text}");
}
