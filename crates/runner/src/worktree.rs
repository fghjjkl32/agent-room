//! One git worktree per code task (spec §12.1, R11): `<home>/worktrees/<task_id>` on branch
//! `agent-room/<task_id>`, created from the owner's current `HEAD` without touching the owner's
//! checkout. The worktree is kept after the run; Task 10 pushes it and then calls [`remove`].

use anyhow::{bail, Context, Result};
use proto::{TaskId, WorkspaceId};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Options on every git command the runner runs: no file-system monitor program (it would run
/// whatever `core.fsmonitor` names).
pub const SAFE_GIT: [&str; 2] = ["-c", "core.fsmonitor=false"];

/// Runs git in `dir`, returning trimmed stdout; stderr goes into the error.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&git_bytes(dir, args, None)?).trim_end().to_string())
}

/// Runs git in `dir` with optional stdin, returning raw stdout.
pub fn git_bytes(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
    git_run(dir, &[], args, stdin)
}

fn git_run(dir: &Path, pre: &[String], args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new("git");
    cmd.args(SAFE_GIT).arg("-C").arg(dir).args(pre).args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn().context("git 을 실행하지 못했습니다")?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input).context("git 에 입력을 넘기지 못했습니다")?;
    }
    let out = child.wait_with_output().context("git 을 실행하지 못했습니다")?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), crate::worklog::redact(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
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
    /// The worktree's git dir as git made it (`<source common dir>/worktrees/<name>`), checked by
    /// [`verify`] before the runner runs git in the worktree after the AI.
    pub git_dir: PathBuf,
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
    let git_dir = PathBuf::from(git(&path, &["rev-parse", "--absolute-git-dir"])?);
    let git_dir = git_dir.canonicalize().unwrap_or(git_dir);
    Ok(Worktree { path, branch, base, source: source.to_path_buf(), workdir, git_dir })
}

/// Whether `s` is a commit hash as the host hands it out (`^[0-9a-fA-F]{7,64}$`), so it can never
/// be read by git as an option or a revision expression.
pub fn is_commit_hash(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_commit(s: &str) -> Result<()> {
    if !is_commit_hash(s) {
        bail!("커밋 값 {s:?} 가 올바르지 않습니다");
    }
    Ok(())
}

/// `agent-room/ws-<id>`: the branch of a shared workspace.
pub fn workspace_branch(id: &WorkspaceId) -> String {
    format!("agent-room/ws-{id}")
}

/// Whether `source`'s repo still has the workspace branch ([`open_workspace`] re-attaches it).
pub fn workspace_branch_exists(source: &Path, id: &WorkspaceId) -> bool {
    proto::is_safe_id(id.as_str())
        && git(source, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{}", workspace_branch(id))]).is_ok()
}

/// Opens the shared workspace's worktree `<home>/workspaces/<id>/wt` on [`workspace_branch`]:
/// created from `base` (or `source`'s `HEAD`) when missing, reused as it is when present.
/// `Worktree.base` is `base`, else the new `HEAD` (a reused worktree: its current `HEAD`).
/// A reused worktree that is not on the workspace branch is put back on it.
pub fn open_workspace(source: &Path, home: &Path, id: &WorkspaceId, base: Option<&str>) -> Result<Worktree> {
    if !proto::is_safe_id(id.as_str()) {
        bail!("공동 작업 공간 id '{id}' 가 올바르지 않습니다");
    }
    if let Some(b) = base {
        check_commit(b)?;
    }
    let dir = home.join("workspaces").join(id.as_str());
    let path = dir.join("wt");
    let branch = workspace_branch(id);
    let prefix = git(source, &["rev-parse", "--show-prefix"])?;
    let path_s = path.to_str().context("작업 복사본 경로가 UTF-8 이 아닙니다")?;
    let reuse = path.join(".git").is_file();
    if !reuse {
        std::fs::create_dir_all(&dir).with_context(|| format!("{} 를 만들지 못했습니다", dir.display()))?;
        if path.exists() {
            let _ = git(source, &["worktree", "remove", "--force", path_s]);
            let _ = std::fs::remove_dir_all(&path);
        }
        let _ = git(source, &["worktree", "prune"]);
        let start = match base {
            Some(b) => git(source, &["rev-parse", "--verify", &format!("{b}^{{commit}}")])?,
            None => git(source, &["rev-parse", "--verify", "HEAD^{commit}"])?,
        };
        let branch_exists = git(source, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
        if branch_exists {
            git(source, &["worktree", "add", "--quiet", path_s, &branch])?;
        } else {
            git(source, &["worktree", "add", "--quiet", "-b", &branch, path_s, &start])?;
        }
    }
    if reuse {
        let on = git(&path, &["symbolic-ref", "--quiet", "HEAD"]).unwrap_or_default();
        if on != format!("refs/heads/{branch}") {
            git(&path, &["checkout", "--quiet", "--force", &branch])?;
        }
    }
    exclude_run_dirs(&path)?;
    let head = git(&path, &["rev-parse", "HEAD"])?;
    let base = base.map(str::to_string).unwrap_or(head);
    let workdir = if prefix.is_empty() { path.clone() } else { path.join(&prefix) };
    std::fs::create_dir_all(&workdir).with_context(|| format!("{} 를 만들지 못했습니다", workdir.display()))?;
    let git_dir = PathBuf::from(git(&path, &["rev-parse", "--absolute-git-dir"])?);
    let git_dir = git_dir.canonicalize().unwrap_or(git_dir);
    Ok(Worktree { path, branch, base, source: source.to_path_buf(), workdir, git_dir })
}

/// Puts the worktree on `commit`: tracked files reset, untracked files removed. Folders named
/// `agent-room-in` and `agent-room-out`, and git-ignored files (build caches such as
/// `node_modules`; no `-x`), are kept.
pub fn reset_to(wt: &Worktree, commit: &str) -> Result<()> {
    check_commit(commit)?;
    remove_stale_index_lock(wt)?;
    wt.git(&["reset", "--hard", "--quiet", commit])?;
    wt.git(&["clean", "-fd", "-q", "-e", crate::prompt::IN_DIR, "-e", crate::prompt::OUT_DIR])?;
    Ok(())
}

/// How old a leftover `index.lock` must be before [`reset_to`] removes it.
pub const STALE_LOCK_AGE: std::time::Duration = std::time::Duration::from_secs(5);

/// Removes the worktree's `index.lock` when it is at least [`STALE_LOCK_AGE`] old and no process
/// holds it open: a commit that failed (or an AI run that was killed mid-`git add`) leaves it
/// behind, and every later `reset`/`commit` in this worktree would fail. A running git keeps the
/// lock file open until it is done with it, so a lock that `lsof` finds open is left alone (and
/// the reset then fails as before). Limitation: `lsof` exit 1 means "no open file found" but is
/// also its exit code for some errors (e.g. a file it may not inspect); the age check guards the
/// window in which a git that is just starting has created the lock.
fn remove_stale_index_lock(wt: &Worktree) -> Result<()> {
    let lock = wt.git_dir.join("index.lock");
    let Ok(meta) = std::fs::symlink_metadata(&lock) else {
        return Ok(());
    };
    let age = meta.modified().ok().and_then(|m| m.elapsed().ok()).unwrap_or_default();
    if age < STALE_LOCK_AGE {
        return Ok(());
    }
    // Windows has no lsof, but there a file that is open cannot be deleted (below).
    if !cfg!(windows) {
        let lsof = if Path::new("/usr/sbin/lsof").exists() { "/usr/sbin/lsof" } else { "lsof" };
        let held = Command::new(lsof)
            .arg("--")
            .arg(&lock)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        // lsof exits 0 when some process has the file open; without lsof nothing is decided.
        if !matches!(held, Ok(s) if s.code() == Some(1)) {
            return Ok(());
        }
    }
    match std::fs::remove_file(&lock) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        // Still held by a running git (access denied or ERROR_SHARING_VIOLATION): leave it.
        Err(e) if cfg!(windows) && (e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)) => Ok(()),
        Err(e) => Err(e).with_context(|| format!("{} 를 지우지 못했습니다", lock.display())),
    }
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

impl Worktree {
    /// `--git-dir` and `--work-tree` pinned to this worktree, for every git command the runner
    /// runs in it after the AI: git then never looks at the worktree's `.git` file again, so a
    /// change made to it after [`verify`] cannot redirect the command.
    pub fn pinned(&self) -> [String; 2] {
        [format!("--git-dir={}", self.git_dir.display()), format!("--work-tree={}", self.path.display())]
    }

    /// [`git`] with [`Worktree::pinned`].
    pub fn git(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.git_bytes(args, None)?).trim_end().to_string())
    }

    /// [`git_bytes`] with [`Worktree::pinned`].
    pub fn git_bytes(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        git_run(&self.path, &self.pinned(), args, stdin)
    }
}

/// `git log --oneline` and `git diff --stat` of `base..HEAD`; `None` when nothing was committed.
pub fn change_summary(wt: &Worktree) -> Result<Option<String>> {
    let range = format!("{}..HEAD", wt.base);
    let log = wt.git(&["log", "--oneline", &range])?;
    if log.trim().is_empty() {
        return Ok(None);
    }
    let stat = wt.git(&["diff", "--stat", &range])?;
    Ok(Some(format!("커밋:\n{log}\n\n바뀐 파일:\n{stat}")))
}

/// Checks that the worktree still belongs to the owner's repository before the runner runs git
/// in it after the AI: the worktree folder is not a symlink, its `.git` is a file pointing at
/// [`Worktree::git_dir`], and git agrees. An AI that rewrote `.git` could otherwise make the
/// runner read a config of its choosing (fsmonitor, filters, credential helpers) outside the
/// AI's sandbox.
pub fn verify(wt: &Worktree) -> Result<()> {
    let refuse = |why: &str| anyhow::anyhow!("작업 복사본 {} 의 git 연결이 바뀌어 더 진행하지 않았습니다 ({why}). 이 작업 복사본은 검사용으로 남겨 두었습니다.", wt.path.display());
    let meta = std::fs::symlink_metadata(&wt.path).map_err(|_| refuse("작업 복사본 폴더가 없음"))?;
    if !meta.is_dir() {
        return Err(refuse("작업 복사본 폴더가 폴더가 아님"));
    }
    let gitfile = wt.path.join(".git");
    let meta = std::fs::symlink_metadata(&gitfile).map_err(|_| refuse(".git 이 없음"))?;
    if !meta.is_file() {
        return Err(refuse(".git 이 파일이 아님"));
    }
    let text = std::fs::read_to_string(&gitfile).map_err(|_| refuse(".git 을 읽지 못함"))?;
    let target = text.trim().strip_prefix("gitdir:").map(str::trim).ok_or_else(|| refuse(".git 형식이 다름"))?;
    let target = if Path::new(target).is_absolute() { PathBuf::from(target) } else { wt.path.join(target) };
    let same = |p: &Path| p.canonicalize().is_ok_and(|c| c == wt.git_dir);
    if !same(&target) {
        return Err(refuse(".git 이 다른 저장소를 가리킴"));
    }
    let reported = git(&wt.path, &["rev-parse", "--absolute-git-dir"]).map_err(|_| refuse("git 이 저장소를 찾지 못함"))?;
    if !same(Path::new(&reported)) {
        return Err(refuse("git 이 다른 저장소를 씀"));
    }
    Ok(())
}

/// What [`commit_all`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitOutcome {
    pub committed: bool,
    /// New files left out of the commit (kept in the worktree, unstaged): `(path, reason)`.
    pub held_back: Vec<(String, String)>,
}

/// New files (not in `HEAD`) staged in the index, with the reason each must not be committed.
fn staged_secrets(wt: &Worktree) -> Result<Vec<(String, String)>> {
    let names = wt.git_bytes(&["diff", "--cached", "--name-only", "-z", "--no-renames", "--diff-filter=A", "HEAD"], None)?;
    let mut out = Vec::new();
    for p in split_z(&names) {
        let blob = wt.git_bytes(&["cat-file", "blob", &format!(":{p}")], None).ok();
        if let Some(r) = crate::secrets::reason(&p, blob.as_deref()) {
            out.push((p, r));
        }
    }
    Ok(out)
}

fn split_z(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes).split('\0').filter(|p| !p.is_empty()).map(String::from).collect()
}

/// Removes paths from the index only (literal paths, passed on stdin).
fn unstage(wt: &Worktree, paths: &[String]) -> Result<()> {
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    wt.git_bytes(&["--literal-pathspecs", "rm", "--cached", "-q", "--ignore-unmatch", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&input)).map(|_| ())
}

/// The `+` lines of a unified diff (without the `+++` headers).
fn added_lines(patch: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for line in patch.split(|b| *b == b'\n') {
        if line.starts_with(b"+") && !line.starts_with(b"+++") {
            out.extend_from_slice(&line[1..]);
            out.push(b'\n');
        }
    }
    out
}

/// Files the branch changes that set up AI tools for whoever opens the repo next (`.claude/`
/// settings and hooks, `.codex/`, `.mcp.json`): after a merge they run outside any sandbox, so
/// the PR body asks the reviewer to look at them (spec §12.6).
pub fn ai_setup_changes(wt: &Worktree) -> Result<Vec<String>> {
    let names = wt.git_bytes(&["diff", "--name-only", "-z", "--no-renames", &wt.base, "HEAD"], None)?;
    Ok(split_z(&names).into_iter().filter(|p| is_ai_setup(p)).collect())
}

/// Whether `path` (repo-relative) configures an AI tool, at any folder depth.
pub fn is_ai_setup(path: &str) -> bool {
    path.split('/').enumerate().any(|(i, part)| {
        let last = i == path.split('/').count() - 1;
        (!last && (part == ".claude" || part == ".codex")) || (last && part == ".mcp.json")
    })
}

/// Files on the branch that must not be pushed: `(path, reason)`, each path once. Covers
/// everything the push carries (`base..HEAD`):
/// - every file added in any commit, by name and by the contents it was added with, and every
///   file added on the branch by its contents at `HEAD`;
/// - the lines each commit added to any file, also files that existed at the base, so a token
///   written into an existing file, or added and removed again later, is caught.
pub fn pushed_secrets(wt: &Worktree) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |p: &str, r: Option<String>| {
        if let Some(r) = r {
            if !out.iter().any(|(q, _)| q == p) {
                out.push((p.to_string(), r));
            }
        }
    };
    // Files present at HEAD that the branch added.
    let added = wt.git_bytes(&["diff", "--name-only", "-z", "--no-renames", "--diff-filter=A", &wt.base, "HEAD"], None)?;
    for p in split_z(&added) {
        let blob = wt.git_bytes(&["cat-file", "blob", &format!("HEAD:{p}")], None).ok();
        add(&p, crate::secrets::reason(&p, blob.as_deref()));
    }
    // Every commit on the branch.
    let commits = wt.git(&["rev-list", "--reverse", &format!("{}..HEAD", wt.base)])?;
    for c in commits.lines().filter(|c| !c.is_empty()) {
        let names = wt.git_bytes(&["diff-tree", "--no-commit-id", "-r", "--root", "--no-renames", "--diff-filter=A", "--name-only", "-z", c], None)?;
        for p in split_z(&names) {
            let blob = wt.git_bytes(&["cat-file", "blob", &format!("{c}:{p}")], None).ok();
            add(&p, crate::secrets::reason(&p, blob.as_deref()));
        }
        let changed = wt.git_bytes(&["diff-tree", "--no-commit-id", "-r", "--root", "--no-renames", "--diff-filter=AM", "--name-only", "-z", c], None)?;
        for p in split_z(&changed) {
            let patch = wt.git_bytes(&["--literal-pathspecs", "diff-tree", "-p", "-U0", "--root", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-commit-id", c, "--", &p], None)?;
            add(&p, crate::secrets::content_reason_all(&added_lines(&patch)));
        }
    }
    // The branch as a whole (`base..HEAD` in one diff): also what merge commits brought in, which
    // the per-commit diffs above do not show.
    let whole = wt.git_bytes(&["diff", "-U0", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-color", &wt.base, "HEAD"], None)?;
    for (p, lines) in added_lines_by_file(&whole) {
        add(&p, crate::secrets::content_reason_all(&lines));
    }
    Ok(out)
}

/// The `+` lines of a multi-file unified diff, grouped by the file they were added to (the path
/// from the `+++ b/<path>` header; quoted paths are kept as git wrote them, `?` if there is none).
fn added_lines_by_file(patch: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    // Inside a hunk every `+` line is content, even one that reads like a `+++` header.
    let mut in_hunk = false;
    for line in patch.split(|b| *b == b'\n') {
        if line.starts_with(b"diff --git ") {
            in_hunk = false;
            out.push((String::from("?"), Vec::new()));
        } else if !in_hunk && line.starts_with(b"+++ ") {
            let name = String::from_utf8_lossy(&line[4..]).into_owned();
            if let Some(last) = out.last_mut() {
                last.0 = name.strip_prefix("b/").map(str::to_string).unwrap_or(name);
            }
        } else if line.starts_with(b"@@") {
            in_hunk = true;
        } else if let (true, Some(rest), Some(last)) = (in_hunk, line.strip_prefix(b"+"), out.last_mut()) {
            last.1.extend_from_slice(rest);
            last.1.push(b'\n');
        }
    }
    out
}

/// Commits everything left uncommitted in the worktree (`git add -A`, so ignored and excluded
/// files stay out) on its branch, for an AI that cannot commit itself (codex). Uses the repo's
/// configured identity, or `Agent Room <agent-room@localhost>` if it has none. Hooks are not run
/// (the AI could have written them) and the commit is not signed (nobody is there to unlock a
/// key). New files that look like secrets (see `secrets`) are left out of the commit.
pub fn commit_all(wt: &Worktree, message: &str) -> Result<CommitOutcome> {
    let mut outcome = CommitOutcome::default();
    if wt.git(&["status", "--porcelain"])?.trim().is_empty() {
        return Ok(outcome);
    }
    wt.git(&["-c", "core.hooksPath=/dev/null", "add", "-A"])?;
    // Secret-looking new files stay in the worktree but out of the commit (and so out of the PR).
    outcome.held_back = staged_secrets(wt)?;
    if !outcome.held_back.is_empty() {
        let paths: Vec<String> = outcome.held_back.iter().map(|(p, _)| p.clone()).collect();
        unstage(wt, &paths)?;
    }
    if wt.git(&["diff", "--cached", "--name-only"])?.trim().is_empty() {
        return Ok(outcome);
    }
    let mut args: Vec<&str> = vec!["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"];
    let has_identity = wt.git(&["config", "user.email"]).is_ok_and(|e| !e.trim().is_empty());
    if !has_identity {
        args.extend(["-c", "user.name=Agent Room", "-c", "user.email=agent-room@localhost"]);
    }
    args.extend(["commit", "-q", "--no-verify", "-m", message]);
    wt.git(&args)?;
    outcome.committed = true;
    Ok(outcome)
}

/// Removes the worktree and its branch (Task 10 calls this after the PR step succeeded).
pub fn remove(wt: &Worktree) -> Result<()> {
    let path = wt.path.to_str().context("작업 복사본 경로가 UTF-8 이 아닙니다")?;
    git(&wt.source, &["worktree", "remove", "--force", path])?;
    git(&wt.source, &["branch", "-D", &wt.branch])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_lines_are_grouped_by_file_and_hunk_lines_are_never_headers() {
        let patch = b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,0 +2 @@\n+one\n++++ b/fake\ndiff --git a/bin b/bin\nBinary files differ\ndiff --git a/c.txt b/c.txt\n--- /dev/null\n+++ b/c.txt\n@@ -0,0 +1 @@\n+two\n";
        let got = added_lines_by_file(patch);
        assert_eq!(got[0], ("a.txt".to_string(), b"one\n+++ b/fake\n".to_vec()));
        assert_eq!(got[1], ("?".to_string(), Vec::new()));
        assert_eq!(got[2], ("c.txt".to_string(), b"two\n".to_vec()));
    }

    #[test]
    fn ai_setup_files_are_recognised() {
        for p in [".claude/settings.json", "web/.claude/hooks/x.sh", ".codex/config.toml", ".mcp.json", "app/.mcp.json"] {
            assert!(is_ai_setup(p), "{p}");
        }
        for p in ["src/claude.rs", ".claude", "docs/.mcp.json.md", "CLAUDE.md"] {
            assert!(!is_ai_setup(p), "{p}");
        }
    }

    // Real git worktrees, used only by runs (never on Windows).
    #[cfg(unix)]
    fn git_ok(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[cfg(unix)]
    #[test]
    fn open_workspace_reuses_and_reset_cleans() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&repo).unwrap();
        git_ok(&repo, &["init", "-q", "-b", "main"]);
        git_ok(&repo, &["config", "user.name", "t"]);
        git_ok(&repo, &["config", "user.email", "t@example.com"]);
        git_ok(&repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git_ok(&repo, &["add", "-A"]);
        git_ok(&repo, &["commit", "-q", "-m", "init"]);
        let id = WorkspaceId("w1".into());
        let wt = open_workspace(&repo, &home, &id, None).unwrap();
        assert_eq!(wt.path, home.join("workspaces/w1/wt"));
        assert_eq!(wt.branch, "agent-room/ws-w1");
        assert_eq!(wt.base, git(&repo, &["rev-parse", "HEAD"]).unwrap());
        let base = wt.base.clone();
        std::fs::write(wt.path.join("junk.txt"), "junk\n").unwrap();
        std::fs::write(wt.path.join("a.txt"), "changed\n").unwrap();
        std::fs::create_dir_all(wt.path.join("agent-room-out")).unwrap();
        std::fs::write(wt.path.join("agent-room-out/x"), "x").unwrap();
        std::fs::create_dir_all(wt.path.join("node_modules")).unwrap();
        std::fs::write(wt.path.join("node_modules/a"), "cache").unwrap();
        reset_to(&wt, &base).unwrap();
        assert!(!wt.path.join("junk.txt").exists());
        assert_eq!(std::fs::read_to_string(wt.path.join("a.txt")).unwrap(), "a\n");
        assert!(wt.path.join("agent-room-out/x").exists());
        assert!(wt.path.join("node_modules/a").exists());
        let again = open_workspace(&repo, &home, &id, Some(&base)).unwrap();
        assert_eq!(again.path, wt.path);
        assert_eq!(again.branch, wt.branch);
        assert_eq!(again.base, base);
        assert!(wt.path.join("node_modules/a").exists());
        // A reused worktree that left its branch is put back on it.
        git_ok(&wt.path, &["checkout", "-q", "-b", "elsewhere"]);
        open_workspace(&repo, &home, &id, Some(&base)).unwrap();
        assert_eq!(git(&wt.path, &["symbolic-ref", "HEAD"]).unwrap(), "refs/heads/agent-room/ws-w1");
    }

    #[cfg(unix)]
    #[test]
    fn commit_values_are_checked_before_git_sees_them() {
        assert!(is_commit_hash("0123abc") && is_commit_hash(&"f".repeat(64)) && is_commit_hash("ABCDEF0"));
        for bad in ["", "012345", "--orphan", "HEAD", "main", "0123abc~1", "0123abc^{commit}", &"a".repeat(65)] {
            assert!(!is_commit_hash(bad), "{bad}");
        }
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git_ok(&repo, &["init", "-q", "-b", "main"]);
        git_ok(&repo, &["-c", "user.name=t", "-c", "user.email=t@e", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "i"]);
        let id = WorkspaceId("w2".into());
        assert!(open_workspace(&repo, tmp.path(), &id, Some("--help")).is_err());
        let wt = open_workspace(&repo, tmp.path(), &id, None).unwrap();
        assert!(reset_to(&wt, "HEAD~1").is_err());
        assert!(reset_to(&wt, "--hard").is_err());
        reset_to(&wt, &wt.base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reset_removes_only_a_stale_index_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git_ok(&repo, &["init", "-q", "-b", "main"]);
        git_ok(&repo, &["-c", "user.name=t", "-c", "user.email=t@e", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "i"]);
        let wt = open_workspace(&repo, tmp.path(), &WorkspaceId("w3".into()), None).unwrap();
        let lock = wt.git_dir.join("index.lock");
        std::fs::write(wt.workdir.join("x.txt"), "x").unwrap();
        // Held open (as a running git holds it): left alone, so the reset fails.
        let held = std::fs::File::create(&lock).unwrap();
        assert!(reset_to(&wt, &wt.base).is_err());
        assert!(lock.exists());
        drop(held);
        // Nobody holds it but it is new (a git may just be starting): left alone.
        assert!(reset_to(&wt, &wt.base).is_err());
        assert!(lock.exists());
        // Nobody holds it and it is old: a leftover of a failed commit, removed before the reset.
        let old = std::time::SystemTime::now() - STALE_LOCK_AGE - std::time::Duration::from_secs(1);
        std::fs::File::options().write(true).open(&lock).unwrap().set_modified(old).unwrap();
        reset_to(&wt, &wt.base).unwrap();
        assert!(!lock.exists() && !wt.workdir.join("x.txt").exists());
    }
}
