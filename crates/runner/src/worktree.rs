//! One git worktree per code task (spec §12.1, R11): `<home>/worktrees/<task_id>` on branch
//! `agent-room/<task_id>`, created from the owner's current `HEAD` without touching the owner's
//! checkout. The worktree is kept after the run; Task 10 pushes it and then calls [`remove`].

use anyhow::{bail, Context, Result};
use proto::TaskId;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs git in `dir`, returning trimmed stdout; stderr goes into the error.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().context("git 을 실행하지 못했습니다")?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// `<home>/worktrees/<task_id>`.
    pub path: PathBuf,
    /// `agent-room/<task_id>`.
    pub branch: String,
    /// Commit the branch started from (for `git log/diff base..HEAD`).
    pub base: String,
    /// The owner's checkout it was made from (the capability folder).
    pub source: PathBuf,
    /// Where the AI works: `path` plus the capability folder's place inside its repo, so a
    /// capability on `repo/web` runs in `<worktree>/web`, not the whole repo.
    pub workdir: PathBuf,
}

pub fn branch_name(task: &TaskId) -> String {
    format!("agent-room/{task}")
}

/// Creates the task's worktree from `source`'s `HEAD` (replacing a stale one for the same task),
/// and keeps `agent-room-out/` and `agent-room-in/` out of git.
pub fn create(source: &Path, home: &Path, task: &TaskId) -> Result<Worktree> {
    if !proto::is_safe_id(task.as_str()) {
        bail!("작업 id '{task}' 가 올바르지 않습니다");
    }
    let base = git(source, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let root = home.join("worktrees");
    std::fs::create_dir_all(&root).with_context(|| format!("{} 를 만들지 못했습니다", root.display()))?;
    let path = root.join(task.as_str());
    let branch = branch_name(task);
    let path_s = path.to_str().context("작업 복사본 경로가 UTF-8 이 아닙니다")?;
    // Left over from an earlier attempt at the same task (its lease ran out and the host handed
    // it back): start again from the owner's current HEAD.
    if path.exists() {
        let _ = git(source, &["worktree", "remove", "--force", path_s]);
        let _ = std::fs::remove_dir_all(&path);
    }
    let _ = git(source, &["worktree", "prune"]);
    let _ = git(source, &["branch", "-D", &branch]);
    let prefix = git(source, &["rev-parse", "--show-prefix"])?;
    git(source, &["worktree", "add", "--quiet", "-b", &branch, path_s, &base])?;
    exclude_run_dirs(&path)?;
    let workdir = if prefix.is_empty() { path.clone() } else { path.join(&prefix) };
    std::fs::create_dir_all(&workdir).with_context(|| format!("{} 를 만들지 못했습니다", workdir.display()))?;
    Ok(Worktree { path, branch, base, source: source.to_path_buf(), workdir })
}

/// Adds `agent-room-out/` and `agent-room-in/` (any depth) to the repo's `info/exclude` (shared by
/// all worktrees of the repo, so the owner's checkout also ignores those folders; nothing in any
/// working tree changes).
fn exclude_run_dirs(worktree: &Path) -> Result<()> {
    let rel = git(worktree, &["rev-parse", "--git-path", "info/exclude"])?;
    let file = if Path::new(&rel).is_absolute() { PathBuf::from(rel) } else { worktree.join(rel) };
    let current = std::fs::read_to_string(&file).unwrap_or_default();
    let missing: Vec<String> = [crate::prompt::OUT_DIR, crate::prompt::IN_DIR]
        .iter()
        .map(|d| format!("{d}/"))
        .filter(|line| !current.lines().any(|l| l.trim() == line))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = current;
    for line in missing {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&line);
        text.push('\n');
    }
    std::fs::write(&file, text).with_context(|| format!("{} 를 쓰지 못했습니다", file.display()))
}

/// `git log --oneline` and `git diff --stat` of `base..HEAD`; `None` when nothing was committed.
pub fn change_summary(wt: &Worktree) -> Result<Option<String>> {
    let range = format!("{}..HEAD", wt.base);
    let log = git(&wt.path, &["log", "--oneline", &range])?;
    if log.trim().is_empty() {
        return Ok(None);
    }
    let stat = git(&wt.path, &["diff", "--stat", &range])?;
    Ok(Some(format!("커밋:\n{log}\n\n바뀐 파일:\n{stat}")))
}

/// Commits everything left uncommitted in the worktree (`git add -A`, so ignored and excluded
/// files stay out) on its branch, for an AI that cannot commit itself (codex). Uses the repo's
/// configured identity, or `Agent Room <agent-room@localhost>` if it has none. Hooks are not run
/// (the AI could have written them) and the commit is not signed (nobody is there to unlock a
/// key). Returns whether a commit was made.
pub fn commit_all(wt: &Worktree, message: &str) -> Result<bool> {
    if git(&wt.path, &["status", "--porcelain"])?.trim().is_empty() {
        return Ok(false);
    }
    git(&wt.path, &["-c", "core.hooksPath=/dev/null", "add", "-A"])?;
    if git(&wt.path, &["diff", "--cached", "--name-only"])?.trim().is_empty() {
        return Ok(false);
    }
    let mut args: Vec<&str> = vec!["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"];
    let has_identity = git(&wt.path, &["config", "user.email"]).is_ok_and(|e| !e.trim().is_empty());
    if !has_identity {
        args.extend(["-c", "user.name=Agent Room", "-c", "user.email=agent-room@localhost"]);
    }
    args.extend(["commit", "-q", "--no-verify", "-m", message]);
    git(&wt.path, &args)?;
    Ok(true)
}

/// Removes the worktree and its branch (Task 10 calls this after the PR step succeeded).
pub fn remove(wt: &Worktree) -> Result<()> {
    let path = wt.path.to_str().context("작업 복사본 경로가 UTF-8 이 아닙니다")?;
    git(&wt.source, &["worktree", "remove", "--force", path])?;
    git(&wt.source, &["branch", "-D", &wt.branch])?;
    Ok(())
}
