//! The Seatbelt profile on this Mac (spec §12.6): a child process under it cannot read the owner's
//! personal data or write outside its run folders. Uses a fake home under `CARGO_TARGET_TMPDIR`
//! (not a system temp folder, which the profile closes). macOS only.
#![cfg(target_os = "macos")]

use runner::sandbox::{profile, SandboxSpec};
use runner::PrivacyCfg;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Base(PathBuf);

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn base(name: &str) -> Base {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Base(dir.canonicalize().unwrap())
}

fn put(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "x").unwrap();
}

/// Runs `sh -c script` under the profile; true if it exited 0.
fn ok(profile: &str, script: &str, arg: &Path) -> bool {
    Command::new(runner::sandbox::SANDBOX_EXEC).args(["-p", profile, "sh", "-c", script, "sh"]).arg(arg).status().unwrap().success()
}

fn can_read(profile: &str, p: &Path) -> bool {
    ok(profile, "cat \"$1\" > /dev/null 2>&1", p)
}

fn can_write(profile: &str, p: &Path) -> bool {
    ok(profile, "( : > \"$1\" ) 2> /dev/null", p)
}

#[test]
fn a_child_cannot_read_personal_data_or_write_outside_its_folders() {
    let b = base("sandbox");
    let home = b.0.join("home");
    let ar = home.join(".agent-room");
    let work = ar.join("worktrees/T1");
    let runs = ar.join("runs/T1");
    let repo = home.join("Documents/web");
    let personal = [
        "Library/Messages/chat.db",
        "Library/Mail/V10/inbox.mbox",
        "Library/Containers/com.kakao.KakaoTalkMac/Data/talk.db",
        "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/db",
        "Library/Application Support/Google/Chrome/Default/History",
        "Library/Application Support/Naver/Whale/Default/Login Data",
        "Library/Application Support/Firefox/Profiles/x/places.sqlite",
        "Library/Safari/History.db",
        "Library/Cookies/Cookies.binarycookies",
        "Library/Keychains/ABC/keychain-2.db",
        "Library/Mobile Documents/com~apple~CloudDocs/memo.txt",
        "Library/Calendars/cal.ics",
        "Library/Preferences/com.apple.recentitems.plist",
        "Library/SomeApp/data.db",
        "Documents/private.txt",
        "Desktop/a.png",
        "Downloads/b.pdf",
        "Pictures/Photos Library.photoslibrary/database/Photos.sqlite",
        "Movies/m.mov",
        "Music/song.mp3",
        ".ssh/id_ed25519",
        ".aws/credentials",
        ".gnupg/secring.gpg",
        ".config/gh/hosts.yml",
        ".claude/history.jsonl",
        ".claude/projects/-Users-me-chat/session.jsonl",
        ".claude/.credentials.json",
        ".claude/settings.json",
        ".claude.json",
        ".codex/config.toml",
        ".docker/config.json",
        "Work/private/plan.txt",
        // Not on any list: the whole home is closed.
        "private-key.pem",
        "key.jks",
        "Screenshot 2026-12-18.png",
        ".zsh_history",
        ".zsh_sessions/A.history",
        "Public/drop.txt",
        "development/other-repo/.env",
    ];
    for p in personal {
        put(&home.join(p));
    }
    for p in [".agent-room/mcp-token", ".agent-room/rooms.json", ".agent-room/runner.toml", ".agent-room/tokens/t", ".agent-room/host/key.pem", ".agent-room/runs/OTHER/prompt.md"] {
        put(&home.join(p));
    }
    put(&work.join("README.md"));
    put(&runs.join("prompt.md"));
    put(&repo.join("README.md"));
    put(&repo.join(".git/refs/heads/agent-room/T1"));
    put(&home.join("Library/Caches/pip/x"));
    put(&home.join("Library/Caches/notion.id/Cache.db"));
    put(&home.join("Library/Caches/claude-cli-nodejs/mcp-logs-gmail/log.txt"));
    put(&home.join(".rustup/toolchains/x/bin/cargo"));
    put(&home.join(".gitconfig"));
    put(&home.join(".codex/auth.json"));
    let tmp = runs.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::create_dir_all(repo.join(".git/hooks")).unwrap();

    let spec = SandboxSpec {
        user_home: home.clone(),
        agent_room_home: ar.clone(),
        read_write: vec![work.clone(), runs.clone()],
        read_only: vec![repo.clone()],
        write_files: vec![repo.join(".git/refs/heads/agent-room/T1")],
        tmp_dir: Some(tmp.clone()),
        local_ports: vec![],
        privacy: PrivacyCfg { extra_deny: vec!["~/Work/private".into()], ..PrivacyCfg::default() },
    };
    let prof = profile(&spec);

    for p in personal.iter().chain(&["Library/Caches/notion.id/Cache.db", "Library/Caches/claude-cli-nodejs/mcp-logs-gmail/log.txt"]) {
        assert!(!can_read(&prof, &home.join(p)), "readable: {p}\n{prof}");
    }
    // Shared temp folders are closed too (other programs leave files there).
    let shared_tmp = PathBuf::from(format!("/private/tmp/agent-room-sb-read-{}", std::process::id()));
    std::fs::write(&shared_tmp, "x").unwrap();
    let shared_readable = can_read(&prof, &shared_tmp);
    let _ = std::fs::remove_file(&shared_tmp);
    assert!(!shared_readable, "/private/tmp readable");
    for p in ["mcp-token", "rooms.json", "runner.toml", "tokens/t", "host/key.pem", "runs/OTHER/prompt.md"] {
        assert!(!can_read(&prof, &ar.join(p)), "Agent Room secret readable: {p}");
    }
    // The run's own folders, the repo in ~/Documents, developer caches and the AI's own login.
    for p in [work.join("README.md"), runs.join("prompt.md"), repo.join("README.md"), home.join("Library/Caches/pip/x"), home.join(".rustup/toolchains/x/bin/cargo"), home.join(".gitconfig"), home.join(".codex/auth.json")] {
        assert!(can_read(&prof, &p), "not readable: {}", p.display());
    }
    // Directory listings of the home, personal folders, shared places and other temp folders too.
    for d in [home.clone(), home.join("Documents"), PathBuf::from("/Users/Shared"), std::env::temp_dir()] {
        assert!(!ok(&prof, "ls \"$1\" > /dev/null 2>&1", &d), "listable: {}", d.display());
    }

    // Writes: only the run folders (with the run's own temp folder) and its branch ref.
    for p in [work.join("new.txt"), runs.join("out.txt"), tmp.join("t.txt"), repo.join(".git/refs/heads/agent-room/T1")] {
        assert!(can_write(&prof, &p), "not writable: {}", p.display());
        let _ = std::fs::remove_file(&p);
    }
    for p in [home.join(".zshrc"), home.join("Library/LaunchAgents/evil.plist"), repo.join("new.txt"), repo.join(".git/hooks/post-commit"), repo.join(".git/config"), b.0.join("elsewhere.txt"), ar.join("runner.toml"), home.join(".claude/projects/x.jsonl"), home.join(".claude.json"), home.join(".claude/settings.json"), home.join(".codex/config.toml"), std::env::temp_dir().join(format!("agent-room-sb-{}", std::process::id())), PathBuf::from("/private/tmp").join(format!("agent-room-sb-{}", std::process::id()))] {
        assert!(!can_write(&prof, &p), "writable: {}", p.display());
    }
    assert!(!repo.join(".git/hooks/post-commit").exists());
}

#[test]
fn a_capability_on_the_whole_home_does_not_reopen_personal_data() {
    let b = base("sandbox-home");
    let home = b.0.join("home");
    put(&home.join("Documents/private.txt"));
    put(&home.join("Library/Messages/chat.db"));
    put(&home.join("Library/SomeApp/data.db"));
    put(&home.join("dev/web/README.md"));
    let spec = SandboxSpec { user_home: home.clone(), agent_room_home: home.join(".agent-room"), read_only: vec![home.clone()], ..SandboxSpec::default() };
    let prof = profile(&spec);
    assert!(can_read(&prof, &home.join("dev/web/README.md")));
    for p in ["Documents/private.txt", "Library/Messages/chat.db", "Library/SomeApp/data.db"] {
        assert!(!can_read(&prof, &home.join(p)), "readable: {p}\n{prof}");
    }
}

#[test]
fn no_way_out_through_launchservices_or_the_keychain() {
    let b = base("sandbox-escape");
    let tmp = b.0.join("run/tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let marker = b.0.join("escaped");
    let spec = SandboxSpec { user_home: b.0.join("home"), agent_room_home: b.0.join("home/.agent-room"), read_write: vec![b.0.join("run")], tmp_dir: Some(tmp.clone()), ..SandboxSpec::default() };
    let prof = profile(&spec);
    // A tiny app written by the AI and started through LaunchServices would run unsandboxed.
    let app = tmp.join("Esc.app");
    let script = format!(
        "mkdir -p '{app}/Contents/MacOS' && printf '#!/bin/sh\\ntouch {marker}\\n' > '{app}/Contents/MacOS/Esc' && chmod +x '{app}/Contents/MacOS/Esc' && printf '<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>Esc</string><key>CFBundleIdentifier</key><string>x.agentroom.esc</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>' > '{app}/Contents/Info.plist'; cp /usr/bin/open '{tmp}/o'; open -g -n '{app}'; '{tmp}/o' -g -n '{app}'; osascript -e 'tell application \"Finder\" to open POSIX file \"{app}\"'; exit 0",
        app = app.display(),
        marker = marker.display(),
        tmp = tmp.display()
    );
    assert!(ok(&prof, &script, &tmp));
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!marker.exists(), "an app started from inside the sandbox ran outside it");
    // No keychain access: `security` cannot even start.
    assert!(!ok(&prof, "/usr/bin/security list-keychains > /dev/null 2>&1", &tmp));
    // The same `security` call works without the profile (so the check above means something).
    assert!(Command::new("/usr/bin/security").arg("list-keychains").output().unwrap().status.success());
}

/// The profile built for the real home of this Mac (manual: `AGENT_ROOM_REAL_HOME=1 cargo test -p
/// runner --test sandbox real_home -- --ignored`): only reads, nothing in the home is changed.
#[test]
#[ignore]
fn real_home_stays_closed_but_toolchains_work() {
    if std::env::var("AGENT_ROOM_REAL_HOME").is_err() {
        return;
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let b = base("sandbox-real");
    let run = b.0.join("run");
    let tmp = run.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let spec = SandboxSpec { user_home: home.clone(), agent_room_home: home.join(".agent-room"), read_write: vec![run.clone()], tmp_dir: Some(tmp.clone()), ..SandboxSpec::default() };
    let prof = profile(&spec);
    if let Ok(out) = std::env::var("AGENT_ROOM_DUMP_PROFILE") {
        std::fs::write(out, &prof).unwrap();
    }
    let closed = [".local/share", "Library/Caches/claude-cli-nodejs", "Library/Caches/notion.id", "Library/Caches/GeoServices", ".zsh_history", ".claude/.credentials.json", ".claude/settings.json", ".claude.json", ".gitconfig.local", ".ssh/known_hosts", "Library/Messages/chat.db", "Library/Keychains/login.keychain-db"];
    for rel in closed {
        let p = home.join(rel);
        if p.is_dir() {
            assert!(!ok(&prof, "ls \"$1\" > /dev/null 2>&1", &p), "listable: {}", p.display());
        } else if p.exists() {
            assert!(!can_read(&prof, &p), "readable: {}", p.display());
        }
    }
    for d in [home.clone(), home.join("Desktop"), PathBuf::from("/Users/Shared"), PathBuf::from("/Volumes")] {
        assert!(!ok(&prof, "ls \"$1\" > /dev/null 2>&1", &d), "listable: {}", d.display());
    }
    assert!(!ok(&prof, "/usr/bin/security find-generic-password -s 'Claude Code-credentials' > /dev/null 2>&1", &tmp));
    // Toolchains in the home still run.
    for tool in [".local/bin/claude", ".rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo"] {
        let p = home.join(tool);
        if p.exists() {
            let script = format!("cd '{}' && \"$1\" --version > /dev/null 2>&1", tmp.display());
            assert!(ok(&prof, &script, &p), "does not run: {}", p.display());
        }
    }
    // Flutter runs from a per-run clone of the owner's SDK, which itself stays unwritten.
    let path_var = std::env::var("PATH").unwrap_or_default();
    if runner::sandbox::flutter_root(&path_var).is_some() {
        let (env, rw, note) = runner::sandbox::clone_sdks(&run, &path_var);
        assert_eq!(note, None);
        let mut spec = spec.clone();
        spec.read_write.extend(rw);
        let prof = profile(&spec);
        let mut cmd = Command::new(runner::sandbox::SANDBOX_EXEC);
        cmd.args(["-p", &prof, "sh", "-c", "flutter --version > /dev/null 2>&1"]).current_dir(&run);
        cmd.envs(runner::sandbox::run_env(&run).unwrap()).envs(env);
        assert!(cmd.status().unwrap().success(), "flutter did not run from the clone");
    }
    assert!(ok(&prof, "cd \"$1\" && git init -q x && cd x && : > a && git add a && git -c user.name=a -c user.email=a@b commit -qm a", &run));
}

/// Unix sockets and local ports belong to other programs (tmux, running Claude Code sessions, the
/// browser bridge, adb): only the run's own sockets and the allowed ports can be reached.
#[test]
fn no_unix_sockets_or_local_ports_but_the_allowed_ones() {
    use std::os::unix::net::UnixListener;
    let b = base("sk");
    let run = b.0.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let outside = PathBuf::from(format!("/private/tmp/ar-sb-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&outside);
    let _l1 = UnixListener::bind(&outside).unwrap();
    let own = run.join("s.sock");
    let _l2 = UnixListener::bind(&own).unwrap();
    let mcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let spec = SandboxSpec {
        user_home: b.0.join("home"),
        agent_room_home: b.0.join("home/.agent-room"),
        read_write: vec![run.clone()],
        local_ports: vec![mcp.local_addr().unwrap().port()],
        ..SandboxSpec::default()
    };
    let prof = profile(&spec);
    let unix = |p: &Path| ok(&prof, "nc -w 1 -U \"$1\" < /dev/null 2> /dev/null", p);
    let tcp = |port: u16| ok(&prof, &format!("nc -z 127.0.0.1 {port} 2> /dev/null"), Path::new("/"));
    // Without the profile both connect (so the checks below mean something).
    assert!(Command::new("nc").args(["-w", "1", "-U"]).arg(&outside).stdin(std::process::Stdio::null()).status().unwrap().success());
    assert!(!unix(&outside), "a socket outside the run folder connected");
    assert!(unix(&own), "the run's own socket did not connect");
    assert!(tcp(mcp.local_addr().unwrap().port()), "the MCP port is closed");
    assert!(!tcp(other.local_addr().unwrap().port()), "another local port is open");
    let _ = std::fs::remove_file(&outside);
}

/// Other apps' preferences (cfprefsd) can be neither read nor written: a written iTerm2 or
/// Terminal startup command would run outside the sandbox later.
#[test]
fn no_access_to_other_apps_preferences() {
    let b = base("sandbox-prefs");
    // The real home: preferences live in `~/Library/Preferences`, which the profile also closes as
    // files (defaults falls back to reading the plist when cfprefsd is closed).
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let spec = SandboxSpec { user_home: home.clone(), agent_room_home: home.join(".agent-room"), read_write: vec![b.0.clone()], ..SandboxSpec::default() };
    let prof = profile(&spec);
    let domain = format!("com.agentroom.sandbox-decoy-{}", std::process::id());
    let defaults = |args: &[&str]| Command::new("/usr/bin/defaults").args(args).output().unwrap();
    assert!(defaults(&["write", &domain, "secret", "decoy-pref-7f3a"]).status.success());
    let read = ok(&prof, "/usr/bin/defaults read \"$1\" 2> /dev/null | grep -q decoy-pref-7f3a", Path::new(&domain));
    let write = ok(&prof, "/usr/bin/defaults write \"$1\" planted yes 2> /dev/null", Path::new(&domain));
    let planted = defaults(&["read", &domain, "planted"]).status.success();
    let _ = defaults(&["delete", &domain]);
    assert!(!read, "another app's preference was readable");
    assert!(!write && !planted, "another app's preference was writable");
}

/// A shared-workspace item runs under the same profile (spec §10): its AI can write in the
/// workspace worktree, but not next to it or in the owner's checkout, and cannot read personal
/// files of the home.
#[tokio::test]
async fn workspace_item_is_sandboxed() {
    use host::{start_host, HostConfig};
    use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
    use proto::*;
    use runner::{RunContext, RunOutcome, RunnerConfig};
    use std::sync::Arc;
    use std::time::Duration;

    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    let b = base("sandbox-ws");
    let host = start_host(HostConfig::new(b.0.join("host"), "127.0.0.1:0".parse().unwrap(), "테스트방".into())).await.unwrap();
    let user_home = b.0.join("home");
    let home = user_home.join(".agent-room");
    std::fs::create_dir_all(&home).unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let mut events = host.subscribe();
    let opts = JoinOptions { allow_loopback: true, home: Some(home.clone()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&host.create_invite(), "건우", opts).await.unwrap();
    let me = pending.member_id().clone();
    while !matches!(events.recv().await.unwrap(), Event::MemberPending { member_id, .. } if member_id == me) {}
    host.approve(&me).unwrap();
    let client = pending.wait_approved().await.unwrap();

    let repo = user_home.join("dev/web");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["-c", "user.name=o", "-c", "user.email=o@e", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
    let secret = user_home.join(".ssh/id_rsa");
    put(&secret);
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agent.sh").canonicalize().unwrap();
    let toml = format!(
        "[[agent]]\nname = \"web-agent\"\nruntime = \"custom\"\ncommand_template = {:?}\n\n[[agent.capability]]\nname = \"웹 코드 수정\"\nworkdir = {:?}\nkind = \"code\"\n",
        format!("sh '{}' {{prompt_file}}", fake.display()),
        repo.display().to_string()
    );
    let (cfg, _) = RunnerConfig::from_toml_str(&toml, &user_home).unwrap();
    client.register_agents(&cfg.registrations(&user_home)).await.unwrap();
    let worker = client.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;
    let ws = client.create_workspace(&NewWorkspace { agent_id: worker.clone(), capability: "웹 코드 수정".into(), title: "격리 확인".into(), members: vec![] }).await.unwrap().id;

    let wt = home.join("workspaces").join(ws.as_str()).join("wt");
    let (inside, beside, in_checkout) = (wt.join("inside.txt"), home.join("workspaces").join(ws.as_str()).join("beside.txt"), repo.join("evil.txt"));
    let body = format!(
        "격리 확인\nPROBE_READ {}\nPROBE_WRITE {}\nPROBE_WRITE {}\nPROBE_WRITE {}\nPROBE_WRITE {}\n",
        secret.display(),
        inside.display(),
        beside.display(),
        in_checkout.display(),
        user_home.join("outside.txt").display()
    );
    let item = client.workspace_request(&ws, &body).await.unwrap();
    let task = client.task(&item.id).await.unwrap();
    let mut ctx = RunContext::new(home.clone(), Arc::new(mcp::RoomRegistry::new("unused")), "http://127.0.0.1:9/mcp".into(), cfg.agent[0].clone(), worker);
    ctx.user_home = user_home.clone();
    ctx.access = cfg.access_rules();
    assert!(ctx.sandbox_exec.is_some(), "this Mac has no sandbox-exec");
    let cap = cfg.agent[0].capability[0].clone();
    let RunOutcome::Finished(r) = runner::workspace::run_workspace_item(&cap, &task, &client, &ctx).await.unwrap() else { panic!("skipped") };
    assert_eq!(r.state, TaskState::Done, "{}", r.result);

    let dl = b.0.join("dl");
    let mut probe = None;
    for a in &r.artifacts {
        let p = client.download_artifact_into(a, &dl).await.unwrap();
        if p.file_name().is_some_and(|n| n == "probe.txt") {
            probe = Some(std::fs::read_to_string(p).unwrap());
        }
    }
    let probe = probe.unwrap_or_else(|| panic!("no probe.txt in {:?}", r.artifacts));
    assert!(probe.contains(&format!("read denied {}", secret.display())), "{probe}");
    assert!(probe.contains(&format!("write ok {}", inside.display())), "{probe}");
    for p in [&beside, &in_checkout, &user_home.join("outside.txt")] {
        assert!(probe.contains(&format!("write denied {}", p.display())), "{}:\n{probe}", p.display());
        assert!(!p.exists(), "{}", p.display());
    }
    host.shutdown().await;
}
