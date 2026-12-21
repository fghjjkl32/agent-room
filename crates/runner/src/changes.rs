//! What the claimer's AI changed in a code task (spec §12.4.1): commits on the run branch, changed
//! files with line counts, and the full patch. The runner posts the summary as a `changes` worklog
//! entry and uploads the redacted patch as an artifact of the task.

use crate::worklog::redact;
use crate::worktree::{self, Worktree};
use anyhow::{bail, Context, Result};
use proto::{ArtifactId, TaskId, WorkspaceChanges, WorkspaceCommit, WorkspaceFileChange, WorkspaceId};
use std::path::{Path, PathBuf};
use std::process::Command;

/// At most this many file lines in the summary text; the rest are counted ("외 N개").
pub const FILE_LINES_MAX: usize = 50;
/// At most this many commit lines in the summary text.
pub const COMMIT_LINES_MAX: usize = 20;
/// The uploaded patch is cut at this size (after redaction).
pub const PATCH_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl FileStatus {
    fn label(self) -> &'static str {
        match self {
            FileStatus::Added => "추가",
            FileStatus::Modified => "수정",
            FileStatus::Deleted => "삭제",
            FileStatus::Renamed => "이름 변경",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub status: FileStatus,
    pub path: String,
    /// The old path of a renamed file.
    pub old_path: Option<String>,
    /// `(added, removed)` lines; `None` for a binary file.
    pub lines: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    /// `true`: the changes are commits on the run branch (`base..HEAD`). `false`: nothing was
    /// committed and these are the worktree's uncommitted edits (kept for inspection, R27).
    pub committed: bool,
    /// Committed case only: the worktree also has edits that were not committed.
    pub uncommitted_too: bool,
    /// `(short sha, subject)`, oldest first.
    pub commits: Vec<(String, String)>,
    pub files: Vec<FileChange>,
    /// `git diff` of the same changes (not yet redacted or capped). In the uncommitted case the
    /// contents of untracked files are left out; each is named on a `# 새 파일 ...` line instead.
    pub patch: String,
    /// Uncommitted case only: new files that were never committed, whether untracked or only
    /// staged (contents not in `patch`).
    pub untracked: Vec<String>,
}

impl Changes {
    pub fn totals(&self) -> (u64, u64) {
        self.files.iter().filter_map(|f| f.lines).fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr))
    }
}

/// What happened to the patch upload, for the summary text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchRef {
    Uploaded { id: ArtifactId, truncated: bool },
    Failed(String),
}

/// The run's changes against `wt.base`: commits if there are any, else uncommitted edits
/// (tracked and untracked, ignoring git-ignored and excluded files), else `None`.
pub fn collect(wt: &Worktree) -> Result<Option<Changes>> {
    let range = format!("{}..HEAD", wt.base);
    let log = wt.git(&["log", "--reverse", "--format=%h%x09%s", &range])?;
    let dirty = !wt.git(&["status", "--porcelain"])?.trim().is_empty();
    if !log.trim().is_empty() {
        let commits = log.lines().filter_map(|l| l.split_once('\t')).map(|(h, s)| (h.to_string(), s.to_string())).collect();
        let files = file_changes(wt, &[&range], &[])?;
        let patch = git_raw(wt, &["diff", "-M", &range], &[])?;
        return Ok(Some(Changes { committed: true, uncommitted_too: dirty, commits, files, patch, untracked: vec![] }));
    }
    if !dirty {
        return Ok(None);
    }
    // Throwaway indexes seeded from the worktree's own index (so tracked files that also match an
    // ignore rule stay tracked), never touching that index. `full` stages everything, untracked
    // files too, for the file list; `tracked` stages only tracked files, for the patch: untracked
    // files may be local config or secrets (.env) the AI created, so their contents stay out of
    // the artifact that every room member can download.
    let mut untracked: Vec<String> =
        git_raw(wt, &["ls-files", "--others", "--exclude-standard", "-z"], &[])?.split('\0').filter(|p| !p.is_empty()).map(String::from).collect();
    let full = TempIndex::seeded(wt, "agent-room-changes.index")?;
    let full_env = [("GIT_INDEX_FILE", full.0.as_os_str())];
    git_raw(wt, &["add", "-A"], &full_env)?;
    let files = file_changes(wt, &["--cached", &wt.base], &full_env)?;
    if files.is_empty() {
        return Ok(None);
    }
    // Files the AI only staged (`git add`, `add -N`) are new all the same: they did not exist at
    // the base, were never committed, and may be secrets. Their contents stay out too.
    // (`Added` here is against the base, from the index holding everything.)
    let staged_new: Vec<String> =
        files.iter().filter(|f| f.status == FileStatus::Added && !untracked.contains(&f.path)).map(|f| f.path.clone()).collect();
    let tracked = TempIndex::seeded(wt, "agent-room-changes-tracked.index")?;
    let tracked_env = [("GIT_INDEX_FILE", tracked.0.as_os_str())];
    git_raw(wt, &["add", "-u"], &tracked_env)?;
    if !staged_new.is_empty() {
        let mut input = Vec::new();
        for p in &staged_new {
            input.extend_from_slice(p.as_bytes());
            input.push(0);
        }
        let args = ["--literal-pathspecs", "rm", "--cached", "-q", "--ignore-unmatch", "--pathspec-from-file=-", "--pathspec-file-nul"];
        git_with(wt, &args, &tracked_env, Some(&input))?;
    }
    let mut patch = git_raw(wt, &["diff", "-M", "--cached", &wt.base], &tracked_env)?;
    untracked.extend(staged_new);
    untracked.sort();
    for p in &untracked {
        patch.push_str(&format!("# 새 파일 (커밋되지 않음, 내용 제외): {}\n", escape_path(p)));
    }
    Ok(Some(Changes { committed: false, uncommitted_too: false, commits: vec![], files, patch, untracked }))
}

/// A path as shown on one line: control characters (newlines, tabs, escapes) and backslashes are
/// written as escapes, so a file name cannot add or fake lines.
pub fn escape_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for c in p.chars() {
        if c.is_control() || c == '\\' {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// A private index file under the worktree's git dir, removed on drop.
struct TempIndex(PathBuf);

impl TempIndex {
    /// A copy of the worktree's current index (or an empty index if it has none).
    fn seeded(wt: &Worktree, name: &str) -> Result<TempIndex> {
        let abs = |rel: String| if Path::new(&rel).is_absolute() { PathBuf::from(rel) } else { wt.path.join(rel) };
        let path = wt.git_dir.join(name);
        let _ = std::fs::remove_file(&path);
        let real = abs(wt.git(&["rev-parse", "--git-path", "index"])?);
        if real.exists() {
            std::fs::copy(&real, &path).with_context(|| format!("{} 를 복사하지 못했습니다", real.display()))?;
        }
        Ok(TempIndex(path))
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs git with extra environment and returns stdout untrimmed.
fn git_raw(wt: &Worktree, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Result<String> {
    git_with(wt, args, env, None)
}

/// Runs git pinned to the worktree (see [`Worktree::pinned`]).
fn git_with(wt: &Worktree, args: &[&str], env: &[(&str, &std::ffi::OsStr)], stdin: Option<&[u8]>) -> Result<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new("git");
    cmd.args(worktree::SAFE_GIT).arg("-C").arg(&wt.path).args(wt.pinned()).args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().context("git 을 실행하지 못했습니다")?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input).context("git 에 입력을 넘기지 못했습니다")?;
    }
    let out = child.wait_with_output().context("git 을 실행하지 못했습니다")?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), redact(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git diff --name-status -z -M` and `--numstat -z -M` over the same range, zipped.
fn file_changes(wt: &Worktree, range: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Result<Vec<FileChange>> {
    let with = |extra: &[&str]| {
        let mut a = vec!["diff", "-z", "-M"];
        a.extend_from_slice(extra);
        a.extend_from_slice(range);
        git_raw(wt, &a, env)
    };
    let names = with(&["--name-status"])?;
    let nums = with(&["--numstat"])?;
    let mut files = parse_name_status(&names);
    let counts = parse_numstat(&nums);
    if counts.len() != files.len() {
        bail!("git diff 결과를 맞추지 못했습니다 (파일 {}개, 줄 수 {}개)", files.len(), counts.len());
    }
    for (f, c) in files.iter_mut().zip(counts) {
        f.lines = c;
    }
    Ok(files)
}

fn parse_name_status(out: &str) -> Vec<FileChange> {
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(code) = it.next() {
        let Some(path) = it.next() else { break };
        let (status, old_path, path) = match code.chars().next() {
            Some('R') => (FileStatus::Renamed, Some(path.to_string()), it.next().unwrap_or("").to_string()),
            // A copy: the new file is an addition.
            Some('C') => (FileStatus::Added, None, it.next().unwrap_or("").to_string()),
            Some('A') => (FileStatus::Added, None, path.to_string()),
            Some('D') => (FileStatus::Deleted, None, path.to_string()),
            _ => (FileStatus::Modified, None, path.to_string()),
        };
        files.push(FileChange { status, path, old_path, lines: None });
    }
    files
}

/// One entry per file: `Some((added, removed))`, or `None` for binary (`-\t-`).
fn parse_numstat(out: &str) -> Vec<Option<(u64, u64)>> {
    let mut it = out.split('\0');
    let mut counts = Vec::new();
    while let Some(rec) = it.next() {
        if rec.is_empty() {
            continue;
        }
        let mut parts = rec.splitn(3, '\t');
        let (a, r, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if path.is_empty() {
            // Rename/copy: the old and new paths follow as their own fields.
            it.next();
            it.next();
        }
        counts.push(a.parse().ok().zip(r.parse().ok()));
    }
    counts
}

/// The patch as uploaded: redacted, then cut at [`PATCH_MAX_BYTES`] (on a char boundary) with a
/// note. Returns the bytes and whether it was cut.
pub fn patch_bytes(patch: &str) -> (Vec<u8>, bool) {
    let red = redact(patch);
    if red.len() <= PATCH_MAX_BYTES {
        return (red.into_bytes(), false);
    }
    let mut end = PATCH_MAX_BYTES;
    while !red.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = red[..end].to_string();
    out.push_str(&format!("\n\n[Agent Room: 전체 diff 가 {}바이트를 넘어 여기서 잘랐습니다.]\n", PATCH_MAX_BYTES));
    (out.into_bytes(), true)
}

/// File name of the uploaded patch.
pub fn patch_file_name(task: &proto::TaskId) -> String {
    format!("changes-{task}.patch")
}

/// File name of the uploaded patch of a shared workspace, uploaded against the item task.
pub fn workspace_patch_file_name(ws: &WorkspaceId, task: &TaskId) -> String {
    format!("changes-{ws}-{task}.patch")
}

/// The wire form of a run's changes for the workspace snapshot: at most [`FILE_LINES_MAX`] files
/// (the rest counted in `files_omitted`), at most [`COMMIT_LINES_MAX`] commits, paths and subjects
/// redacted. `None` changes give empty lists. `head` is the worktree's HEAD after the item.
pub fn to_workspace_changes(c: Option<&Changes>, head: &str, patch: &PatchRef, after_item: &TaskId, at: i64) -> WorkspaceChanges {
    let (files, omitted, commits, added, removed) = match c {
        Some(c) => {
            let files: Vec<WorkspaceFileChange> = c
                .files
                .iter()
                .take(FILE_LINES_MAX)
                .map(|f| WorkspaceFileChange {
                    path: redact(&escape_path(&f.path)),
                    status: match f.status {
                        FileStatus::Added => "added",
                        FileStatus::Modified => "modified",
                        FileStatus::Deleted => "deleted",
                        FileStatus::Renamed => "renamed",
                    }
                    .to_string(),
                    added: f.lines.map(|l| l.0),
                    removed: f.lines.map(|l| l.1),
                })
                .collect();
            let commits = c.commits.iter().take(COMMIT_LINES_MAX).map(|(h, s)| WorkspaceCommit { sha: h.clone(), subject: redact(s) }).collect();
            let (a, r) = c.totals();
            (files, c.files.len().saturating_sub(FILE_LINES_MAX) as u32, commits, a, r)
        }
        None => (vec![], 0, vec![], 0, 0),
    };
    let (patch_artifact_id, patch_truncated, patch_error) = match patch {
        PatchRef::Uploaded { id, truncated } => (Some(id.clone()), *truncated, None),
        PatchRef::Failed(e) => (None, false, Some(redact(e))),
    };
    WorkspaceChanges {
        head: head.to_string(),
        files,
        files_omitted: omitted,
        total_added: added,
        total_removed: removed,
        commits,
        patch_artifact_id,
        patch_truncated,
        patch_error,
        after_item: after_item.clone(),
        at,
    }
}

/// The artifact id of the full diff named in a [`summary_text`] (the `PatchRef::Uploaded` line),
/// or `None` when the diff was not uploaded.
pub fn patch_artifact_id(summary: &str) -> Option<ArtifactId> {
    summary.lines().find_map(|l| {
        let rest = l.strip_prefix("전체 diff: 결과물 ")?;
        let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        (!id.is_empty()).then_some(ArtifactId(id))
    })
}

/// The readable Korean summary posted as the `changes` worklog entry (redacted).
pub fn summary_text(c: &Changes, patch: &PatchRef) -> String {
    let (added, removed) = c.totals();
    let mut head = format!("변경 내용: 파일 {}개, +{added} −{removed}", c.files.len());
    if c.committed {
        head.push_str(&format!(", 커밋 {}개", c.commits.len()));
    } else {
        head.push_str(" (커밋되지 않음)");
    }
    let mut lines = vec![head];
    for f in c.files.iter().take(FILE_LINES_MAX) {
        let path = match &f.old_path {
            Some(old) => format!("{} → {}", escape_path(old), escape_path(&f.path)),
            None => escape_path(&f.path),
        };
        let counts = match f.lines {
            Some((a, r)) => format!("+{a} −{r}"),
            None => "바이너리".to_string(),
        };
        lines.push(format!("- {} {path} ({counts})", f.status.label()));
    }
    if c.files.len() > FILE_LINES_MAX {
        lines.push(format!("- 외 {}개", c.files.len() - FILE_LINES_MAX));
    }
    if c.committed {
        lines.push("커밋:".to_string());
        for (h, s) in c.commits.iter().take(COMMIT_LINES_MAX) {
            lines.push(format!("- {h} {s}"));
        }
        if c.commits.len() > COMMIT_LINES_MAX {
            lines.push(format!("- 외 {}개", c.commits.len() - COMMIT_LINES_MAX));
        }
        if c.uncommitted_too {
            lines.push("커밋되지 않은 변경도 남아 있습니다 (위 목록과 전체 diff 에는 포함되지 않음, PR 에도 들어가지 않습니다).".to_string());
        }
    } else {
        lines.push("이 변경은 커밋되지 않아 PR 에 들어가지 않습니다. 받는 쪽 PC 의 작업 복사본에 남아 있습니다.".to_string());
        if !c.untracked.is_empty() {
            lines.push(format!("새로 만든 파일 {}개는 커밋되지 않아 내용을 전체 diff 에서 뺐습니다.", c.untracked.len()));
        }
    }
    lines.push(match patch {
        PatchRef::Uploaded { id, truncated } => {
            let cut = if *truncated { " (크기 제한으로 뒷부분을 잘랐습니다)" } else { "" };
            format!("전체 diff: 결과물 {id}{cut}. MCP download_artifact 로 받을 수 있습니다.")
        }
        PatchRef::Failed(e) => format!("전체 diff 를 올리지 못했습니다: {e}"),
    });
    redact(&lines.join("\n"))
}

// Real git repos: line endings (`core.autocrlf`) and paths differ on Windows, which runs no tasks.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A repo with `keep.txt`, `gone.txt`, `old.txt` committed; returns a Worktree view of it
    /// (the repo itself stands in for the worktree).
    fn repo(dir: &Path) -> Worktree {
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["config", "user.name", "t"]);
        git(dir, &["config", "user.email", "t@example.com"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("keep.txt"), "a\nb\nc\n").unwrap();
        std::fs::write(dir.join("gone.txt"), "x\ny\n").unwrap();
        std::fs::write(dir.join("old.txt"), "same content for rename detection\nline 2\nline 3\n").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "init"]);
        let base = worktree::git(dir, &["rev-parse", "HEAD"]).unwrap();
        Worktree { path: dir.to_path_buf(), branch: "main".into(), base, source: dir.to_path_buf(), workdir: dir.to_path_buf(), git_dir: dir.join(".git") }
    }

    fn edit_all(dir: &Path) {
        std::fs::write(dir.join("keep.txt"), "a\nB\nc\nd\n").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        std::fs::rename(dir.join("old.txt"), dir.join("new.txt")).unwrap();
        std::fs::write(dir.join("added.txt"), "1\n2\n3\n").unwrap();
        std::fs::write(dir.join("img.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    }

    fn by_path<'a>(c: &'a Changes, p: &str) -> &'a FileChange {
        c.files.iter().find(|f| f.path == p).unwrap_or_else(|| panic!("{p} not in {:?}", c.files))
    }

    #[test]
    fn committed_changes_list_files_counts_and_commits() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        edit_all(d.path());
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "first change"]);
        std::fs::write(d.path().join("added.txt"), "1\n2\n3\n4\n").unwrap();
        git(d.path(), &["commit", "-q", "-am", "second change"]);

        let c = collect(&wt).unwrap().unwrap();
        assert!(c.committed && !c.uncommitted_too);
        assert_eq!(c.commits.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["first change", "second change"]);
        assert_eq!(by_path(&c, "keep.txt").status, FileStatus::Modified);
        assert_eq!(by_path(&c, "keep.txt").lines, Some((2, 1)));
        assert_eq!(by_path(&c, "gone.txt").status, FileStatus::Deleted);
        assert_eq!(by_path(&c, "gone.txt").lines, Some((0, 2)));
        assert_eq!(by_path(&c, "added.txt").lines, Some((4, 0)));
        let r = by_path(&c, "new.txt");
        assert_eq!((r.status, r.old_path.as_deref(), r.lines), (FileStatus::Renamed, Some("old.txt"), Some((0, 0))));
        assert_eq!(by_path(&c, "img.bin").lines, None);
        assert_eq!(c.totals(), (6, 3));
        assert!(c.patch.contains("+B") && c.patch.contains("rename from old.txt"), "{}", c.patch);

        let text = summary_text(&c, &PatchRef::Uploaded { id: ArtifactId("art1".into()), truncated: false });
        assert!(text.starts_with("변경 내용: 파일 5개, +6 −3, 커밋 2개"), "{text}");
        assert!(text.contains("- 수정 keep.txt (+2 −1)"), "{text}");
        assert!(text.contains("- 이름 변경 old.txt → new.txt (+0 −0)"), "{text}");
        assert!(text.contains("- 추가 img.bin (바이너리)"), "{text}");
        assert!(text.contains("- 삭제 gone.txt (+0 −2)"), "{text}");
        assert!(text.contains("second change"), "{text}");
        assert!(text.contains("결과물 art1"), "{text}");
    }

    #[test]
    fn uncommitted_changes_are_summarised_without_touching_the_index() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        edit_all(d.path());
        let status_before = worktree::git(d.path(), &["status", "--porcelain"]).unwrap();

        let c = collect(&wt).unwrap().unwrap();
        assert!(!c.committed);
        assert!(c.commits.is_empty());
        assert_eq!(by_path(&c, "added.txt").status, FileStatus::Added, "untracked files count");
        assert_eq!(by_path(&c, "new.txt").old_path.as_deref(), Some("old.txt"));
        assert_eq!(worktree::git(d.path(), &["status", "--porcelain"]).unwrap(), status_before, "real index untouched");
        assert!(!d.path().join(".git/agent-room-changes.index").exists());

        let text = summary_text(&c, &PatchRef::Failed("network".into()));
        assert!(text.starts_with("변경 내용: 파일 5개, +5 −3 (커밋되지 않음)"), "{text}");
        assert!(text.contains("커밋되지 않아 PR 에 들어가지 않습니다"), "{text}");
        assert!(text.contains("전체 diff 를 올리지 못했습니다: network"), "{text}");
        assert!(text.contains("새로 만든 파일 3개는 커밋되지 않아 내용을 전체 diff 에서 뺐습니다"), "{text}");

        // Untracked files are named in the patch, but their contents are left out.
        assert!(!d.path().join(".git/agent-room-changes-tracked.index").exists());
        assert!(c.patch.contains("+B") && c.patch.contains("deleted file mode"), "tracked edits are in: {}", c.patch);
        for p in ["added.txt", "new.txt", "img.bin"] {
            assert!(c.patch.contains(&format!("# 새 파일 (커밋되지 않음, 내용 제외): {p}\n")), "{p}: {}", c.patch);
            assert!(!c.patch.contains(&format!("b/{p}")), "{p} contents leaked: {}", c.patch);
        }
        assert!(!c.patch.contains("+1\n+2\n+3"), "{}", c.patch);
    }

    #[test]
    fn untracked_secret_file_contents_stay_out_of_the_patch() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join(".env"), "DB_PASSWORD=hunter2\n").unwrap();
        let c = collect(&wt).unwrap().unwrap();
        assert_eq!(by_path(&c, ".env").lines, Some((1, 0)), "still listed with its line count");
        assert!(!c.patch.contains("hunter2"), "{}", c.patch);
        assert!(c.patch.contains("내용 제외): .env"), "{}", c.patch);
    }

    #[test]
    fn tracked_file_matching_an_ignore_rule_is_not_reported_deleted() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join("tracked.log"), "keep me\n").unwrap();
        git(d.path(), &["add", "tracked.log"]);
        git(d.path(), &["commit", "-q", "-m", "log"]);
        let wt = Worktree { base: worktree::git(d.path(), &["rev-parse", "HEAD"]).unwrap(), ..wt };
        std::fs::write(d.path().join(".git/info/exclude"), "*.log\n").unwrap();
        std::fs::write(d.path().join("keep.txt"), "a\nb\nc\nd\n").unwrap();

        let c = collect(&wt).unwrap().unwrap();
        assert_eq!(c.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["keep.txt"], "{:?}", c.files);
        assert!(!c.patch.contains("tracked.log"), "{}", c.patch);
    }

    #[test]
    fn patch_artifact_id_roundtrips() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join("keep.txt"), "changed\n").unwrap();
        let c = collect(&wt).unwrap().unwrap();
        for truncated in [false, true] {
            let text = summary_text(&c, &PatchRef::Uploaded { id: ArtifactId("art1".into()), truncated });
            assert_eq!(patch_artifact_id(&text), Some(ArtifactId("art1".into())), "{text}");
        }
        assert_eq!(patch_artifact_id(&summary_text(&c, &PatchRef::Failed("network".into()))), None);
        assert_eq!(patch_artifact_id("결과물 이야기"), None);
    }

    #[test]
    fn committed_case_says_uncommitted_edits_are_not_in_the_diff() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join("keep.txt"), "changed\n").unwrap();
        git(d.path(), &["commit", "-q", "-am", "c1"]);
        std::fs::write(d.path().join("keep.txt"), "changed again\n").unwrap();
        let c = collect(&wt).unwrap().unwrap();
        assert!(c.committed && c.uncommitted_too);
        assert!(!c.patch.contains("changed again"), "{}", c.patch);
        let text = summary_text(&c, &PatchRef::Uploaded { id: ArtifactId("a".into()), truncated: false });
        assert!(text.contains("diff 에는 포함되지 않음"), "{text}");
    }

    #[test]
    fn staged_but_uncommitted_new_files_keep_their_contents_out() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join("staged.env"), "API_KEY=staged-secret-value\n").unwrap();
        std::fs::write(d.path().join("intent.txt"), "intent-to-add-secret\n").unwrap();
        std::fs::write(d.path().join("keep.txt"), "a\nb\nc\nd\n").unwrap();
        git(d.path(), &["add", "staged.env"]);
        git(d.path(), &["add", "-N", "intent.txt"]);
        let status_before = worktree::git(d.path(), &["status", "--porcelain"]).unwrap();

        let c = collect(&wt).unwrap().unwrap();
        assert!(!c.committed);
        assert_eq!(by_path(&c, "staged.env").status, FileStatus::Added);
        assert!(!c.patch.contains("staged-secret-value"), "{}", c.patch);
        assert!(!c.patch.contains("intent-to-add-secret"), "{}", c.patch);
        assert!(c.patch.contains("# 새 파일 (커밋되지 않음, 내용 제외): staged.env\n"), "{}", c.patch);
        assert!(c.patch.contains("# 새 파일 (커밋되지 않음, 내용 제외): intent.txt\n"), "{}", c.patch);
        assert!(c.patch.contains("+d"), "tracked edits still in: {}", c.patch);
        assert_eq!(c.untracked, ["intent.txt", "staged.env"]);
        assert_eq!(worktree::git(d.path(), &["status", "--porcelain"]).unwrap(), status_before, "real index untouched");
    }

    #[test]
    fn marker_and_summary_lines_escape_odd_paths() {
        assert_eq!(escape_path("a\nb\tc\\d\u{1b}e"), "a\\nb\\tc\\\\d\\u{1b}e");
        assert_eq!(escape_path("한글 파일.txt"), "한글 파일.txt");
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        std::fs::write(d.path().join("evil\n# 새 파일 (커밋되지 않음, 내용 제외): fake"), "x\n").unwrap();
        let c = collect(&wt).unwrap().unwrap();
        let markers: Vec<&str> = c.patch.lines().filter(|l| l.starts_with("# 새 파일")).collect();
        assert_eq!(markers, ["# 새 파일 (커밋되지 않음, 내용 제외): evil\\n# 새 파일 (커밋되지 않음, 내용 제외): fake"], "{}", c.patch);
        let text = summary_text(&c, &PatchRef::Failed("x".into()));
        assert!(text.lines().any(|l| l.starts_with("- 추가 evil\\n# 새 파일")), "{text}");
        assert!(!text.lines().any(|l| l.starts_with("# 새 파일")), "{text}");
    }

    #[test]
    fn no_changes_gives_none() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        assert_eq!(collect(&wt).unwrap(), None);
        // Ignored files are not changes.
        std::fs::write(d.path().join(".git/info/exclude"), "agent-room-out/\n").unwrap();
        std::fs::create_dir_all(d.path().join("agent-room-out")).unwrap();
        std::fs::write(d.path().join("agent-room-out/hello.txt"), "x").unwrap();
        assert_eq!(collect(&wt).unwrap(), None);
    }

    #[test]
    fn many_files_are_cut_and_patch_is_capped_and_redacted() {
        let d = tempfile::tempdir().unwrap();
        let wt = repo(d.path());
        for i in 0..55 {
            std::fs::write(d.path().join(format!("f{i:02}.txt")), "x\n").unwrap();
        }
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "many"]);
        let c = collect(&wt).unwrap().unwrap();
        let text = summary_text(&c, &PatchRef::Uploaded { id: ArtifactId("a".into()), truncated: true });
        assert_eq!(text.lines().filter(|l| l.starts_with("- 추가 ")).count(), FILE_LINES_MAX);
        assert!(text.contains("- 외 5개"), "{text}");
        assert!(text.contains("잘랐습니다"), "{text}");

        let (small, cut) = patch_bytes("+token = ghp_0123456789abcdefghijABCDEFGHIJ012345\n");
        assert!(!cut);
        let small = String::from_utf8(small).unwrap();
        assert!(small.contains("[가림]") && !small.contains("ghp_0123"), "{small}");

        let big = "가".repeat(PATCH_MAX_BYTES); // 3 bytes each: well over the cap
        let (bytes, cut) = patch_bytes(&big);
        assert!(cut);
        assert!(bytes.len() < PATCH_MAX_BYTES + 200);
        let s = String::from_utf8(bytes).expect("cut on a char boundary");
        assert!(s.ends_with("잘랐습니다.]\n"), "{}", &s[s.len() - 80..]);
    }

    #[test]
    fn to_workspace_changes_caps_lists() {
        let files: Vec<FileChange> = (0..60)
            .map(|i| FileChange {
                status: FileStatus::Added,
                path: if i == 0 { "ghp_0123456789abcdefghijABCDEFGHIJ012345.txt".to_string() } else { format!("f{i}.txt") },
                old_path: None,
                lines: if i == 1 { None } else { Some((2, 1)) },
            })
            .collect();
        let commits = (0..25).map(|i| (format!("h{i}"), format!("subject {i}"))).collect();
        let c = Changes { committed: true, uncommitted_too: false, commits, files, patch: String::new(), untracked: vec![] };
        let patch = PatchRef::Uploaded { id: ArtifactId("art1".into()), truncated: true };
        let w = to_workspace_changes(Some(&c), "headsha", &patch, &TaskId("t1".into()), 7);
        assert_eq!(w.files.len(), 50);
        assert_eq!(w.files_omitted, 10);
        assert_eq!(w.commits.len(), 20);
        assert_eq!((w.total_added, w.total_removed), (118, 59));
        assert!(!w.files[0].path.contains("ghp_0123"), "{}", w.files[0].path);
        assert_eq!(w.files[1].added, None);
        assert_eq!(w.files[2].status, "added");
        assert_eq!(w.patch_artifact_id, Some(ArtifactId("art1".into())));
        assert!(w.patch_truncated);
        assert_eq!((w.head.as_str(), w.after_item.as_str(), w.at), ("headsha", "t1", 7));
        let failed = to_workspace_changes(None, "h", &PatchRef::Failed("boom".into()), &TaskId("t2".into()), 1);
        assert!(failed.files.is_empty() && failed.commits.is_empty() && failed.patch_artifact_id.is_none());
        assert_eq!(failed.patch_error.as_deref(), Some("boom"));
        assert_eq!(workspace_patch_file_name(&WorkspaceId("w".into()), &TaskId("t".into())), "changes-w-t.patch");
    }
}
