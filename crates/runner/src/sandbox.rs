//! OS-level walls around every AI the runner starts (spec §12.6): the AI runs under a macOS
//! Seatbelt profile (`/usr/bin/sandbox-exec -f <profile>`) that the runner writes for that one run.
//!
//! What the profile does, in order (Seatbelt applies the last rule that matches):
//! 1. everything is allowed (network, processes, the AI's own tools), except
//! 2. writing anywhere but the run's own folders (with its own TMPDIR and package caches),
//!    `/private/tmp` and `/dev`;
//! 3. reading or writing anything in the owner's home, `/Users/Shared`, `/Volumes` and the other
//!    per-user temp folders (`/private/var/folders`);
//! 4. developer toolchains in the home (`~/.rustup`, `~/.nvm`, `~/.local/bin`, …) and a few
//!    `~/Library` tool folders are opened again for reading, plus `[privacy] extra_read`;
//! 5. the run's own folders (workdir, worktree, run files) and the code repo are opened again;
//! 6. the owner's personal data is closed for good (defense in depth): personal folders, messenger
//!    / mail / browser / keychain / photo / contact / calendar data, `~/.ssh` and friends, the
//!    owner's AI setup and history (`~/.claude`, `~/.claude.json`, `~/.codex`), `[privacy]
//!    extra_deny`, and Agent Room's own secrets;
//! 7. only the exact run folders inside those are opened again (folders above them may be
//!    `stat`ed), then any personal location inside a reopened folder is closed once more;
//! 8. no keychain (`/usr/bin/security`, the security server), no Apple Events, clipboard,
//!    Spotlight or LaunchServices (`open` would start an app outside the sandbox), and no Unix
//!    sockets in the home, Docker's socket or the SSH agent.
//!
//! The AI CLIs therefore never see the owner's own Claude / Codex setup: Claude logs in with a
//! token from `claude setup-token` passed in `CLAUDE_CODE_OAUTH_TOKEN` (inference only: no
//! claude.ai connectors), codex reads only `~/.codex/auth.json`.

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
    // The owner's own AI setup and history: logins, MCP tokens (`.credentials.json`), settings,
    // hooks and conversations.
    ".claude",
    ".claude.json",
    ".codex",
    // Developer-tool logins.
    ".cargo/credentials.toml",
    ".cargo/credentials",
    ".docker",
    ".kube",
    ".netrc",
    ".git-credentials",
    ".npmrc",
];

/// Folders in the home that developer tools read (toolchains, SDKs, read-only package caches).
/// The rest of the home is closed; `[privacy] extra_read` adds more (never a personal location).
pub const HOME_READABLE: &[&str] = &[
    ".local/bin",
    ".local/share/claude",
    ".rustup",
    ".cargo/bin",
    ".cargo/registry",
    ".cargo/git",
    ".nvm",
    ".volta",
    ".fnm",
    ".bun",
    ".deno",
    ".pyenv",
    ".rbenv",
    ".sdkman",
    ".asdf",
    ".local/share/mise",
    ".jenv",
    "fvm",
    ".fvm",
    "flutter",
    "go",
    ".npm",
    ".pub-cache",
    ".gradle/caches",
    ".gradle/wrapper",
    ".m2/repository",
    ".gitconfig",
    ".gitignore_global",
    ".config/git",
    // Named tool caches only: the rest of `~/Library/Caches` holds app data (mail and MCP logs,
    // notes, iCloud, wallet).
    "Library/Caches/Homebrew",
    "Library/Caches/pip",
    "Library/Caches/pypoetry",
    "Library/Caches/CocoaPods",
    "Library/Caches/org.swift.swiftpm",
    "Library/Caches/node-gyp",
    "Library/Caches/ms-playwright",
    "Library/Caches/flutter_engine",
    "Library/Caches/JetBrains",
    "Library/Caches/JNA",
    "Library/Caches/go-build",
    "Library/Caches/Yarn",
    "Library/Caches/deno",
    "Library/Caches/typescript",
    "Library/Caches/electron",
    "Library/Caches/electron-builder",
    "Library/Caches/Cypress",
    "Library/Caches/Mozilla.sccache",
    "Library/Caches/ccache",
    "Library/Caches/bazel",
    "Library/Caches/main.kts.compiled.cache",
    "Library/Caches/org.graalvm.polyglot",
    "Library/Caches/com.apple.dt.Xcode",
    "Library/Caches/com.apple.dt.xcodebuild",
    "Library/Caches/com.apple.python",
    "Library/Developer",
    "Library/Android",
    "Library/pnpm",
    "Library/org.swift.swiftpm",
    "Library/Python",
    "Library/Java",
    "Library/Fonts",
];

/// Per-run package caches (relative to the run's `cache` folder) and the variables that point the
/// tools there, so no AI writes into the owner's global caches (which later builds outside the
/// sandbox would run).
pub const CACHE_ENV: &[(&str, &str)] = &[
    ("npm_config_cache", "npm"),
    ("npm_config_store_dir", "pnpm"),
    ("YARN_CACHE_FOLDER", "yarn"),
    ("PIP_CACHE_DIR", "pip"),
    ("GOCACHE", "go-build"),
    ("GOMODCACHE", "go-mod"),
    ("GRADLE_USER_HOME", "gradle"),
    ("PUB_CACHE", "pub"),
    ("CARGO_HOME", "cargo"),
    ("CLANG_MODULE_CACHE_PATH", "clang-modules"),
];

/// The only system services (mach-lookup) an AI may reach: enough for Claude Code, git, node,
/// npm, curl, python, cargo, cc, swiftc and java (checked on macOS 26). Everything else (the
/// keychain, clipboard, LaunchServices, other apps) is closed.
pub const MACH_SERVICES: &[&str] = &[
    "com.apple.system.notification_center",
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.opendirectoryd.membership",
    "com.apple.system.DirectoryService.libinfo_v1",
    "com.apple.system.logger",
    "com.apple.logd",
    "com.apple.diagnosticd",
    "com.apple.analyticsd",
    "com.apple.trustd",
    "com.apple.trustd.agent",
    "com.apple.SystemConfiguration.configd",
    "com.apple.SystemConfiguration.DNSConfiguration",
    "com.apple.mDNSResponder",
    "com.apple.dnssd.service",
    "com.apple.networkd",
    "com.apple.nsurlsessiond",
    "com.apple.cfprefsd.daemon",
    "com.apple.cfprefsd.agent",
    "com.apple.xpc.activity.unmanaged",
];

/// Folders in the owner's `PATH` inside the home (SDKs installed anywhere, e.g.
/// `~/development/flutter/bin` → `~/development/flutter`), opened for reading so the AI can run
/// the same tools. Never the home itself; personal locations stay closed.
pub fn path_roots(user_home: &Path, path_var: &str) -> Vec<PathBuf> {
    let home = resolve(user_home);
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(path_var).filter(|d| d.is_absolute()) {
        let dir = resolve(&dir);
        if !dir.starts_with(&home) || dir == home {
            continue;
        }
        let root = match dir.parent() {
            Some(parent) if dir.file_name().is_some_and(|n| n == "bin") && parent != home => parent.to_path_buf(),
            _ => dir.clone(),
        };
        if !out.contains(&root) {
            out.push(root);
        }
    }
    out
}

/// Agent Room's own secrets inside its home (same list as the Claude deny rules, R24).
pub const AGENT_ROOM_SECRETS: &[&str] = &["mcp-token", "rooms.json", "runner.toml", "lending-usage.json", "claude-token", "tokens", "runs", "host"];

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
    /// The run's own temp folder (`TMPDIR`), inside one of `read_write`.
    pub tmp_dir: Option<PathBuf>,
    /// Local ports (`localhost`) the AI may connect to: the Agent Room MCP port.
    pub local_ports: Vec<u16>,
    pub privacy: PrivacyCfg,
}

/// The port of a local URL (`http://127.0.0.1:4321/mcp` → 4321), for [`SandboxSpec::local_ports`].
pub fn local_port(url: &str) -> Option<u16> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next()?;
    let host_port = authority.rsplit('@').next()?;
    host_port.rsplit_once(':')?.1.parse().ok()
}

/// Environment that points temp files and package caches into the run folder `run_files`
/// (`<run>/tmp`, `<run>/cache/<tool>`), creating the folders.
pub fn run_env(run_files: &Path) -> std::io::Result<Vec<(String, String)>> {
    let tmp = run_files.join("tmp");
    std::fs::create_dir_all(&tmp)?;
    // Claude Code keeps its own temp files in `/tmp/claude-<uid>` unless told otherwise.
    let config = run_files.join("config");
    std::fs::create_dir_all(&config)?;
    let mut env = vec![
        ("TMPDIR".to_string(), format!("{}/", tmp.display())),
        ("CLAUDE_CODE_TMPDIR".to_string(), tmp.display().to_string()),
        // Tools keep their settings in the run folder (`~/.config` is closed): Flutter needs this,
        // and without analytics it does not write `~/.dart-tool` either.
        ("XDG_CONFIG_HOME".to_string(), config.display().to_string()),
        ("FLUTTER_SUPPRESS_ANALYTICS".to_string(), "true".to_string()),
    ];
    for (k, sub) in CACHE_ENV {
        let d = run_files.join("cache").join(sub);
        std::fs::create_dir_all(&d)?;
        env.push((k.to_string(), d.display().to_string()));
    }
    Ok(env)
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
    let mut rw: Vec<PathBuf> = spec.read_write.iter().map(|p| resolve(p)).collect();
    rw.extend(spec.tmp_dir.iter().map(|p| resolve(p)));
    let ro: Vec<PathBuf> = spec.read_only.iter().map(|p| resolve(p)).collect();
    let files: Vec<PathBuf> = spec.write_files.iter().map(|p| resolve(p)).collect();
    let extra_write = privacy_paths(&spec.privacy.extra_write, &spec.user_home, false);
    let extra_read = privacy_paths(&spec.privacy.extra_read, &spec.user_home, false);
    let extra_deny = privacy_paths(&spec.privacy.extra_deny, &spec.user_home, true);

    let mut closed: Vec<PathBuf> = PERSONAL.iter().map(|x| home.join(x)).collect();
    closed.extend(extra_deny);
    closed.extend(AGENT_ROOM_SECRETS.iter().map(|x| ar.join(x)));
    let shut = [home.clone(), PathBuf::from("/Users/Shared"), PathBuf::from("/Volumes"), PathBuf::from("/private/var/folders"), PathBuf::from("/private/tmp"), PathBuf::from("/private/var/tmp")];
    let path_var = std::env::var("PATH").unwrap_or_default();
    let readable: Vec<PathBuf> = HOME_READABLE.iter().map(|x| home.join(x)).chain(extra_read).chain(path_roots(&home, &path_var)).collect();
    let codex_auth = home.join(".codex/auth.json");

    let mut writable = vec![PathBuf::from("/dev")];
    writable.extend(rw.iter().cloned());
    writable.extend(extra_write.iter().cloned());
    let mut rw_open = rw.clone();
    rw_open.extend(extra_write);

    let mut p = String::from("(version 1)\n(allow default)\n");
    p.push_str("; 2. writes only in the run's folders and /dev\n");
    p.push_str("(deny file-write*)\n");
    // `xcrun` keeps a cache file in the per-user temp folder whatever TMPDIR says.
    let user_tmp = resolve(&std::env::temp_dir());
    p.push_str(&format!("(allow file-write*{} (regex {}))\n", subpaths(&writable), prefix_regex(&user_tmp.join("xcrun_db"))));
    p.push_str("; 3. the owner's home, shared folders, volumes and the shared temp folders\n");
    p.push_str(&format!("(deny file-read* file-write*{})\n", subpaths(&shut)));
    p.push_str(&format!("(allow file-read* file-write* (regex {}))\n", prefix_regex(&user_tmp.join("xcrun_db"))));
    // clang looks at (`stat`s) paths in /tmp; nothing there can be listed or read.
    p.push_str("(allow file-read-metadata (subpath \"/private/tmp\"))\n");
    p.push_str("; 4. developer toolchains (read only)\n");
    p.push_str(&format!("(allow file-read*{})\n", subpaths(&readable)));
    p.push_str("; 5. the run's own folders and the code repo\n");
    if !ro.is_empty() {
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&ro)));
    }
    p.push_str(&format!("(allow file-read* file-write*{})\n", subpaths(&rw_open)));
    if !files.is_empty() {
        let lits: String = files.iter().map(|f| format!(" (literal {})", lit(f))).collect();
        p.push_str(&format!("(allow file-read* file-write*{lits})\n"));
    }
    p.push_str("; 6. personal data, the owner's AI setup and Agent Room secrets\n");
    p.push_str(&format!("(deny file-read* file-write*{})\n", subpaths(&closed)));
    p.push_str("; 7. run folders inside a closed folder, then personal data inside those again\n");
    let ro_inside: Vec<PathBuf> = ro.iter().filter(|r| closed.iter().any(|c| strictly_inside(r, c))).cloned().collect();
    let rw_inside: Vec<PathBuf> = rw.iter().filter(|r| closed.iter().any(|c| strictly_inside(r, c))).cloned().collect();
    if !ro_inside.is_empty() {
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&ro_inside)));
    }
    if !rw_inside.is_empty() {
        p.push_str(&format!("(allow file-read* file-write*{})\n", subpaths(&rw_inside)));
    }
    let file_inside: Vec<&PathBuf> = files.iter().filter(|f| closed.iter().any(|c| f.starts_with(c))).collect();
    if !file_inside.is_empty() {
        let lits: String = file_inside.iter().map(|f| format!(" (literal {})", lit(f))).collect();
        p.push_str(&format!("(allow file-read* file-write*{lits})\n"));
    }
    // Codex reads its login from the file linked into the run's CODEX_HOME and refreshes it there.
    p.push_str(&format!("(allow file-read* file-write* (regex {}))\n", prefix_regex(&codex_auth)));
    // Tools resolve paths component by component (git: "Invalid path '~/Documents'"), so the
    // folders above a reopened path may be looked at (`stat`), never listed or read.
    let mut above: Vec<PathBuf> = Vec::new();
    let roots: Vec<&PathBuf> = closed.iter().chain(shut.iter()).collect();
    let xcrun = user_tmp.join("xcrun_db");
    for r in ro.iter().chain(&rw).chain(&readable).chain([&codex_auth, &xcrun]) {
        let mut a = r.parent();
        while let Some(dir) = a {
            if !roots.iter().any(|c| dir.starts_with(c)) {
                break;
            }
            if !above.iter().any(|x| x == dir) {
                above.push(dir.to_path_buf());
            }
            a = dir.parent();
        }
    }
    if !above.is_empty() {
        let lits: String = above.iter().map(|d| format!(" (literal {})", lit(d))).collect();
        p.push_str(&format!("(allow file-read-metadata{lits})\n"));
    }
    let mut reopened: Vec<PathBuf> = ro.clone();
    reopened.extend(rw.iter().cloned());
    reopened.extend(readable.iter().cloned());
    if reopened.iter().any(|r| home.starts_with(r)) {
        // A run folder holds the whole home (e.g. a capability on `~`): app data stays closed.
        p.push_str(&format!("(deny file-read* file-write* (subpath {}))\n", lit(&home.join("Library"))));
        p.push_str(&format!("(allow file-read*{})\n", subpaths(&readable.iter().filter(|r| r.starts_with(home.join("Library"))).cloned().collect::<Vec<_>>())));
    }
    let again: Vec<PathBuf> = closed.iter().filter(|c| reopened.iter().any(|r| strictly_inside(c, r))).cloned().collect();
    if !again.is_empty() {
        p.push_str(&format!("(deny file-read* file-write*{})\n", subpaths(&again)));
    }
    p.push_str("; 8. no keychain, other apps, clipboard, Spotlight, LaunchServices, sockets or local ports\n");
    p.push_str("(deny process-exec (literal \"/usr/bin/security\") (literal \"/usr/bin/open\") (literal \"/usr/bin/osascript\"))\n");
    p.push_str("(deny appleevent-send)\n");
    p.push_str("(deny mach-lookup)\n");
    let services: String = MACH_SERVICES.iter().map(|m| format!(" (global-name \"{m}\")")).collect();
    p.push_str(&format!("(allow mach-lookup{services})\n"));
    // No Unix sockets (tmux, running Claude Code sessions, the browser bridge, Docker, the SSH
    // agent) except name lookups and sockets the run made in its own folders.
    p.push_str("(deny network-outbound (remote unix-socket))\n");
    let own: String = rw.iter().map(|d| format!(" (remote unix-socket (path-regex {}))", prefix_regex(&d.join("")))).collect();
    p.push_str(&format!("(allow network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")){own})\n"));
    // No local ports (adb, IDEs, other apps) except the Agent Room MCP and `[privacy] local_ports`.
    p.push_str("(deny network-outbound (remote ip \"localhost:*\"))\n");
    let ports: Vec<u16> = spec.local_ports.iter().chain(&spec.privacy.local_ports).copied().collect();
    if !ports.is_empty() {
        let allow: String = ports.iter().map(|port| format!(" (remote ip \"localhost:{port}\")")).collect();
        p.push_str(&format!("(allow network-outbound{allow})\n"));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdk_folders_on_the_path_are_opened_but_never_the_home() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().canonicalize().unwrap();
        let path = format!("/usr/bin:{h}/development/flutter/bin:{h}/bin:{h}/.rbenv/shims:{h}:relative/bin", h = home.display());
        assert_eq!(path_roots(&home, &path), vec![home.join("development/flutter"), home.join("bin"), home.join(".rbenv/shims")]);
    }

    #[test]
    fn local_ports_come_from_the_mcp_url() {
        assert_eq!(local_port("http://127.0.0.1:4321/mcp"), Some(4321));
        assert_eq!(local_port("http://[::1]:80/"), Some(80));
        assert_eq!(local_port("http://localhost/mcp"), None);
    }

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
            ..SandboxSpec::default()
        };
        let p = profile(&spec);
        assert!(p.contains("(deny file-read* file-write* (subpath \"/Users/x\")"), "the whole home is closed: {p}");
        let deny = p.find("; 6.").unwrap();
        assert!(p[deny..].contains("(subpath \"/Users/x/Library/Messages\")"));
        assert!(p[deny..].contains("(subpath \"/Users/x/.agent-room/runs\")"));
        assert!(p[deny..].contains("(subpath \"/Users/x/.claude\")") && p[deny..].contains("(subpath \"/Users/x/.claude.json\")"));
        let reopen = p.find("; 7.").unwrap();
        assert!(p[reopen..].contains("(allow file-read* (subpath \"/Users/x/Documents/web\"))"), "{p}");
        assert!(p[reopen..].contains("(allow file-read* file-write* (subpath \"/Users/x/.agent-room/runs/t1\"))"), "{p}");
        let section7 = &p[reopen..p.find("; 8.").unwrap()];
        assert!(!section7.contains("worktrees/t1"), "not inside a closed folder: {p}");
    }

    #[test]
    fn a_reopened_home_closes_personal_data_again() {
        let spec = SandboxSpec { user_home: "/Users/x".into(), agent_room_home: "/Users/x/.agent-room".into(), read_only: vec!["/Users/x".into()], ..SandboxSpec::default() };
        let p = profile(&spec);
        let again = &p[p.find("; 7.").unwrap()..];
        assert!(again.contains("(deny file-read* file-write* (subpath \"/Users/x/Desktop\")"), "{p}");
    }
}
