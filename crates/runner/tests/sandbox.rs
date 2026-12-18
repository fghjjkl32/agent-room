//! The Seatbelt profile on this Mac (spec §12.6): a child process under it cannot read the owner's
//! personal data or write outside its run folders. Uses a fake home under `CARGO_TARGET_TMPDIR`
//! (not a system temp folder, which the profile leaves writable). macOS only.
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
    ok(profile, ": > \"$1\" 2> /dev/null", p)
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
        "Work/private/plan.txt",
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
    put(&home.join("Library/Keychains/login.keychain-db"));
    put(&home.join(".claude/settings.json"));
    std::fs::create_dir_all(repo.join(".git/hooks")).unwrap();

    let spec = SandboxSpec {
        user_home: home.clone(),
        agent_room_home: ar.clone(),
        read_write: vec![work.clone(), runs.clone()],
        read_only: vec![repo.clone()],
        write_files: vec![repo.join(".git/refs/heads/agent-room/T1")],
        privacy: PrivacyCfg { extra_deny: vec!["~/Work/private".into()], ..PrivacyCfg::default() },
    };
    let prof = profile(&spec);

    for p in personal {
        assert!(!can_read(&prof, &home.join(p)), "readable: {p}\n{prof}");
    }
    for p in ["mcp-token", "rooms.json", "runner.toml", "tokens/t", "host/key.pem", "runs/OTHER/prompt.md"] {
        assert!(!can_read(&prof, &ar.join(p)), "Agent Room secret readable: {p}");
    }
    // The run's own folders, the repo in ~/Documents, developer caches and the AI's own login.
    for p in [work.join("README.md"), runs.join("prompt.md"), repo.join("README.md"), home.join("Library/Caches/pip/x"), home.join("Library/Keychains/login.keychain-db"), home.join(".claude/settings.json")] {
        assert!(can_read(&prof, &p), "not readable: {}", p.display());
    }
    // Directory listings of personal folders are closed too.
    assert!(!ok(&prof, "ls \"$1\" > /dev/null 2>&1", &home.join("Documents")));

    // Writes: only the run folders, its branch ref, temp folders and the AI's own state.
    for p in [work.join("new.txt"), runs.join("out.txt"), repo.join(".git/refs/heads/agent-room/T1"), PathBuf::from("/private/tmp").join(format!("agent-room-sb-{}", std::process::id())), home.join(".claude.json"), home.join(".claude/state.json")] {
        assert!(can_write(&prof, &p), "not writable: {}", p.display());
        let _ = std::fs::remove_file(&p);
    }
    for p in [home.join(".zshrc"), home.join("Library/LaunchAgents/evil.plist"), repo.join("new.txt"), repo.join(".git/hooks/post-commit"), repo.join(".git/config"), b.0.join("elsewhere.txt"), ar.join("runner.toml"), home.join(".claude/projects/x.jsonl")] {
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
