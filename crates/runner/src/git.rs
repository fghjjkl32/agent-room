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

async fn run_git(dir: &Path, args: &[&str], limit: Duration) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).kill_on_drop(true);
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
pub async fn origin_url(dir: &Path) -> Result<String> {
    run_git(dir, &["config", "--get", "remote.origin.url"], Duration::from_secs(10)).await.map_err(|_| anyhow!("이 저장소에는 origin 이 없습니다"))
}

/// The repository's default branch, which is the PR base. In order:
/// 1. `git symbolic-ref refs/remotes/origin/HEAD` (set by `git clone`; no network),
/// 2. `git ls-remote --symref origin HEAD` (asks the remote; locale-independent, unlike parsing the
///    "HEAD branch:" line of `git remote show origin`),
/// 3. `main`.
pub async fn default_branch(dir: &Path) -> String {
    if let Ok(r) = run_git(dir, &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"], Duration::from_secs(10)).await {
        if let Some(b) = r.strip_prefix("refs/remotes/origin/").filter(|b| !b.is_empty()) {
            return b.to_string();
        }
    }
    if let Ok(out) = run_git(dir, &["ls-remote", "--symref", "origin", "HEAD"], GIT_NETWORK_TIMEOUT).await {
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

/// `git push origin <branch>` from the worktree. Hooks never run: the AI could have written a
/// `pre-push` hook (the repo's hooks folder is shared with the worktree), and the push runs with
/// the user's credentials.
pub async fn push_branch(worktree: &Path, branch: &str) -> Result<()> {
    run_git(worktree, &["-c", "core.hooksPath=/dev/null", "push", "--no-verify", "origin", &format!("{branch}:refs/heads/{branch}")], GIT_NETWORK_TIMEOUT).await.map(|_| ())
}
