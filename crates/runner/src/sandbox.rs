//! OS-level walls around every AI the runner starts (spec §12.6): the AI runs under a macOS
//! Seatbelt profile (`/usr/bin/sandbox-exec -f <profile>`) that the runner writes for that one run.
//!
//! What the profile does, in order (Seatbelt applies the last rule that matches):
//! 1. everything is allowed (network, processes, the AI's own tools), except
//! 2. writing anywhere but the run's own folders, temp folders, `/dev` and the AI CLIs' state;
//! 3. reading or writing `~/Library` (app data of every app). A few developer-tool folders in it
//!    (`Caches`, `Developer`, `Android`, ...) stay readable;
//! 4. the run's own folders (workdir, worktree, run files) and the code repo are opened again,
//!    even when they lie inside a denied folder (e.g. a repo in `~/Documents`);
//! 5. the owner's personal data is closed for good: personal folders, messenger / mail / browser
//!    / keychain / photo / contact / calendar data, `~/.ssh` and friends, the owner's AI chat
//!    history, `[privacy] extra_deny`, and Agent Room's own secrets;
//! 6. only the exact run folders inside those are opened again, then any personal location inside
//!    a reopened folder is closed once more;
//! 7. Apple Events (scripting other apps), the clipboard and Spotlight queries are refused.
//!
//! The login keychain file stays readable: Claude Code reads its login from it. Its items are
//! still guarded by the keychain's own access lists (other apps' passwords ask the owner).

use crate::config::{expand_tilde, PrivacyCfg};
use std::path::{Path, PathBuf};

/// The Seatbelt launcher on macOS.
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Personal data, relative to the user's home. Never readable or writable by an AI, and never
/// reopened by `[privacy]` settings (spec §12.6).
pub const PERSONAL: &[&str] = &[
    // Personal documents and media.
    "Desktop",
    "Documents",
    "Downloads",
    "Pictures",
    "Movies",
    "Music",
    // Messengers, mail, browsers, keychains, photos, contacts, calendars, iCloud Drive.
    "Library/Messages",
    "Library/Mail",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Application Support",
    "Library/Cookies",
    "Library/Keychains",
    "Library/Safari",
    "Library/Calendars",
    "Library/Reminders",
    "Library/Contacts",
    "Library/Mobile Documents",
    "Library/CloudStorage",
    "Library/Photos",
    "Library/Accounts",
    "Library/IdentityServices",
    "Library/Passes",
    "Library/Finance",
    "Library/HTTPStorages",
    "Library/WebKit",
    "Library/Biome",
    "Library/Suggestions",
    "Library/PersonalizationPortrait",
    "Library/Metadata",
    "Library/Shortcuts",
    "Library/Sharing",
    "Library/Saved Application State",
    "Library/Autosave Information",
    "Library/Daemon Containers",
    "Library/Preferences",
    // Browser and messenger caches (cached pages, images, attachments).
    "Library/Caches/Google",
    "Library/Caches/com.google.Chrome",
    "Library/Caches/com.apple.Safari",
    "Library/Caches/Firefox",
    "Library/Caches/Mozilla",
    "Library/Caches/company.thebrowser.Browser",
    "Library/Caches/Arc",
    "Library/Caches/com.microsoft.edgemac",
    "Library/Caches/Microsoft Edge",
    "Library/Caches/Naver",
    "Library/Caches/com.naver.Whale",
    "Library/Caches/com.kakao.KakaoTalkMac",
    "Library/Caches/com.tinyspeck.slackmacgap",
    "Library/Caches/com.hnc.Discord",
    "Library/Caches/ru.keepcoder.Telegram",
    "Library/Caches/com.apple.mail",
    "Library/Caches/com.apple.Messages",
    // Keys and logins of the owner.
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    // The owner's own conversations with AI tools.
    ".claude/projects",
    ".claude/history.jsonl",
    ".claude/file-history",
    ".claude/paste-cache",
    ".claude/shell-snapshots",
    ".claude/session-env",
    ".claude/sessions",
    ".claude/todos",
    ".claude/plans",
    ".claude/tasks",
    ".claude/teams",
    ".claude/backups",
    ".claude/debug",
    ".claude/downloads",
    ".claude/jobs",
    ".codex/sessions",
    ".codex/history.jsonl",
    ".codex/log",
];

/// Folders in `~/Library` that developer tools read (SDKs, toolchains, package caches). The rest
/// of `~/Library` is closed; `[privacy] extra_read` adds more (never a personal location).
pub const LIBRARY_READABLE: &[&str] = &["Library/Caches", "Library/Developer", "Library/Android", "Library/pnpm", "Library/org.swift.swiftpm", "Library/Python", "Library/Java", "Library/Fonts"];

/// Agent Room's own secrets inside its home (same list as the Claude deny rules, R24).
pub const AGENT_ROOM_SECRETS: &[&str] = &["mcp-token", "rooms.json", "runner.toml", "lending-usage.json", "tokens", "runs", "host"];

/// What one run may touch.
#[derive(Debug, Clone, Default)]
pub struct SandboxSpec {
    /// The PC owner's home (`~`).
    pub user_home: PathBuf,
    /// Agent Room home.
    pub agent_room_home: PathBuf,
    /// Folders the AI reads and writes (workdir, worktree, this run's files).
    pub read_write: Vec<PathBuf>,
    /// Folders the AI only reads (the code repo and its git dir).
    pub read_only: Vec<PathBuf>,
    /// Single files the AI may write (the git refs of its own branch).
    pub write_files: Vec<PathBuf>,
    pub privacy: PrivacyCfg,
}

/// Whether runs can be sandboxed on this PC.
pub fn available() -> Option<PathBuf> {
    let p = Path::new(SANDBOX_EXEC);
    (cfg!(target_os = "macos") && p.is_file()).then(|| p.to_path_buf())
}

/// The canonical form of a path that may not exist yet: the nearest existing ancestor is resolved
/// (Seatbelt matches resolved paths: `/tmp` is `/private/tmp`), the rest is appended.
pub fn resolve(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    let mut rest = Vec::new();
    let mut cur = p;
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            rest.push(name.to_os_string());
        }
        if let Ok(c) = parent.canonicalize() {
            let mut out = c;
            for n in rest.iter().rev() {
                out.push(n);
            }
            return out;
        }
        cur = parent;
    }
    p.to_path_buf()
}

/// A Seatbelt string literal.
fn lit(p: &Path) -> String {
    let s = p.to_string_lossy();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A Seatbelt regex literal matching the path and anything that starts with it (`.claude.json`,
/// `.claude.json.lock`, `.claude.json.tmp.123`).
fn prefix_regex(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::from("#\"^");
    for c in s.chars() {
        if "\\.^$|()[]{}*+?\"".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn subpaths(ps: &[PathBuf]) -> String {
    ps.iter().map(|p| format!(" (subpath {})", lit(p))).collect()
}

/// Whether `inner` lies strictly inside `outer`.
fn strictly_inside(inner: &Path, outer: &Path) -> bool {
    inner != outer && inner.starts_with(outer)
}

/// Personal locations from `[privacy] extra_*` must be absolute or `~/…`; `extra_read` may not
/// reopen a built-in personal location. Returns Korean warnings for entries that were dropped.
pub fn check_privacy(p: &PrivacyCfg, user_home: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    let personal: Vec<PathBuf> = PERSONAL.iter().map(|x| user_home.join(x)).collect();
    for (key, list) in [("extra_deny", &p.extra_deny), ("extra_read", &p.extra_read), ("extra_write", &p.extra_write)] {
        for e in list {
            let path = expand_tilde(Path::new(e), user_home);
            if !path.is_absolute() {
                warnings.push(format!("[privacy] {key} 의 '{e}' 는 / 나 ~/ 로 시작하는 경로가 아니라 무시합니다."));
                continue;
            }
            if key != "extra_deny" && personal.iter().any(|q| path.starts_with(q) || q.starts_with(&path)) {
                warnings.push(format!("[privacy] {key} 의 '{e}' 는 개인 정보 위치와 겹쳐 무시합니다. 개인 정보 위치는 열 수 없습니다."));
            }
        }
    }
    warnings
}

/// Usable `[privacy]` paths of one kind: absolute, resolved, and (except for `extra_deny`) not
/// overlapping a personal location.
fn privacy_paths(list: &[String], user_home: &Path, may_overlap_personal: bool) -> Vec<PathBuf> {
    let personal: Vec<PathBuf> = PERSONAL.iter().map(|x| user_home.join(x)).collect();
    list.iter()
        .map(|e| expand_tilde(Path::new(e), user_home))
        .filter(|p| p.is_absolute())
        .filter(|p| may_overlap_personal || !personal.iter().any(|q| p.starts_with(q) || q.starts_with(p)))
        .map(|p| resolve(&p))
        .collect()
}

/// The Seatbelt profile for one run.
pub fn profile(spec: &SandboxSpec) -> String {
    let home = resolve(&spec.user_home);
    let ar = resolve(&spec.agent_room_home);
    let rw: Vec<PathBuf> = spec.read_write.iter().map(|p| resolve(p)).collect();
    let ro: Vec<PathBuf> = spec.read_only.iter().map(|p| resolve(p)).collect();
    let files: Vec<PathBuf> = spec.write_files.iter().map(|p| resolve(p)).collect();
    let extra_write = privacy_paths(&spec.privacy.extra_write, &spec.user_home, false);
    let extra_read = privacy_paths(&spec.privacy.extra_read, &spec.user_home, false);
    let extra_deny = privacy_paths(&spec.privacy.extra_deny, &spec.user_home, true);

    let mut closed: Vec<PathBuf> = PERSONAL.iter().map(|x| home.join(x)).collect();
    closed.extend(extra_deny);
    closed.extend(AGENT_ROOM_SECRETS.iter().map(|x| ar.join(x)));
    let library_readable: Vec<PathBuf> = LIBRARY_READABLE.iter().map(|x| home.join(x)).chain(extra_read).collect();

    let mut writable = vec![PathBuf::from("/private/tmp"), PathBuf::from("/private/var/folders"), PathBuf::from("/dev"), home.join(".claude")];
    writable.extend(rw.iter().cloned());
    writable.extend(extra_write.iter().cloned());

    let mut p = String::from("(version 1)\n(allow default)\n");
    p.push_str("; 2. writes only in the run's folders, temp folders and the AI CLIs' state\n");
    p.push_str("(deny file-write*)\n");
    // Claude Code rewrites `~/.claude.json` through temp files next to it; codex refreshes its
    // login in `~/.codex/auth.json` (linked into the run's CODEX_HOME).
    p.push_str(&format!(
        "(allow file-write*{} (regex {}) (regex {}))\n",
        subpaths(&writable),
        prefix_regex(&home.join(".claude.json")),
        prefix_regex(&home.join(".codex/auth.json"))
    ));
    if !files.is_empty() {
        let lits: String = files.iter().map(|f| format!(" (literal {})", lit(f))).collect();
        p.push_str(&format!("(allow file-write*{lits})\n"));
    }
    p.push_str("; 3. app data in ~/Library, except developer-tool folders\n");
    p.push_str(&format!("(deny file-read* file-write* (subpath {}))\n", lit(&home.join("Library"))));
    p.push_str(&format!("(allow file-read*{})\n", subpaths(&library_readable)));
    p.push_str("; 4. the run's own folders and the code repo\n");
    let mut reopened: Vec<PathBuf> = ro.clone();
    if !ro.is_empty() {
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&ro)));
    }
    let mut rw_open = rw.clone();
    rw_open.extend(extra_write);
    if !rw_open.is_empty() {
        p.push_str(&format!("(allow file-read* file-write*{})\n", subpaths(&rw_open)));
    }
    p.push_str("; 5. personal data and Agent Room secrets\n");
    p.push_str(&format!("(deny file-read* file-write*{})\n", subpaths(&closed)));
    p.push_str("; 6. run folders inside a closed folder, then personal data inside those again\n");
    let ro_inside: Vec<PathBuf> = ro.iter().filter(|r| closed.iter().any(|c| strictly_inside(r, c))).cloned().collect();
    let rw_inside: Vec<PathBuf> = rw.iter().filter(|r| closed.iter().any(|c| strictly_inside(r, c))).cloned().collect();
    if !ro_inside.is_empty() {
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&ro_inside)));
    }
    if !rw_inside.is_empty() {
        p.push_str(&format!("(allow file-read* file-write*{})\n", subpaths(&rw_inside)));
    }
    // Tools resolve paths component by component (git: "Invalid path '~/Documents'"), so the
    // folders above a reopened one may be looked at (`stat`), never listed or read.
    let mut above: Vec<PathBuf> = Vec::new();
    for r in ro_inside.iter().chain(&rw_inside) {
        for c in closed.iter().filter(|c| strictly_inside(r, c)) {
            let mut a = r.parent();
            while let Some(dir) = a {
                if !dir.starts_with(c) {
                    break;
                }
                if !above.iter().any(|x| x == dir) {
                    above.push(dir.to_path_buf());
                }
                a = dir.parent();
            }
        }
    }
    if !above.is_empty() {
        let lits: String = above.iter().map(|d| format!(" (literal {})", lit(d))).collect();
        p.push_str(&format!("(allow file-read-metadata{lits})\n"));
    }
    let file_inside: Vec<&PathBuf> = files.iter().filter(|f| closed.iter().any(|c| f.starts_with(c))).collect();
    if !file_inside.is_empty() {
        let lits: String = file_inside.iter().map(|f| format!(" (literal {})", lit(f))).collect();
        p.push_str(&format!("(allow file-read* file-write*{lits})\n"));
    }
    reopened.extend(rw.iter().cloned());
    let library = home.join("Library");
    if reopened.iter().any(|r| strictly_inside(&library, r)) {
        // A run folder holds the whole `~/Library` (e.g. a capability on `~`): close it again.
        p.push_str(&format!("(deny file-read* file-write* (subpath {}))\n", lit(&library)));
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&library_readable)));
    }
    let again: Vec<PathBuf> = closed.iter().filter(|c| reopened.iter().any(|r| strictly_inside(c, r))).cloned().collect();
    if !again.is_empty() {
        p.push_str(&format!("(deny file-read* file-write*{})\n", subpaths(&again)));
    }
    // Claude Code reads its login from the login keychain (the keychain's access lists still ask
    // the owner before another app's password is given out).
    let keychains = home.join("Library/Keychains");
    p.push_str(&format!("(allow file-read* (literal {}) (literal {}))\n", lit(&keychains), lit(&keychains.join("login.keychain-db"))));
    p.push_str("; 7. no scripting other apps, no clipboard, no Spotlight queries\n");
    p.push_str("(deny appleevent-send)\n");
    p.push_str("(deny mach-lookup (global-name \"com.apple.pasteboard.1\") (global-name \"com.apple.metadata.mds\") (global-name \"com.apple.metadata.mds.legacy\"))\n");
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_regexes_are_escaped() {
        assert_eq!(lit(Path::new("/a/\"b\"\\c")), r#""/a/\"b\"\\c""#);
        assert_eq!(prefix_regex(Path::new("/Users/x/.claude.json")), r#"#"^/Users/x/\.claude\.json""#);
    }

    #[test]
    fn resolve_keeps_missing_tails() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().canonicalize().unwrap();
        assert_eq!(resolve(&d.path().join("no/such")), real.join("no/such"));
    }

    #[test]
    fn privacy_settings_cannot_reopen_personal_data() {
        let home = Path::new("/Users/x");
        let p = PrivacyCfg {
            extra_read: vec!["~/Library/Messages".into(), "~/Library/Caches/foo".into(), "~".into()],
            extra_write: vec!["~/Documents/x".into(), "~/.npm".into()],
            extra_deny: vec!["~/Work/private".into(), "rel".into()],
            ..PrivacyCfg::default()
        };
        let w = check_privacy(&p, home);
        assert_eq!(w.len(), 4, "{w:?}");
        assert_eq!(privacy_paths(&p.extra_read, home, false), vec![PathBuf::from("/Users/x/Library/Caches/foo")]);
        assert_eq!(privacy_paths(&p.extra_write, home, false), vec![PathBuf::from("/Users/x/.npm")]);
    }

    #[test]
    fn privacy_section_is_read_from_runner_toml() {
        let text = "[privacy]\nextra_deny = [\"~/Work/private\"]\nextra_read = [\"~/Library/Messages\"]\nunsafe_no_sandbox = true\n";
        let (cfg, warnings) = crate::RunnerConfig::from_toml_str(text, Path::new("/Users/x")).unwrap();
        assert_eq!(cfg.privacy.extra_deny, vec!["~/Work/private".to_string()]);
        assert!(cfg.privacy.unsafe_no_sandbox);
        assert!(warnings.iter().any(|w| w.contains("extra_read") && w.contains("개인 정보")), "{warnings:?}");
    }

    #[test]
    fn personal_data_closes_after_run_folders_open() {
        let spec = SandboxSpec {
            user_home: "/Users/x".into(),
            agent_room_home: "/Users/x/.agent-room".into(),
            read_write: vec!["/Users/x/.agent-room/worktrees/t1".into(), "/Users/x/.agent-room/runs/t1".into()],
            read_only: vec!["/Users/x/Documents/web".into()],
            write_files: vec![],
            privacy: PrivacyCfg::default(),
        };
        let p = profile(&spec);
        let deny = p.find("; 5.").unwrap();
        assert!(p[deny..].contains("(subpath \"/Users/x/Library/Messages\")"));
        assert!(p[deny..].contains("(subpath \"/Users/x/.agent-room/runs\")"));
        let reopen = p.find("; 6.").unwrap();
        assert!(p[reopen..].contains("(allow file-read* (subpath \"/Users/x/Documents/web\"))"), "{p}");
        assert!(p[reopen..].contains("(allow file-read* file-write* (subpath \"/Users/x/.agent-room/runs/t1\"))"), "{p}");
        assert!(!p[reopen..].contains("worktrees/t1"), "not inside a closed folder: {p}");
    }

    #[test]
    fn a_reopened_home_closes_personal_data_again() {
        let spec = SandboxSpec { user_home: "/Users/x".into(), agent_room_home: "/Users/x/.agent-room".into(), read_only: vec!["/Users/x".into()], ..SandboxSpec::default() };
        let p = profile(&spec);
        let again = &p[p.find("; 6.").unwrap()..];
        assert!(again.contains("(deny file-read* file-write* (subpath \"/Users/x/Desktop\")"), "{p}");
    }
}
