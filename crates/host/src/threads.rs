//! Task threads: messages, the per-thread cap, the claimer's worklog.
//!
//! Every message a task ever gets is stored and broadcast, including the host's own `Result`,
//! `Failure` and `System` notices, so a task cannot vanish silently. Only messages that clients
//! post count toward the cap; the host's notices never do.

use crate::api::{internal, ApiError, Caller, Shared};
use crate::store::Store;
use crate::HostState;
use anyhow::{bail, Result};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use crate::queue::visible_task;
use crate::workspaces::{append_ws_message, audience_for_task, bump_seq};
use proto::{AgentId, AnsweredBy, Event, Message, MessageId, MsgKind, PostMessage, TaskId, TaskState, WorklogEntry, WorklogKind, WorkspaceId, WsMsgKind};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::json;

/// Largest message body, in bytes.
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
/// Most entries in one worklog batch.
const MAX_WORKLOG_BATCH: usize = 1000;
/// Author of the host's own `System` messages.
const HOST_AUTHOR: &str = "host";

fn kind_str(k: MsgKind) -> &'static str {
    match k {
        MsgKind::Request => "request",
        MsgKind::Question => "question",
        MsgKind::Answer => "answer",
        MsgKind::Result => "result",
        MsgKind::Failure => "failure",
        MsgKind::System => "system",
    }
}

fn parse_kind(s: &str) -> Result<MsgKind> {
    Ok(match s {
        "request" => MsgKind::Request,
        "question" => MsgKind::Question,
        "answer" => MsgKind::Answer,
        "result" => MsgKind::Result,
        "failure" => MsgKind::Failure,
        "system" => MsgKind::System,
        other => bail!("unknown message kind {other:?} in store"),
    })
}

fn answered_str(a: AnsweredBy) -> &'static str {
    match a {
        AnsweredBy::Ai => "ai",
        AnsweredBy::Human => "human",
    }
}

fn worklog_kind_str(k: WorklogKind) -> &'static str {
    match k {
        WorklogKind::Read => "read",
        WorklogKind::Edit => "edit",
        WorklogKind::Command => "command",
        WorklogKind::Note => "note",
        WorklogKind::Usage => "usage",
        WorklogKind::Changes => "changes",
        WorklogKind::Unknown => "unknown",
    }
}

const MSG_COLS: &str = "id, task_id, from_agent, kind, body, needs_human, answered_by, at";

fn message_from_row(r: &rusqlite::Row<'_>) -> Result<Message> {
    Ok(Message {
        id: MessageId(r.get(0)?),
        task_id: TaskId(r.get(1)?),
        from: AgentId(r.get(2)?),
        kind: parse_kind(&r.get::<_, String>(3)?)?,
        body: r.get(4)?,
        needs_human: r.get::<_, i64>(5)? != 0,
        answered_by: match r.get::<_, Option<String>>(6)?.as_deref() {
            None => None,
            Some("ai") => Some(AnsweredBy::Ai),
            Some("human") => Some(AnsweredBy::Human),
            Some(other) => bail!("unknown answered_by {other:?} in store"),
        },
        at: r.get(7)?,
    })
}

/// Inserts a message inside an open transaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_message(
    tx: &rusqlite::Transaction<'_>,
    task: &TaskId,
    from: &AgentId,
    kind: MsgKind,
    body: &str,
    needs_human: bool,
    answered_by: Option<AnsweredBy>,
    now: i64,
) -> Result<Message> {
    let id = MessageId::new();
    tx.execute(
        "INSERT INTO messages (id, task_id, from_agent, kind, body, needs_human, answered_by, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        (id.as_str(), task.as_str(), from.as_str(), kind_str(kind), body, needs_human as i64, answered_by.map(answered_str), now),
    )?;
    Ok(Message { id, task_id: task.clone(), from: from.clone(), kind, body: body.to_string(), needs_human, answered_by, at: now })
}

/// Shared-conversation notice when an item's thread reaches the message cap (plan R9).
pub(crate) const PAUSED_NOTICE: &str = "대화 상한에 닿아 작업이 멈췄습니다. 주인이 이어 가기를 누르면 다시 시작합니다.";

/// Stores a client message inside the caller's transaction, counts it, and pauses the task when
/// the count reaches `cap`. `workspace` of the outcome is left `None` for the caller to fill.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_in_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &TaskId,
    from: &AgentId,
    kind: MsgKind,
    body: &str,
    needs_human: bool,
    answered_by: Option<AnsweredBy>,
    cap: u32,
    now: i64,
) -> Result<PostOutcome> {
    let row: Option<(String, i64)> = tx
        .query_row("SELECT state, msg_count FROM tasks WHERE id = ?1", [task.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((state, count)) = row else { return Ok(PostOutcome::NoTask) };
    match state.as_str() {
        "paused" => return Ok(PostOutcome::Paused),
        "done" | "failed" => return Ok(PostOutcome::Closed),
        _ => {}
    }
    let message = insert_message(tx, task, from, kind, body, needs_human, answered_by, now)?;
    let count = count + 1;
    let mut notice = None;
    if count >= i64::from(cap) {
        tx.execute("UPDATE tasks SET state = 'paused', paused_from = ?1, msg_count = ?2 WHERE id = ?3", (&state, count, task.as_str()))?;
        let text = format!("메시지가 {cap}개에 이르러 대화 상한에서 멈췄습니다. 방장이 이어 가면 다시 시작합니다.");
        notice = Some(insert_message(tx, task, &AgentId(HOST_AUTHOR.into()), MsgKind::System, &text, false, None, now)?);
        Store::audit(tx, HOST_AUTHOR, "thread_paused", task.as_str(), now)?;
    } else {
        tx.execute("UPDATE tasks SET msg_count = ?1 WHERE id = ?2", (count, task.as_str()))?;
    }
    Ok(PostOutcome::Stored { message, notice, workspace: None })
}

/// What posting to a thread did.
#[allow(clippy::large_enum_variant)]
pub(crate) enum PostOutcome {
    /// Stored; `notice` is the host's pause message when this post reached the cap; `workspace`
    /// is the shared workspace whose snapshot changed.
    Stored { message: Message, notice: Option<Message>, workspace: Option<WorkspaceId> },
    Paused,
    Closed,
    NoTask,
}

impl Store {
    /// Stores a client message, counts it, and pauses the task when the count reaches `cap`. A
    /// question on a shared-workspace item always needs a human and is mirrored into the shared
    /// conversation (with a `seq` bump) in the same transaction.
    pub(crate) fn post_message(&mut self, task: &TaskId, m: &PostMessage, cap: u32, now: i64) -> Result<PostOutcome> {
        let tx = self.conn.transaction()?;
        let ws: Option<WorkspaceId> = tx
            .query_row("SELECT workspace_id FROM tasks WHERE id = ?1", [task.as_str()], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .map(WorkspaceId);
        let needs_human = m.needs_human || (ws.is_some() && m.kind == MsgKind::Question);
        let outcome = post_in_tx(&tx, task, &m.from, m.kind, &m.body, needs_human, m.answered_by, cap, now)?;
        let PostOutcome::Stored { message, notice, .. } = outcome else { return Ok(outcome) };
        if let Some(ws) = &ws {
            let mirrored = m.kind == MsgKind::Question;
            if mirrored {
                append_ws_message(&tx, ws, None, WsMsgKind::Question, Some(task), None, Some(&message.id), &m.body, now)?;
            }
            if notice.is_some() {
                append_ws_message(&tx, ws, None, WsMsgKind::System, Some(task), None, None, PAUSED_NOTICE, now)?;
            }
            if mirrored || notice.is_some() {
                bump_seq(&tx, ws)?;
            }
        }
        tx.commit()?;
        Ok(PostOutcome::Stored { message, notice, workspace: ws })
    }

    /// Resets the cap window of a paused thread and restores its pre-pause state. A restored
    /// claim gets a fresh lease window, since the claimer may have been blocked meanwhile.
    /// The task's restored state, the note and, for a shared-workspace item, its workspace (whose
    /// `seq` went up in the same transaction).
    #[allow(clippy::type_complexity)]
    pub(crate) fn resume_thread(&mut self, task: &TaskId, lease_ms: i64, now: i64) -> Result<Option<(TaskState, Message, Option<WorkspaceId>)>> {
        let tx = self.conn.transaction()?;
        let from: Option<(String, Option<String>)> = {
            let mut stmt = tx.prepare("SELECT state, paused_from FROM tasks WHERE id = ?1")?;
            let mut rows = stmt.query([task.as_str()])?;
            rows.next()?.map(|r| Ok::<_, rusqlite::Error>((r.get(0)?, r.get(1)?))).transpose()?
        };
        let Some((state, paused_from)) = from else { bail!("unknown task {task}") };
        if state != "paused" {
            return Ok(None);
        }
        let back = paused_from.unwrap_or_else(|| "queued".into());
        tx.execute(
            "UPDATE tasks SET state = ?1, paused_from = NULL, msg_count = 0, lease_until = CASE WHEN ?1 = 'claimed' THEN ?2 ELSE lease_until END WHERE id = ?3",
            (&back, now + lease_ms, task.as_str()),
        )?;
        let note = insert_message(&tx, task, &AgentId(HOST_AUTHOR.into()), MsgKind::System, "방장이 대화를 다시 시작했습니다.", false, None, now)?;
        Store::audit(&tx, "owner", "thread_resumed", task.as_str(), now)?;
        let ws: Option<String> = tx.query_row("SELECT workspace_id FROM tasks WHERE id = ?1", [task.as_str()], |r| r.get(0))?;
        let ws = ws.map(WorkspaceId);
        if let Some(ws) = &ws {
            crate::workspaces::bump_seq(&tx, ws)?;
        }
        tx.commit()?;
        let state = if back == "claimed" { TaskState::Claimed } else { TaskState::Queued };
        Ok(Some((state, note, ws)))
    }

    pub(crate) fn messages_after(&self, task: &TaskId, after: Option<&MessageId>) -> Result<Option<Vec<Message>>> {
        // Ids are ULIDs but two messages in the same millisecond may not sort by id, so the
        // thread's order is insertion order (rowid).
        let floor: i64 = match after {
            None => 0,
            Some(a) => {
                let mut stmt = self.conn.prepare("SELECT rowid FROM messages WHERE id = ?1 AND task_id = ?2")?;
                let mut rows = stmt.query((a.as_str(), task.as_str()))?;
                match rows.next()? {
                    Some(r) => r.get(0)?,
                    None => return Ok(None),
                }
            }
        };
        let mut stmt = self.conn.prepare(&format!("SELECT {MSG_COLS} FROM messages WHERE task_id = ?1 AND rowid > ?2 ORDER BY rowid"))?;
        let mut rows = stmt.query((task.as_str(), floor))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(message_from_row(r)?);
        }
        Ok(Some(out))
    }

    /// Appends entries in order. When the task is the running item of a shared workspace the
    /// workspace's `seq` goes up once in the same transaction and its id is returned.
    pub(crate) fn append_worklog(&mut self, task: &TaskId, entries: &[WorklogEntry]) -> Result<Option<WorkspaceId>> {
        let tx = self.conn.transaction()?;
        for e in entries {
            tx.execute(
                "INSERT INTO worklog (task_id, at, kind, text) VALUES (?1, ?2, ?3, ?4)",
                (task.as_str(), e.at, worklog_kind_str(e.kind), &e.text),
            )?;
        }
        let running_item: Option<String> = tx
            .query_row(
                "SELECT workspace_id FROM tasks WHERE id = ?1 AND workspace_id IS NOT NULL AND state IN ('claimed', 'paused')",
                [task.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let ws = running_item.filter(|_| !entries.is_empty()).map(WorkspaceId);
        if let Some(ws) = &ws {
            bump_seq(&tx, ws)?;
        }
        tx.commit()?;
        Ok(ws)
    }

    pub(crate) fn worklog(&self, task: &TaskId) -> Result<Vec<WorklogEntry>> {
        let mut stmt = self.conn.prepare("SELECT at, kind, text FROM worklog WHERE task_id = ?1 ORDER BY id")?;
        let mut rows = stmt.query([task.as_str()])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let kind = match r.get::<_, String>(1)?.as_str() {
                "read" => WorklogKind::Read,
                "edit" => WorklogKind::Edit,
                "command" => WorklogKind::Command,
                "note" => WorklogKind::Note,
                "usage" => WorklogKind::Usage,
                "changes" => WorklogKind::Changes,
                // Written by a newer host version sharing this database: still readable.
                _ => WorklogKind::Unknown,
            };
            out.push(WorklogEntry { at: r.get(0)?, kind, text: r.get(2)? });
        }
        Ok(out)
    }
}

/// Stores `Event::NewMessage` for the thread's readers: every member may read every thread
/// (spec §12.4), except shared-workspace items, which only their participants hear about.
pub(crate) fn announce_message(state: &HostState, m: &Message) -> Result<()> {
    state.publish(audience_for_task(state, &m.task_id)?, Event::NewMessage(m.clone()));
    Ok(())
}

/// The events of a thread that just reached its cap: the host's notice, the paused state.
pub(crate) fn announce_paused(state: &HostState, notice: &Message) -> Result<()> {
    let task = &notice.task_id;
    let audience = audience_for_task(state, task)?;
    state.publish(audience.clone(), Event::NewMessage(notice.clone()));
    state.publish(audience.clone(), Event::TaskStateChanged { task_id: task.clone(), state: TaskState::Paused });
    state.publish(audience, Event::ThreadPaused { task_id: task.clone() });
    Ok(())
}

/// Owner API: lets a paused thread continue.
pub(crate) fn resume(state: &HostState, task: &TaskId) -> Result<()> {
    let out = state.store.lock().unwrap().resume_thread(task, crate::queue::LEASE_MS, state.now())?;
    let Some((restored, note, ws)) = out else { bail!("task {task} is not paused") };
    announce_message(state, &note)?;
    state.publish(audience_for_task(state, task)?, Event::TaskStateChanged { task_id: task.clone(), state: restored });
    if let Some(ws) = &ws {
        crate::workspaces::publish_changed(state, ws)?;
    }
    Ok(())
}

// ---- HTTP handlers ----

pub(crate) async fn post_message(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(m): Json<PostMessage>,
) -> Result<Json<Message>, ApiError> {
    if matches!(m.kind, MsgKind::System | MsgKind::Result | MsgKind::Failure) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad_kind"));
    }
    if m.body.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "empty_message"));
    }
    if m.body.len() > MAX_BODY_BYTES {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "message_too_large"));
    }
    let id = TaskId(id);
    let outcome = {
        let mut store = state.store.lock().unwrap();
        let task = visible_task(&store, &id, &member)?;
        match store.agent_row(&m.from).map_err(internal)? {
            Some(a) if a.member == member => {}
            _ => return Err(ApiError(StatusCode::FORBIDDEN, "not_your_agent")),
        }
        if m.from != task.from_agent && task.claimed_by.as_ref() != Some(&m.from) {
            return Err(ApiError(StatusCode::FORBIDDEN, "not_participant"));
        }
        // A workspace item's questions are answered in the shared conversation, where the
        // first answer closes them for everyone (spec §5.2); never straight into its thread.
        if task.workspace_id.is_some() && m.kind == MsgKind::Answer {
            return Err(ApiError(StatusCode::CONFLICT, "use_workspace"));
        }
        store.post_message(&id, &m, state.thread_cap, state.now()).map_err(internal)?
    };
    match outcome {
        PostOutcome::NoTask => Err(ApiError(StatusCode::NOT_FOUND, "unknown_task")),
        PostOutcome::Paused => Err(ApiError(StatusCode::LOCKED, "thread_paused")),
        PostOutcome::Closed => Err(ApiError(StatusCode::CONFLICT, "task_finished")),
        PostOutcome::Stored { message, notice, workspace } => {
            announce_message(&state, &message).map_err(internal)?;
            if let Some(ws) = &workspace {
                crate::workspaces::publish_changed(&state, ws).map_err(internal)?;
            }
            if let Some(n) = notice {
                announce_paused(&state, &n).map_err(internal)?;
            }
            Ok(Json(message))
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct AfterQuery {
    after: Option<String>,
}

pub(crate) async fn get_messages(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Query(q): Query<AfterQuery>,
) -> Result<Json<Vec<Message>>, ApiError> {
    let id = TaskId(id);
    let store = state.store.lock().unwrap();
    visible_task(&store, &id, &member)?;
    let after = q.after.map(MessageId);
    store
        .messages_after(&id, after.as_ref())
        .map_err(internal)?
        .map(Json)
        .ok_or(ApiError(StatusCode::NOT_FOUND, "unknown_message"))
}

/// Body: a JSON array of `WorklogEntry`, appended in order. Only the claimer's member may post.
pub(crate) async fn post_worklog(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(entries): Json<Vec<WorklogEntry>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if entries.len() > MAX_WORKLOG_BATCH {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "worklog_batch_too_large"));
    }
    let id = TaskId(id);
    let ws = {
        let mut store = state.store.lock().unwrap();
        let task = visible_task(&store, &id, &member)?;
        let Some(claimer) = task.claimed_by else { return Err(ApiError(StatusCode::FORBIDDEN, "not_claimer")) };
        match store.agent_row(&claimer).map_err(internal)? {
            Some(a) if a.member == member => {}
            _ => return Err(ApiError(StatusCode::FORBIDDEN, "not_claimer")),
        }
        store.append_worklog(&id, &entries).map_err(internal)?
    };
    if let Some(ws) = &ws {
        crate::workspaces::publish_changed(&state, ws).map_err(internal)?;
    }
    Ok(Json(json!({ "appended": entries.len() })))
}

pub(crate) async fn get_worklog(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<Vec<WorklogEntry>>, ApiError> {
    let id = TaskId(id);
    let store = state.store.lock().unwrap();
    visible_task(&store, &id, &member)?;
    store.worklog(&id).map(Json).map_err(internal)
}
