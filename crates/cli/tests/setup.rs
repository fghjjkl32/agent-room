//! First-time setup paths with a fake `claude` (no browser, no real token, no real Claude Code
//! settings): `claude-login` capture, MCP registration, `claude-token` from a pipe, `status`.

use cli::setup::{claude_mcp_registration, register_claude_mcp, McpRegistration};
#[cfg(unix)]
use cli::setup::claude_login;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOK: &str = "sk-ant-oat01-FakeTokenForTests_0123456789-abcdef";

#[cfg(unix)]
fn fake_claude(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join("claude");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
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

#[cfg(unix)]
#[test]
fn claude_login_without_a_token_fails_and_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let claude = fake_claude(dir.path(), "echo '로그인 취소'; exit 1");
    let e = claude_login(&claude, &home).unwrap_err().to_string();
    assert!(e.contains("끝나지 않았습니다"), "{e}");
    assert!(!cli::claude_token_saved(&home));
}

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
#[test]
fn status_reports_token_and_registration() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let out = agent_room(&home, &["status", "--agent", "claude"], "");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{out:?}");
    if text.contains("설치되어 있지 않음") {
        return; // No `claude` on this machine's PATH.
    }
    assert!(text.contains("MCP 등록: 등록되지 않음"), "{text}");
    assert!(text.contains("Claude 실행 토큰: 저장되지 않음"), "{text}");

    let token = std::fs::read_to_string(home.join("mcp-token")).unwrap();
    std::fs::write(
        dir.path().join(".claude.json"),
        format!(r#"{{"mcpServers":{{"agent-room":{{"type":"http","url":"http://127.0.0.1:7421/mcp","headers":{{"Authorization":"Bearer {}"}}}}}}}}"#, token.trim()),
    )
    .unwrap();
    agent_room(&home, &["claude-token"], TOK);
    let text = String::from_utf8_lossy(&agent_room(&home, &["status", "--agent", "claude"], "").stdout).into_owned();
    assert!(text.contains("Claude 실행 토큰: 저장됨"), "{text}");
    assert!(text.contains("MCP 등록: 등록됨"), "{text}");
}

#[cfg(unix)]
/// `setup --no-login` with fake `claude`, `codex` and `gemini` on PATH: Claude and Gemini are
/// registered through their CLIs, Codex through `~/.codex/config.toml`; `status` then shows all
/// three registered and Gemini as send-only.
#[test]
fn setup_registers_every_installed_tool() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.path().join("calls.log");
    let user_home = dir.path();
    // Fakes that record their arguments and, on `mcp add`, write what the real tools write.
    let claude_json = user_home.join(".claude.json");
    fake_claude(
        &bin,
        &format!(
            r#"echo "claude $*" >> '{log}'
if [ "$2" = add ]; then printf '{{"mcpServers":{{"agent-room":{{"type":"http","url":"%s","headers":{{"Authorization":"%s"}}}}}}}}' "$8" "$(echo "${{10}}" | sed 's/^Authorization: //')" > '{cj}'; fi"#,
            log = log.display(),
            cj = claude_json.display()
        ),
    );
    let gemini_dir = user_home.join(".gemini");
    std::fs::create_dir_all(&gemini_dir).unwrap();
    let g = bin.join("gemini");
    std::fs::write(
        &g,
        format!(
            "#!/bin/sh\necho \"gemini $*\" >> '{log}'\nif [ \"$2\" = add ]; then printf '{{\"mcpServers\":{{\"agent-room\":{{\"httpUrl\":\"%s\",\"headers\":{{\"Authorization\":\"%s\"}}}}}}}}' \"${{10}}\" \"$(echo \"$8\" | sed 's/^Authorization: //')\" > '{gs}'; fi\n",
            log = log.display(),
            gs = gemini_dir.join("settings.json").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&g, std::fs::Permissions::from_mode(0o755)).unwrap();
    let c = bin.join("codex");
    std::fs::write(&c, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&c, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(user_home.join(".codex")).unwrap();
    std::fs::write(user_home.join(".codex/config.toml"), "# mine\nmodel = \"o3\"\n").unwrap();

    let path = format!("{}:/usr/bin:/bin", bin.display());
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_agent-room"))
            .arg("--home")
            .arg(&home)
            .args(args)
            .env("HOME", user_home)
            .env("PATH", &path)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("OPENAI_API_KEY")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let out = run(&["setup", "--no-login"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{out:?}");
    let token = std::fs::read_to_string(home.join("mcp-token")).unwrap().trim().to_string();
    assert!(!text.contains(&token), "token printed: {text}");
    assert!(text.contains("[Codex]") && text.contains("[Gemini CLI]") && text.contains("[Claude Code]"), "{text}");

    let codex = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
    assert!(codex.starts_with("# mine\nmodel = \"o3\"\n"), "{codex}");
    assert!(codex.contains(&format!("Authorization = \"Bearer {token}\"")), "{codex}");
    assert!(std::fs::read_to_string(&log).unwrap().contains("gemini mcp add -s user --transport http --header"));

    let status = String::from_utf8_lossy(&run(&["status"]).stdout).into_owned();
    assert_eq!(status.matches("MCP 등록: 등록됨").count(), 3, "{status}");
    assert!(status.contains("요청을 보낼 수만 있습니다"), "{status}");
    assert!(status.contains("일 받기: 로그인 필요"), "{status}");

    // Twice is fine and changes nothing.
    let out = run(&["setup", "--no-login"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("이미 되어 있습니다"));
    assert_eq!(std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap(), codex);
}

/// A fake npm-style `.cmd` shim that appends its arguments (`%*`, as cmd.exe passes them on) to
/// `log`.
#[cfg(windows)]
fn fake_cmd(dir: &Path, name: &str, log: &Path) -> PathBuf {
    let p = dir.join(format!("{name}.cmd"));
    std::fs::write(&p, format!("@echo off\r\necho {name} %*>> \"{}\"\r\nexit /b 0\r\n", log.display())).unwrap();
    p
}

/// npm installs Claude Code as `claude.cmd`: the header with spaces must reach it as one argument.
#[cfg(windows)]
#[test]
fn register_through_a_cmd_shim_keeps_the_header_one_argument() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("args.log");
    let claude = fake_cmd(dir.path(), "claude", &log);
    register_claude_mcp(&claude, "http://127.0.0.1:7421/mcp", "tok123").unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("claude mcp add --transport http -s user agent-room http://127.0.0.1:7421/mcp --header \"Authorization: Bearer tok123\""), "{text}");
}

/// Windows runs no requests: `login` only says so, and `setup` registers the MCP without any login.
#[cfg(windows)]
#[test]
fn windows_setup_registers_and_never_logs_in() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.path().join("calls.log");
    fake_cmd(&bin, "codex", &log);
    let system = std::env::var("SystemRoot").map(|r| format!("{r}\\System32")).unwrap_or_default();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_agent-room"))
            .arg("--home")
            .arg(&home)
            .args(args)
            .env("USERPROFILE", dir.path())
            .env_remove("HOME")
            .env("PATH", format!("{};{system}", bin.display()))
            .env_remove("CODEX_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    for args in [&["login", "--agent", "claude"][..], &["claude-login"]] {
        let out = run(args);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains(runner::WINDOWS_SEND_ONLY), "{out:?}");
    }
    let out = run(&["setup", "--agent", "codex"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{out:?}");
    assert!(text.contains("MCP 등록: 했습니다") && text.contains(runner::WINDOWS_SEND_ONLY), "{text}");
    assert!(std::fs::read_to_string(dir.path().join(".codex").join("config.toml")).unwrap().contains("[mcp_servers.agent-room]"));
    assert!(!std::fs::read_to_string(&log).unwrap_or_default().contains("login"), "codex login ran");
    let status = String::from_utf8_lossy(&run(&["status", "--agent", "codex"]).stdout).into_owned();
    assert!(status.contains("일 받기: 이 Windows PC 는 동료의 요청을 실행하지 않습니다"), "{status}");
}
