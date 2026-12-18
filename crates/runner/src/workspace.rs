//! Shared-workspace items on the owner's PC (spec §6.1, §6.5): every item runs in the one
//! worktree of its workspace, on top of the commits of the items before it; the owner's runner
//! reports the cumulative changes after each item, opens one PR when the workspace is finished,
//! and removes the worktree when it is closed.

use crate::changes::{self, PatchRef};
use crate::config::{CapabilityCfg, CapabilityKind};
use crate::exec::{
    decline, execute, finish_with_retry, preflight, spawn_heartbeat, RunContext, RunDir,
    RunOutcome, RunReport,
};
use crate::git;
use crate::pr::{self, ApiBases, CredsSource, HostKind, DEPARTED_NAME, MISSING_CREDS_MESSAGE};
use crate::prompt::build_workspace_prompt;
use crate::worklog::redact;
use crate::worktree::{self, Worktree};
use anyhow::{anyhow, bail, Context, Result};
use member::RoomClient;
use proto::{
    MemberId, TaskId, TaskState, TaskView, WorkspaceFinished, WorkspaceId, WorkspaceItem,
    WorkspaceSnapshot, WorkspaceState,
};
use std::path::Path;
use tokio::sync::watch;

/// Start of the error `run_workspace_item` returns when the item's changes could not be reported:
/// `serve` then stops taking this workspace's items (a reset to the host's older `head` would
/// lose the item's commit).
pub const REPORT_FAILED: &str = "변경 내용을 방 서버에 알리지 못했습니다";

/// The host keeps at most this many bytes of a finish error (`end_note`).
const END_NOTE_MAX_BYTES: usize = 2048;

/// Display name of a workspace member, or [`DEPARTED_NAME`] when they left (R10).
fn name_of<'a>(snap: &'a WorkspaceSnapshot, member: &MemberId) -> &'a str {
    if &snap.owner.member_id == member {
        return &snap.owner.name;
    }
    snap.members
        .iter()
        .find(|m| &m.member_id == member)
        .map(|m| m.name.as_str())
        .unwrap_or(DEPARTED_NAME)
}

fn first_line(body: &str) -> &str {
    body.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

/// The snapshot entry of `task` (running, queued or finished).
fn item_of<'a>(snap: &'a WorkspaceSnapshot, task: &TaskView) -> Option<&'a WorkspaceItem> {
    snap.current
        .iter()
        .chain(&snap.queue)
        .chain(&snap.history)
        .find(|i| i.id == task.id)
}

/// Commit message of an item: `agent-room: <first line>`, then the requester and the item id.
fn commit_message(task: &TaskView, requester: &str) -> String {
    redact(&format!(
        "agent-room: {}\n\n요청자: {}\nAgent Room 공동 작업 항목 {}",
        pr::pr_title(task),
        requester.replace(['\n', '\r'], " "),
        task.id
    ))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(anyhow!("{e}")))
}

/// Runs one shared-workspace item (spec §6.1 steps 1–8). `Skipped` means nothing was claimed.
/// Once claimed, the item is always finished on the host (`Failed` with a reason for any error,
/// its uncommitted changes undone). A stopped item (`stale_lease`) is a normal end. `Err` when
/// `finish` itself fails, or when the changes of a `Done` item could not be reported (the message
/// then starts with [`REPORT_FAILED`]).
pub async fn run_workspace_item(
    cap: &CapabilityCfg,
    task: &TaskView,
    client: &RoomClient,
    ctx: &RunContext,
) -> Result<RunOutcome> {
    let skip = |reason: String| Ok(RunOutcome::Skipped { reason });
    // 1. The checks `run_task` makes, then the personal-data screen.
    let Some(ws) = task.workspace_id.clone() else {
        return skip("공동 작업 공간 항목이 아닙니다.".into());
    };
    if !proto::is_safe_id(ws.as_str()) {
        return skip(format!(
            "공동 작업 공간 id {:?} 가 올바르지 않아 가져오지 않았습니다.",
            ws.as_str()
        ));
    }
    if cap.kind != CapabilityKind::Code {
        return skip(format!(
            "'{}' 은 코드 작업이 아니어서 공동 작업 공간 항목을 실행할 수 없습니다.",
            cap.name
        ));
    }
    if let Some(reason) = preflight(cap, task, client, ctx).await {
        return skip(reason);
    }
    // 2. The workspace must still be open.
    let snap = match client.workspace(&ws).await {
        Ok(s) => s,
        Err(e) => return skip(format!("공동 작업 공간 상태를 받지 못했습니다: {e}")),
    };
    if snap.state != WorkspaceState::Open {
        return skip("공동 작업 공간이 열려 있지 않아 가져오지 않았습니다.".into());
    }
    // Ruling: spec §6.1 lists the personal-data screen with the step-1 checks; it runs after the
    // open-state check here so a request for a closed workspace is skipped, not claimed and
    // declined (decline claims the item). The AI never sees a declined request either way.
    if let Some(reason) = crate::screen::decline_reason(&task.body) {
        return decline(task, client, ctx, reason).await;
    }
    // 3. Claim (the host checks it is this item's turn).
    let lease = match client.claim(&task.id, &ctx.agent_id).await {
        Ok(c) => c.lease_id,
        Err(e) => return skip(format!("요청을 가져오지 못했습니다: {e}")),
    };
    let (lost_tx, lost_rx) = watch::channel(false);
    let heartbeat = spawn_heartbeat(client, task, &lease, ctx, lost_tx);

    let requester = item_of(&snap, task)
        .map(|i| name_of(&snap, &i.requested_by))
        .unwrap_or(DEPARTED_NAME)
        .to_string();
    let history: Vec<(String, String)> = snap
        .history
        .iter()
        .filter(|i| i.id != task.id)
        .map(|i| {
            (
                name_of(&snap, &i.requested_by).to_string(),
                first_line(&i.body).to_string(),
            )
        })
        .collect();

    // 4–6. Open and reset the worktree, run the AI, commit or undo.
    let mut worktree = None;
    let run = async {
        let wt = open(cap, ctx, client, &snap).await?;
        let head = snap
            .changes
            .as_ref()
            .map(|c| c.head.clone())
            .unwrap_or_else(|| wt.base.clone());
        let reset = (wt.clone(), head.clone());
        blocking(move || worktree::reset_to(&reset.0, &reset.1))
            .await
            .context("작업 복사본을 공식 상태로 되돌리지 못했습니다")?;
        let prompt = build_workspace_prompt(task, &requester, &wt.workdir, &history);
        let dir = RunDir::Workspace {
            wt,
            prompt,
            commit_message: commit_message(task, &requester),
        };
        let out = execute(cap, task, client, ctx, lost_rx, dir, &mut worktree).await;
        Ok::<_, anyhow::Error>((head, out))
    }
    .await;
    let (state, body, artifacts, exit_code) = match run {
        Ok((head, out)) => {
            let out = match out {
                Ok(x) if x.state == TaskState::Done => Ok(x),
                other => {
                    // Failed or stopped: nothing of this item stays in the workspace.
                    undo(worktree.as_ref(), &head).await;
                    other
                }
            };
            match out {
                Ok(x) => (x.state, x.body, x.artifacts, x.exit_code),
                Err(e) => (
                    TaskState::Failed,
                    format!("작업을 처리하지 못했습니다: {e:#}"),
                    vec![],
                    None,
                ),
            }
        }
        Err(e) => (
            TaskState::Failed,
            format!("작업을 처리하지 못했습니다: {e:#}"),
            vec![],
            None,
        ),
    };
    let body = redact(&body);

    // 7. Finish. A stopped item answers `stale_lease`: the normal end of a stop.
    let finished = finish_with_retry(&ctx.finish_retry, || {
        client.finish(&task.id, state, &body, &lease)
    })
    .await;
    drop(heartbeat);
    let reported = match finished {
        Ok(()) => true,
        Err(e) if matches!(e.code(), Some("stale_lease" | "not_claimed")) => {
            // An earlier attempt may have reached the host even though its answer was lost.
            matches!(client.task(&task.id).await, Ok(t) if t.state == state && t.result.as_deref() == Some(body.as_str()))
        }
        Err(e) => return Err(anyhow!(e)).context("작업 완료를 방 서버에 알리지 못했습니다"),
    };
    if !reported && state == TaskState::Done {
        // The host took the item back after it was committed: undo it so the rerun starts clean.
        if let Some(head) = snap
            .changes
            .as_ref()
            .map(|c| c.head.clone())
            .or_else(|| worktree.as_ref().map(|w| w.base.clone()))
        {
            undo(worktree.as_ref(), &head).await;
        }
    }

    // 8. Report the workspace's cumulative changes after a done item.
    if reported && state == TaskState::Done {
        if let Some(wt) = &worktree {
            report_changes(client, ctx, &ws, &task.id, wt).await?;
        }
    }
    Ok(RunOutcome::Finished(RunReport {
        task_id: task.id.clone(),
        state,
        result: body,
        artifacts,
        worktree,
        exit_code,
        declined: None,
    }))
}

/// Opens the workspace's worktree; the first item tells the host its base commit.
async fn open(
    cap: &CapabilityCfg,
    ctx: &RunContext,
    client: &RoomClient,
    snap: &WorkspaceSnapshot,
) -> Result<Worktree> {
    let (source, home, id, base) = (
        cap.workdir.clone(),
        ctx.home.clone(),
        snap.id.clone(),
        snap.base_commit.clone(),
    );
    let wt = blocking(move || worktree::open_workspace(&source, &home, &id, base.as_deref()))
        .await
        .map_err(|e| {
            anyhow!("공동 작업 공간 작업 복사본(git worktree)을 열지 못했습니다: {e:#}")
        })?;
    if snap.base_commit.is_none() {
        client
            .workspace_set_base(&snap.id, &wt.base)
            .await
            .map_err(|e| anyhow!("기준 커밋을 방 서버에 알리지 못했습니다: {e}"))?;
    }
    Ok(wt)
}

/// Puts the worktree back on `head` (only while it still belongs to the owner's repo).
async fn undo(wt: Option<&Worktree>, head: &str) {
    if let Some(wt) = wt.cloned() {
        let head = head.to_string();
        let _ = blocking(move || {
            worktree::verify(&wt)?;
            worktree::reset_to(&wt, &head)
        })
        .await;
    }
}

/// Collects the changes against the workspace base, uploads the patch against the item and
/// reports them with `finish`'s retry rule. A newer report already stored (`stale_report`) is fine.
/// `serve` calls it again for an item whose report failed or never happened (the app stopped
/// between the item's end and its report). Errors start with [`REPORT_FAILED`].
pub async fn report_changes(
    client: &RoomClient,
    ctx: &RunContext,
    ws: &WorkspaceId,
    item: &TaskId,
    wt: &Worktree,
) -> Result<()> {
    let w = wt.clone();
    let collected = blocking(move || {
        worktree::verify(&w)?;
        let head = w.git(&["rev-parse", "HEAD"])?;
        Ok((head, changes::collect(&w)?))
    })
    .await;
    let (head, c) = collected
        .map_err(|e| anyhow!("{REPORT_FAILED}: 변경 내용을 확인하지 못했습니다: {e:#}"))?;
    let patch = match &c {
        Some(c) => {
            let (bytes, truncated) = changes::patch_bytes(&c.patch);
            match client
                .upload_artifact(
                    Some(item),
                    &changes::workspace_patch_file_name(ws, item),
                    bytes,
                )
                .await
            {
                Ok(id) => PatchRef::Uploaded { id, truncated },
                Err(e) => PatchRef::Failed(redact(&e.to_string())),
            }
        }
        None => PatchRef::Failed(String::new()),
    };
    let mut report = changes::to_workspace_changes(c.as_ref(), &head, &patch, item, now_ms());
    if c.is_none() {
        report.patch_error = None;
    }
    match finish_with_retry(&ctx.finish_retry, || {
        client.workspace_report_changes(ws, &report)
    })
    .await
    {
        Ok(()) => Ok(()),
        Err(e) if e.code() == Some("stale_report") => Ok(()),
        Err(e) => Err(anyhow!("{REPORT_FAILED}: {e}")),
    }
}

/// Finishes a workspace in `finishing` (spec §6.5): puts the worktree on the official `head`,
/// refuses to push secret-looking files, pushes the branch and opens one PR (an open PR of the
/// branch from an earlier attempt is reused), then reports `finished { pr_url }` and removes the
/// worktree, keeping the local branch. Any failure is reported as `finished { error }` (no
/// absolute paths) and the worktree is kept. `Err` only when the report itself fails.
pub async fn finish_workspace(
    snap: &WorkspaceSnapshot,
    cap: &CapabilityCfg,
    client: &RoomClient,
    ctx: &RunContext,
    creds: &dyn CredsSource,
    api: &ApiBases,
) -> Result<()> {
    if !proto::is_safe_id(snap.id.as_str()) {
        bail!(
            "공동 작업 공간 id {:?} 가 올바르지 않습니다",
            snap.id.as_str()
        );
    }
    let result = match open_pr(snap, cap, ctx, creds, api).await {
        Ok((url, wt)) => {
            let done = WorkspaceFinished {
                pr_url: Some(url),
                error: None,
            };
            client
                .workspace_finished(&snap.id, &done)
                .await
                .map_err(|e| anyhow!("마무리 결과를 방 서버에 알리지 못했습니다: {e}"))?;
            let path = wt.path.clone();
            let _ = blocking(move || {
                let p = path
                    .to_str()
                    .context("작업 복사본 경로가 UTF-8 이 아닙니다")?;
                worktree::git(&wt.source, &["worktree", "remove", "--force", p])?;
                Ok(())
            })
            .await;
            let _ = std::fs::remove_dir_all(ctx.home.join("workspaces").join(snap.id.as_str()));
            return Ok(());
        }
        Err(e) => e,
    };
    let mut note = redact(&format!("{result:#}"));
    if note.len() > END_NOTE_MAX_BYTES {
        let mut end = END_NOTE_MAX_BYTES - 3;
        while !note.is_char_boundary(end) {
            end -= 1;
        }
        note.truncate(end);
        note.push('…');
    }
    client
        .workspace_finished(
            &snap.id,
            &WorkspaceFinished {
                pr_url: None,
                error: Some(note),
            },
        )
        .await
        .map_err(|e| anyhow!("마무리 결과를 방 서버에 알리지 못했습니다: {e}"))
}

/// Everything of [`finish_workspace`] up to the PR URL.
async fn open_pr(
    snap: &WorkspaceSnapshot,
    cap: &CapabilityCfg,
    ctx: &RunContext,
    creds: &dyn CredsSource,
    api: &ApiBases,
) -> Result<(String, Worktree)> {
    let Some(base) = snap.base_commit.clone() else {
        bail!("아직 끝난 요청이 없어 PR 을 만들 변경이 없습니다.")
    };
    let head = snap
        .changes
        .as_ref()
        .map(|c| c.head.clone())
        .unwrap_or_else(|| base.clone());
    let (source, home, id) = (cap.workdir.clone(), ctx.home.clone(), snap.id.clone());
    let wt = blocking(move || {
        let wt = worktree::open_workspace(&source, &home, &id, Some(&base))?;
        worktree::verify(&wt)?;
        worktree::reset_to(&wt, &head)?;
        Ok(wt)
    })
    .await
    .map_err(|e| anyhow!("공동 작업 공간 작업 복사본을 준비하지 못했습니다: {e:#}"))?;
    let w = wt.clone();
    let (has_commits, blocked, ai_setup) = blocking(move || {
        let has = !w
            .git(&["rev-list", &format!("{}..HEAD", w.base)])?
            .trim()
            .is_empty();
        Ok((
            has,
            worktree::pushed_secrets(&w)?,
            worktree::ai_setup_changes(&w).unwrap_or_default(),
        ))
    })
    .await
    .context("올릴 파일을 검사하지 못했습니다")?;
    if !has_commits {
        bail!("커밋된 변경이 없어 PR 을 만들지 않았습니다.");
    }
    if !blocked.is_empty() {
        bail!("비밀 값이 들어 있을 수 있는 파일이 커밋에 있어 push 와 PR 을 하지 않았습니다. 주인 PC 의 작업 복사본은 남겨 두었습니다.\n{}", crate::exec::held_list(&blocked));
    }
    let remote = git::origin_url(&wt).await?;
    let host = git::detect_host(&remote).ok_or_else(|| {
        anyhow!("origin 이 GitHub 또는 Bitbucket 저장소가 아니어서 PR 을 만들 수 없습니다.")
    })?;
    let creds = creds
        .get(HostKind::of(&host))?
        .ok_or_else(|| anyhow!(MISSING_CREDS_MESSAGE))?;
    let base_branch = git::default_branch(&wt).await;
    git::push_branch(&wt, &wt.branch).await.map_err(|e| {
        anyhow!(
            "브랜치 {} 를 푸시하지 못했습니다: {}",
            wt.branch,
            redact(&format!("{e:#}"))
        )
    })?;
    let title = pr::workspace_pr_title(snap);
    let body = pr::workspace_pr_body(snap, &snap.history, &ai_setup);
    let url = match pr::open_pr(api, &host, &creds, &wt.branch, &base_branch, &title, &body).await {
        Ok(url) => url,
        // A finish that ran before (the app restarted mid-finish) already opened it.
        Err(e) => match pr::find_open_pr(api, &host, &creds, &wt.branch).await {
            Ok(Some(url)) => url,
            _ => return Err(e),
        },
    };
    Ok((url, wt))
}

/// Removes the workspace's worktree folder (`<home>/workspaces/<id>`) and, with `delete_branch`,
/// its local branch. Doing it again changes nothing.
pub fn discard_workspace(
    home: &Path,
    source: &Path,
    id: &WorkspaceId,
    delete_branch: bool,
) -> Result<()> {
    if !proto::is_safe_id(id.as_str()) {
        bail!("공동 작업 공간 id {:?} 가 올바르지 않습니다", id.as_str());
    }
    let dir = home.join("workspaces").join(id.as_str());
    let wt = dir.join("wt");
    if std::fs::symlink_metadata(&wt).is_ok() {
        if let Some(p) = wt.to_str() {
            let _ = worktree::git(source, &["worktree", "remove", "--force", p]);
        }
    }
    if std::fs::symlink_metadata(&dir).is_ok() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("{} 를 지우지 못했습니다", dir.display()))?;
    }
    let _ = worktree::git(source, &["worktree", "prune"]);
    if delete_branch {
        let branch = worktree::workspace_branch(id);
        if worktree::git(
            source,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
        .is_ok()
        {
            worktree::git(source, &["branch", "-D", &branch])
                .context("공동 작업 공간 브랜치를 지우지 못했습니다")?;
        }
    }
    Ok(())
}
