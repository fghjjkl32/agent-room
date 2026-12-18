//! Git host detection and the push step (spec §12.1). The runner never handles git passwords:
//! `git push` runs in the task's worktree and uses the user's own credentials (credential helper,
//! SSH agent). Prompts are disabled so a missing credential fails instead of hanging.

use anyhow::{anyhow, bail, Context, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// How long a push (or a remote lookup) may take before it is given up.
pub const GIT_NETWORK_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHost {
    GitHub { owner: String, repo: String },
    Bitbucket { workspace: String, repo: String },
}

/// Recognises `github.com` and `bitbucket.org` remotes in https, `ssh://` and scp-like
/// (`git@host:owner/repo.git`) forms. Anything else (other hosts, local paths, `file://`,
/// lookalike domains such as `github.com.evil.com`) gives `None`.
pub fn detect_host(remote_url: &str) -> Option<GitHost> {
    let url = remote_url.trim();
    let (host, path) = split_remote(url)?;
    let mut parts = path.trim_matches('/').split('/');
    let (a, b) = (parts.next()?, parts.next()?);
    if parts.next().is_some() || a.is_empty() {
        return None;
    }
    let repo = b.strip_suffix(".git").unwrap_or(b);
    if repo.is_empty() {
        return None;
    }
    match host.to_ascii_lowercase().as_str() {
        "github.com" => Some(GitHost::GitHub { owner: a.to_string(), repo: repo.to_string() }),
        "bitbucket.org" => Some(GitHost::Bitbucket { workspace: a.to_string(), repo: repo.to_string() }),
        _ => None,
    }
}

/// Splits a remote into (hostname, path), dropping scheme, user info and port.
fn split_remote(url: &str) -> Option<(&str, &str)> {
    let (authority, path) = if let Some((scheme, rest)) = url.split_once("://") {
        if !["http", "https", "ssh", "git"].contains(&scheme.to_ascii_lowercase().as_str()) {
            return None;
        }
        rest.split_once('/')?
    } else {
        // scp-like: [user@]host:owner/repo
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') {
            return None;
        }
        (authority, path)
    };
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    Some((host, path))
}

/// Where a git command runs: a folder, plus (for a task worktree) `--git-dir`/`--work-tree`
/// pinned to it (see [`crate::worktree::Worktree::pinned`]).
pub struct At<'a> {
    dir: &'a Path,
    pinned: Vec<String>,
}

impl<'a> From<&'a Path> for At<'a> {
    fn from(dir: &'a Path) -> At<'a> {
        At { dir, pinned: vec![] }
    }
}

impl<'a> From<&'a std::path::PathBuf> for At<'a> {
    fn from(dir: &'a std::path::PathBuf) -> At<'a> {
        At { dir, pinned: vec![] }
    }
}

impl<'a> From<&'a crate::worktree::Worktree> for At<'a> {
    fn from(wt: &'a crate::worktree::Worktree) -> At<'a> {
        At { dir: &wt.path, pinned: wt.pinned().to_vec() }
    }
}

async fn run_git(at: &At<'_>, args: &[&str], limit: Duration) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.args(crate::worktree::SAFE_GIT).arg("-C").arg(at.dir).args(&at.pinned).args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).kill_on_drop(true);
    // ssh must not wait for a password or host-key question either.
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = tokio::time::timeout(limit, cmd.output())
        .await
        .map_err(|_| anyhow!("git {} 가 {}초 안에 끝나지 않았습니다", args.first().copied().unwrap_or(""), limit.as_secs()))?
        .context("git 을 실행하지 못했습니다")?;
    if !out.status.success() {
        // Remote URLs in git's messages may carry `user:token@`.
        bail!("{}", crate::worklog::redact(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The URL `origin` is configured with (as written in the config, before `insteadOf` rewriting).
pub async fn origin_url<'a>(at: impl Into<At<'a>>) -> Result<String> {
    origin_url_of(&at.into()).await
}

/// The repository's default branch, which is the PR base. In order:
/// 1. `git symbolic-ref refs/remotes/origin/HEAD` (set by `git clone`; no network),
/// 2. `git ls-remote --symref origin HEAD` (asks the remote; locale-independent, unlike parsing the
///    "HEAD branch:" line of `git remote show origin`),
/// 3. `main`.
pub async fn default_branch<'a>(at: impl Into<At<'a>>) -> String {
    let at = at.into();
    if let Ok(r) = run_git(&at, &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"], Duration::from_secs(10)).await {
        if let Some(b) = r.strip_prefix("refs/remotes/origin/").filter(|b| !b.is_empty()) {
            return b.to_string();
        }
    }
    // Asked by URL, not remote name: a repo-local `remote.origin.uploadpack` is never run.
    let url = origin_url_of(&at).await.unwrap_or_default();
    let listed = if url.is_empty() { Err(anyhow!("no origin")) } else { run_git(&at, &["ls-remote", "--symref", &url, "HEAD"], GIT_NETWORK_TIMEOUT).await };
    if let Ok(out) = listed {
        // "ref: refs/heads/main\tHEAD"
        for line in out.lines() {
            if let Some(rest) = line.strip_prefix("ref: refs/heads/") {
                if let Some(b) = rest.split_whitespace().next().filter(|b| !b.is_empty()) {
                    return b.to_string();
                }
            }
        }
    }
    "main".to_string()
}

/// Values of `key` in the user's own git setup (system, then global config, with their
/// `[include]`/`[includeIf]` files), never the repository's.
async fn user_config_values(key: &str) -> Vec<String> {
    user_config_values_in(key, None).await
}

/// [`user_config_values`] with another home folder (tests).
async fn user_config_values_in(key: &str, home: Option<&Path>) -> Vec<String> {
    let mut values = Vec::new();
    for scope in ["--system", "--global"] {
        let mut cmd = Command::new("git");
        cmd.args(["config", scope, "--includes", "--get-all", key]).stdin(Stdio::null()).kill_on_drop(true);
        if let Some(h) = home {
            cmd.env("HOME", h).env_remove("XDG_CONFIG_HOME").current_dir(h);
        }
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
            if out.status.success() {
                values.extend(String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|h| !h.is_empty()).map(String::from));
            }
        }
    }
    values
}

/// `-c` options so a push uses only the user's own credential helpers: every helper key the
/// repository sets (`credential.helper`, `credential.<url>.helper`) is reset and refilled from
/// the system/global config. A repo-local helper is a command the AI could have chosen.
async fn credential_args(at: &At<'_>) -> Vec<String> {
    let mut keys = vec!["credential.helper".to_string()];
    for scope in ["--local", "--worktree"] {
        if let Ok(out) = run_git(at, &["config", scope, "--name-only", "--get-regexp", r"^credential\..*helper$"], Duration::from_secs(10)).await {
            for k in out.lines().map(str::trim).filter(|k| !k.is_empty()) {
                if !keys.iter().any(|x| x == k) {
                    keys.push(k.to_string());
                }
            }
        }
    }
    let mut args = Vec::new();
    for k in keys {
        args.push("-c".to_string());
        args.push(format!("{k}="));
        for v in user_config_values(&k).await {
            args.push("-c".to_string());
            args.push(format!("{k}={v}"));
        }
    }
    args
}

/// Where `origin` is pushed to as configured (`pushurl`, else `url`).
async fn origin_push_url(at: &At<'_>) -> Result<String> {
    if let Ok(u) = run_git(at, &["config", "--get", "remote.origin.pushurl"], Duration::from_secs(10)).await {
        if !u.trim().is_empty() {
            return Ok(u.trim().to_string());
        }
    }
    origin_url_of(at).await
}

async fn origin_url_of(at: &At<'_>) -> Result<String> {
    run_git(at, &["config", "--get", "remote.origin.url"], Duration::from_secs(10)).await.map_err(|_| anyhow!("이 저장소에는 origin 이 없습니다"))
}

/// Pushes `<branch>` from the worktree to origin's URL. Hooks never run: the AI could have
/// written a `pre-push` hook (the repo's hooks folder is shared with the worktree), and the push
/// runs with the user's credentials. The URL is passed directly, so repo-local
/// `remote.origin.receivepack` and similar settings are not used, and only the user's own
/// (system/global) credential helpers are, not a repo-local one.
pub async fn push_branch<'a>(at: impl Into<At<'a>>, branch: &str) -> Result<()> {
    let at = at.into();
    let url = origin_push_url(&at).await?;
    let mut args: Vec<String> = ["-c", "core.hooksPath=/dev/null"].map(String::from).to_vec();
    args.extend(credential_args(&at).await);
    args.extend(["push".into(), "--no-verify".into(), url, format!("{branch}:refs/heads/{branch}")]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git(&at, &refs, GIT_NETWORK_TIMEOUT).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn repo_local_credential_helpers_are_reset() {
        let d = tempfile::tempdir().unwrap();
        let ok = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(d.path()).args(args).status().unwrap().success());
        ok(&["init", "-q"]);
        ok(&["config", "credential.helper", "!evil"]);
        ok(&["config", "credential.https://github.com.helper", "!evil2"]);
        let args = credential_args(&d.path().into()).await;
        assert!(args.contains(&"credential.helper=".to_string()), "{args:?}");
        assert!(args.contains(&"credential.https://github.com.helper=".to_string()), "{args:?}");
        assert!(!args.iter().any(|a| a.contains("evil")), "{args:?}");
    }

    #[tokio::test]
    async fn user_helpers_from_included_files_are_found() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("helpers.inc"), "[credential]\n\thelper = included-helper\n").unwrap();
        std::fs::write(home.path().join(".gitconfig"), "[include]\n\tpath = helpers.inc\n").unwrap();
        let values = user_config_values_in("credential.helper", Some(home.path())).await;
        assert!(values.iter().any(|v| v == "included-helper"), "{values:?}");
    }
}
