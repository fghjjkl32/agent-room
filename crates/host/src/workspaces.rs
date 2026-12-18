//! Shared workspaces: storage, the snapshot every participant sees, its `seq` and byte cache.
//!
//! Every write that changes what the snapshot shows runs in one transaction that also calls
//! [`bump_seq`]. The snapshot is a pure function of the database plus who is online, and its bytes
//! are cached per `seq` in `HostState.ws_cache`, so one `seq` always maps to one byte string.

use crate::api::{internal, ApiError, Caller, Shared};
use crate::store::Store;
use crate::threads::{PostOutcome, MAX_BODY_BYTES, PAUSED_NOTICE};
use crate::{queue, threads, Audience, HostState};
use anyhow::{bail, Result};
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use proto::{
    AgentId, AnsweredBy, ArtifactId, Autonomy, Event, ItemState, MemberId, Message, MessageId,
    MsgKind, NewTask, NewWorkspace, RoomId, Target, TaskId, TaskState, TaskView, WorklogEntry, WorkspaceBase,
    WorkspaceChanges, WorkspaceChangesReport, WorkspaceFinished, WorkspaceId, WorkspaceInvite,
    WorkspaceItem, WorkspaceMember, WorkspaceMessage, WorkspacePhase, WorkspacePost,
    WorkspaceRequest, WorkspaceRole, WorkspaceSnapshot, WorkspaceState, WorkspaceStop,
    WorkspaceSummary, WsMsgKind,
};
use rusqlite::{OptionalExtension, Transaction};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;

/// Snapshot keeps this many newest conversation messages.
const CONVERSATION_LIMIT: usize = 300;
/// Snapshot keeps this many newest worklog lines of the shown item.
const WORKLOG_LIMIT: usize = 500;
/// Snapshot keeps this many newest finished items.
const HISTORY_LIMIT: usize = 50;

/// The parts of a workspace row the handlers check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceRow {
    pub(crate) id: WorkspaceId,
    pub(crate) owner_member: MemberId,
    pub(crate) agent_id: AgentId,
    pub(crate) capability: String,
    pub(crate) state: WorkspaceState,
    pub(crate) seq: u64,
    pub(crate) head_commit: Option<String>,
    pub(crate) base_commit: Option<String>,
}

fn parse_ws_state(s: &str) -> Result<WorkspaceState> {
    Ok(match s {
        "open" => WorkspaceState::Open,
        "finishing" => WorkspaceState::Finishing,
        "finished" => WorkspaceState::Finished,
        "closed" => WorkspaceState::Closed,
        other => bail!("unknown workspace state {other:?} in store"),
    })
}

fn msg_kind_str(k: WsMsgKind) -> &'static str {
    match k {
        WsMsgKind::Chat => "chat",
        WsMsgKind::Request => "request",
        WsMsgKind::Question => "question",
        WsMsgKind::Answer => "answer",
        WsMsgKind::Result => "result",
        WsMsgKind::Failure => "failure",
        WsMsgKind::System => "system",
    }
}

fn parse_msg_kind(s: &str) -> Result<WsMsgKind> {
    Ok(match s {
        "chat" => WsMsgKind::Chat,
        "request" => WsMsgKind::Request,
        "question" => WsMsgKind::Question,
        "answer" => WsMsgKind::Answer,
        "result" => WsMsgKind::Result,
        "failure" => WsMsgKind::Failure,
        "system" => WsMsgKind::System,
        other => bail!("unknown workspace message kind {other:?} in store"),
    })
}

/// Item state from the task state and the item's end reason (plan R6).
fn item_state(task_state: &str, end_reason: Option<&str>) -> Result<ItemState> {
    Ok(match (task_state, end_reason) {
        ("queued", _) => ItemState::Queued,
        ("claimed" | "paused", _) => ItemState::Running,
        ("done", _) => ItemState::Done,
        ("failed", Some("cancelled")) => ItemState::Cancelled,
        ("failed", Some("stopped")) => ItemState::Stopped,
        ("failed", _) => ItemState::Failed,
        (other, _) => bail!("unknown task state {other:?} in store"),
    })
}

/// Last path component only: the snapshot never carries an absolute path (spec §3.3 rule 9).
fn last_component(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// Raises the workspace's `seq` by one inside the caller's transaction and returns the new value.
pub(crate) fn bump_seq(tx: &Transaction<'_>, id: &WorkspaceId) -> Result<u64> {
    let seq: Option<i64> = tx
        .query_row(
            "UPDATE workspaces SET seq = seq + 1 WHERE id = ?1 RETURNING seq",
            [id.as_str()],
            |r| r.get(0),
        )
        .optional()?;
    match seq {
        Some(s) => Ok(s as u64),
        None => bail!("unknown workspace {id}"),
    }
}

fn next_position(tx: &Transaction<'_>, table: &str, ws: &WorkspaceId) -> Result<i64> {
    Ok(tx.query_row(
        &format!("SELECT COALESCE(MAX(position), 0) + 1 FROM {table} WHERE workspace_id = ?1"),
        [ws.as_str()],
        |r| r.get(0),
    )?)
}

/// Appends a message to the shared conversation inside the caller's transaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn append_ws_message(
    tx: &Transaction<'_>,
    ws: &WorkspaceId,
    by: Option<&MemberId>,
    kind: WsMsgKind,
    item: Option<&TaskId>,
    reply_to: Option<&MessageId>,
    thread_msg: Option<&MessageId>,
    body: &str,
    now: i64,
) -> Result<WorkspaceMessage> {
    let id = MessageId::new();
    let position = next_position(tx, "workspace_messages", ws)?;
    tx.execute(
        "INSERT INTO workspace_messages (id, workspace_id, position, by_member, kind, item_id, reply_to, thread_msg, body, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        (
            id.as_str(),
            ws.as_str(),
            position,
            by.map(MemberId::as_str),
            msg_kind_str(kind),
            item.map(TaskId::as_str),
            reply_to.map(MessageId::as_str),
            thread_msg.map(MessageId::as_str),
            body,
            now,
        ),
    )?;
    Ok(WorkspaceMessage {
        id,
        kind,
        by_member: by.cloned(),
        item_id: item.cloned(),
        reply_to: reply_to.cloned(),
        body: body.to_string(),
        answered: false,
        at: now,
    })
}

/// Raw item row as read for the snapshot.
struct ItemRow {
    item: WorkspaceItem,
    started: bool,
}

impl Store {
    /// Creates an open workspace with the owner and the invited members (`(id, name)`), one
    /// `system` notice per invited member, `seq` 1 and branch `agent-room/ws-<id>`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create_workspace(
        &mut self,
        room: &RoomId,
        owner: &MemberId,
        agent: &AgentId,
        capability: &str,
        repo: Option<&str>,
        folder_name: &str,
        title: &str,
        members: &[(MemberId, String)],
        now: i64,
    ) -> Result<WorkspaceId> {
        let id = WorkspaceId::new();
        let branch = format!("agent-room/ws-{id}");
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO workspaces (id, room_id, title, owner_member, agent_id, capability, repo, folder_name, branch, state, seq, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'open', 1, ?10)",
            (id.as_str(), room.as_str(), title, owner.as_str(), agent.as_str(), capability, repo, last_component(folder_name), &branch, now),
        )?;
        tx.execute(
            "INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?1, ?2, 'owner', ?3)",
            (id.as_str(), owner.as_str(), now),
        )?;
        for (member, name) in members {
            tx.execute(
                "INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?1, ?2, 'participant', ?3)",
                (id.as_str(), member.as_str(), now),
            )?;
            append_ws_message(
                &tx,
                &id,
                None,
                WsMsgKind::System,
                None,
                None,
                None,
                &format!("{name} 님이 참여했습니다."),
                now,
            )?;
        }
        Store::audit(&tx, owner.as_str(), "workspace_created", id.as_str(), now)?;
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn workspace_row(&self, id: &WorkspaceId) -> Result<Option<WorkspaceRow>> {
        let row = self
            .conn
            .query_row(
                "SELECT owner_member, agent_id, capability, state, seq, head_commit, base_commit FROM workspaces WHERE id = ?1",
                [id.as_str()],
                |r| {
                    let state = parse_ws_state(&r.get::<_, String>(3)?)
                        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, e.into()))?;
                    Ok(WorkspaceRow {
                        id: id.clone(),
                        owner_member: MemberId(r.get(0)?),
                        agent_id: AgentId(r.get(1)?),
                        capability: r.get(2)?,
                        state,
                        seq: r.get::<_, i64>(4)? as u64,
                        head_commit: r.get(5)?,
                        base_commit: r.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Whether the member is a present participant (owner included) of the workspace.
    pub(crate) fn is_participant(&self, id: &WorkspaceId, member: &MemberId) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM workspace_members WHERE workspace_id = ?1 AND member_id = ?2 AND left_at IS NULL",
            (id.as_str(), member.as_str()),
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Present participants, owner first, then in join order.
    pub(crate) fn participants(&self, id: &WorkspaceId) -> Result<Vec<MemberId>> {
        let mut stmt = self.conn.prepare(
            "SELECT member_id FROM workspace_members WHERE workspace_id = ?1 AND left_at IS NULL
             ORDER BY role = 'owner' DESC, joined_at, rowid",
        )?;
        let rows = stmt.query_map([id.as_str()], |r| r.get::<_, String>(0))?;
        Ok(rows
            .map(|r| r.map(MemberId))
            .collect::<std::result::Result<_, _>>()?)
    }

    /// Open or finishing workspaces the member is present in, oldest first.
    pub(crate) fn open_workspaces_of(&self, member: &MemberId) -> Result<Vec<WorkspaceId>> {
        let mut stmt = self.conn.prepare(
            "SELECT w.id FROM workspaces w JOIN workspace_members wm ON wm.workspace_id = w.id
             WHERE wm.member_id = ?1 AND wm.left_at IS NULL AND w.state IN ('open', 'finishing')
             ORDER BY w.created_at, w.rowid",
        )?;
        let rows = stmt.query_map([member.as_str()], |r| r.get::<_, String>(0))?;
        Ok(rows
            .map(|r| r.map(WorkspaceId))
            .collect::<std::result::Result<_, _>>()?)
    }

    /// The open (or finishing) workspace of this agent's capability, if any.
    pub(crate) fn open_workspace_for(
        &self,
        agent: &AgentId,
        capability: &str,
    ) -> Result<Option<WorkspaceId>> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM workspaces WHERE agent_id = ?1 AND capability = ?2 AND state IN ('open', 'finishing') LIMIT 1",
                (agent.as_str(), capability),
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.map(WorkspaceId))
    }

    /// The workspace a task is an item of.
    pub(crate) fn task_workspace(&self, task: &TaskId) -> Result<Option<WorkspaceId>> {
        let id: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT workspace_id FROM tasks WHERE id = ?1",
                [task.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.flatten().map(WorkspaceId))
    }

    /// The queued item with the lowest position: the only one the owner's agent may claim.
    pub(crate) fn ws_front(&self, id: &WorkspaceId) -> Result<Option<TaskId>> {
        let t: Option<String> = self
            .conn
            .query_row(
                "SELECT wi.task_id FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
                 WHERE wi.workspace_id = ?1 AND t.state = 'queued' ORDER BY wi.position LIMIT 1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(t.map(TaskId))
    }

    /// The item being run (claimed or paused), if any.
    pub(crate) fn ws_running(&self, id: &WorkspaceId) -> Result<Option<TaskId>> {
        let t: Option<String> = self
            .conn
            .query_row(
                "SELECT wi.task_id FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
                 WHERE wi.workspace_id = ?1 AND t.state IN ('claimed', 'paused') ORDER BY wi.position LIMIT 1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(t.map(TaskId))
    }

    /// Queues a request: its task (target and sender = the owner's agent, autonomy A, no
    /// attachments), its item row and its `request` message, in one transaction with a `seq` bump.
    pub(crate) fn add_item(
        &mut self,
        room: &RoomId,
        ws: &WorkspaceRow,
        by: &MemberId,
        body: &str,
        now: i64,
    ) -> Result<WorkspaceItem> {
        let tx = self.conn.transaction()?;
        let new = NewTask {
            from_agent: ws.agent_id.clone(),
            target: Target::Agent(ws.agent_id.clone()),
            kind: ws.capability.clone(),
            body: body.to_string(),
            autonomy: Some(Autonomy::A),
            attachments: vec![],
        };
        let task = Store::create_task_tx(&tx, room, &new, Autonomy::A, Some(&ws.id), now)?;
        let position = next_position(&tx, "workspace_items", &ws.id)?;
        tx.execute(
            "INSERT INTO workspace_items (task_id, workspace_id, requested_by, position) VALUES (?1, ?2, ?3, ?4)",
            (task.as_str(), ws.id.as_str(), by.as_str(), position),
        )?;
        append_ws_message(
            &tx,
            &ws.id,
            Some(by),
            WsMsgKind::Request,
            Some(&task),
            None,
            None,
            body,
            now,
        )?;
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(WorkspaceItem {
            id: task,
            requested_by: by.clone(),
            body: body.to_string(),
            state: ItemState::Queued,
            created_at: now,
            started_at: None,
            ended_at: None,
            result: None,
            commit: None,
        })
    }

    fn ws_items(&self, id: &WorkspaceId) -> Result<Vec<ItemRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT wi.task_id, wi.requested_by, t.body, t.state, wi.end_reason, t.created_at, wi.started_at, wi.ended_at, t.result, wi.commit_sha
             FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
             WHERE wi.workspace_id = ?1 ORDER BY wi.position",
        )?;
        let mut rows = stmt.query([id.as_str()])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let state = item_state(
                &r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?.as_deref(),
            )?;
            let started_at: Option<i64> = r.get(6)?;
            let result: Option<String> = r.get(8)?;
            let commit: Option<String> = r.get(9)?;
            out.push(ItemRow {
                started: started_at.is_some()
                    || matches!(
                        state,
                        ItemState::Running
                            | ItemState::Done
                            | ItemState::Failed
                            | ItemState::Stopped
                    ),
                item: WorkspaceItem {
                    id: TaskId(r.get(0)?),
                    requested_by: MemberId(r.get(1)?),
                    body: r.get(2)?,
                    state,
                    created_at: r.get(5)?,
                    started_at,
                    ended_at: r.get(7)?,
                    result: result.filter(|_| matches!(state, ItemState::Done | ItemState::Failed)),
                    commit: commit.filter(|_| state == ItemState::Done),
                },
            });
        }
        Ok(out)
    }

    fn ws_conversation(&self, id: &WorkspaceId) -> Result<(Vec<WorkspaceMessage>, bool)> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, by_member, item_id, reply_to, body, answered, at FROM workspace_messages
             WHERE workspace_id = ?1 ORDER BY position DESC LIMIT ?2",
        )?;
        let mut rows = stmt.query((id.as_str(), CONVERSATION_LIMIT as i64 + 1))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(WorkspaceMessage {
                id: MessageId(r.get(0)?),
                kind: parse_msg_kind(&r.get::<_, String>(1)?)?,
                by_member: r.get::<_, Option<String>>(2)?.map(MemberId),
                item_id: r.get::<_, Option<String>>(3)?.map(TaskId),
                reply_to: r.get::<_, Option<String>>(4)?.map(MessageId),
                body: r.get(5)?,
                answered: r.get::<_, i64>(6)? != 0,
                at: r.get(7)?,
            });
        }
        let truncated = out.len() > CONVERSATION_LIMIT;
        out.truncate(CONVERSATION_LIMIT);
        out.reverse();
        Ok((out, truncated))
    }

    fn ws_members(
        &self,
        id: &WorkspaceId,
        online: &HashSet<MemberId>,
    ) -> Result<Vec<WorkspaceMember>> {
        let mut stmt = self.conn.prepare(
            "SELECT wm.member_id, COALESCE(m.name, ''), wm.role FROM workspace_members wm LEFT JOIN members m ON m.id = wm.member_id
             WHERE wm.workspace_id = ?1 AND wm.left_at IS NULL ORDER BY wm.role = 'owner' DESC, wm.joined_at, wm.rowid",
        )?;
        let mut rows = stmt.query([id.as_str()])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let member_id = MemberId(r.get(0)?);
            let role = match r.get::<_, String>(2)?.as_str() {
                "owner" => WorkspaceRole::Owner,
                "participant" => WorkspaceRole::Participant,
                other => bail!("unknown workspace role {other:?} in store"),
            };
            out.push(WorkspaceMember {
                online: online.contains(&member_id),
                member_id,
                name: r.get(1)?,
                role,
            });
        }
        Ok(out)
    }
}

/// The `workspaces` row as the snapshot needs it.
struct Head {
    room_id: String,
    title: String,
    seq: i64,
    state: String,
    owner: String,
    owner_name: String,
    agent_id: String,
    agent_name: String,
    capability: String,
    repo: Option<String>,
    folder_name: String,
    branch: String,
    base_commit: Option<String>,
    changes: Option<String>,
    pr_url: Option<String>,
    end_note: Option<String>,
    created_at: i64,
    ended_at: Option<i64>,
}

/// The workspace as every participant sees it. Reads only the database and `online`; lists are
/// in `position` order and times are the stored ones, so equal input gives equal bytes. Nothing in
/// it depends on who is looking.
pub(crate) fn snapshot(
    store: &Store,
    id: &WorkspaceId,
    online: &HashSet<MemberId>,
) -> Result<Option<WorkspaceSnapshot>> {
    let head = store
        .conn
        .query_row(
            "SELECT w.room_id, w.title, w.seq, w.state, w.owner_member, COALESCE(om.name, ''), w.agent_id, COALESCE(a.name, ''), w.capability,
                    w.repo, w.folder_name, w.branch, w.base_commit, w.changes, w.pr_url, w.end_note, w.created_at, w.ended_at
             FROM workspaces w LEFT JOIN members om ON om.id = w.owner_member LEFT JOIN agents a ON a.id = w.agent_id
             WHERE w.id = ?1",
            [id.as_str()],
            |r| {
                Ok(Head {
                    room_id: r.get(0)?,
                    title: r.get(1)?,
                    seq: r.get(2)?,
                    state: r.get(3)?,
                    owner: r.get(4)?,
                    owner_name: r.get(5)?,
                    agent_id: r.get(6)?,
                    agent_name: r.get(7)?,
                    capability: r.get(8)?,
                    repo: r.get(9)?,
                    folder_name: r.get(10)?,
                    branch: r.get(11)?,
                    base_commit: r.get(12)?,
                    changes: r.get(13)?,
                    pr_url: r.get(14)?,
                    end_note: r.get(15)?,
                    created_at: r.get(16)?,
                    ended_at: r.get(17)?,
                })
            },
        )
        .optional()?;
    let Some(h) = head else { return Ok(None) };
    let state = parse_ws_state(&h.state)?;
    // An ended workspace's seq no longer moves with presence: everyone reads offline, so a
    // rebuild (dropped cache, host restart) gives the same bytes for the same seq.
    let nobody = HashSet::new();
    let online = if matches!(state, WorkspaceState::Finished | WorkspaceState::Closed) { &nobody } else { online };
    let owner_id = MemberId(h.owner);
    let owner = WorkspaceMember {
        online: online.contains(&owner_id),
        member_id: owner_id,
        name: h.owner_name,
        role: WorkspaceRole::Owner,
    };
    let members = store.ws_members(id, online)?;

    let items = store.ws_items(id)?;
    let current = items
        .iter()
        .find(|i| i.item.state == ItemState::Running)
        .map(|i| i.item.clone());
    let paused = match &current {
        Some(c) => store.task(&c.id)?.is_some_and(|t| t.state == TaskState::Paused),
        None => false,
    };
    let queue: Vec<WorkspaceItem> = items
        .iter()
        .filter(|i| i.item.state == ItemState::Queued)
        .map(|i| i.item.clone())
        .collect();
    let finished: Vec<&ItemRow> = items
        .iter()
        .filter(|i| !matches!(i.item.state, ItemState::Queued | ItemState::Running))
        .collect();
    let history: Vec<WorkspaceItem> = finished[finished.len().saturating_sub(HISTORY_LIMIT)..]
        .iter()
        .map(|i| i.item.clone())
        .collect();

    // The running item's log, else the last finished item that actually ran.
    let worklog_item = current.as_ref().map(|c| c.id.clone()).or_else(|| {
        finished
            .iter()
            .rev()
            .find(|i| i.started)
            .map(|i| i.item.id.clone())
    });
    let (worklog, worklog_truncated) = match &worklog_item {
        None => (Vec::new(), false),
        Some(t) => {
            let mut all: Vec<WorklogEntry> = store.worklog(t)?;
            let cut = all.len().saturating_sub(WORKLOG_LIMIT);
            (all.split_off(cut), cut > 0)
        }
    };
    let (conversation, conversation_truncated) = store.ws_conversation(id)?;

    let waiting = match &current {
        None => false,
        Some(c) => {
            let n: i64 = store.conn.query_row(
                "SELECT COUNT(*) FROM workspace_messages WHERE workspace_id = ?1 AND item_id = ?2 AND kind = 'question' AND answered = 0",
                (id.as_str(), c.id.as_str()),
                |r| r.get(0),
            )?;
            n > 0
        }
    };
    let phase = match state {
        WorkspaceState::Closed => WorkspacePhase::Closed,
        WorkspaceState::Finished => WorkspacePhase::Finished,
        WorkspaceState::Finishing => WorkspacePhase::Finishing,
        WorkspaceState::Open if waiting => WorkspacePhase::WaitingAnswer,
        WorkspaceState::Open if current.is_some() => WorkspacePhase::Running,
        WorkspaceState::Open if !queue.is_empty() => WorkspacePhase::Queued,
        WorkspaceState::Open => WorkspacePhase::Idle,
    };
    let changes: Option<WorkspaceChanges> =
        h.changes.as_deref().map(serde_json::from_str).transpose()?;

    Ok(Some(WorkspaceSnapshot {
        id: id.clone(),
        room_id: RoomId(h.room_id),
        seq: h.seq as u64,
        title: h.title,
        state,
        phase,
        owner,
        agent_id: AgentId(h.agent_id),
        agent_name: h.agent_name,
        capability: h.capability,
        repo: h.repo,
        folder_name: h.folder_name,
        branch: h.branch,
        base_commit: h.base_commit,
        members,
        current,
        paused,
        queue,
        history,
        worklog,
        worklog_item,
        worklog_truncated,
        conversation,
        conversation_truncated,
        changes,
        pr_url: h.pr_url,
        end_note: h.end_note,
        created_at: h.created_at,
        ended_at: h.ended_at,
    }))
}

/// Members with at least one open event socket.
fn online_members(state: &HostState) -> HashSet<MemberId> {
    state
        .connections
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(m, _)| m.clone())
        .collect()
}

/// Cached bytes for the workspace's current `seq`, building them on a miss. Runs under the store
/// lock (`store` is its guard), so the first build for a `seq` is the only one (plan R5).
fn cached(
    state: &HostState,
    store: &Store,
    id: &WorkspaceId,
    online: &HashSet<MemberId>,
) -> Result<Option<(u64, Arc<Vec<u8>>)>> {
    let Some(row) = store.workspace_row(id)? else {
        return Ok(None);
    };
    let mut cache = state.ws_cache.lock().unwrap();
    if let Some((seq, bytes)) = cache.get(id) {
        if *seq == row.seq {
            return Ok(Some((*seq, bytes.clone())));
        }
    }
    let Some(snap) = snapshot(store, id, online)? else {
        return Ok(None);
    };
    let bytes = Arc::new(serde_json::to_vec(&snap)?);
    cache.insert(id.clone(), (row.seq, bytes.clone()));
    Ok(Some((row.seq, bytes)))
}

/// Snapshot bytes for the current `seq`: from the cache, or built once on a miss.
pub(crate) fn snapshot_bytes(state: &HostState, id: &WorkspaceId) -> Result<Option<Arc<Vec<u8>>>> {
    // Presence is read before taking the store lock: elsewhere `connections` is held while
    // locking `store`, so taking them the other way round could deadlock.
    let online = online_members(state);
    let store = state.store.lock().unwrap();
    Ok(cached(state, &store, id, &online)?.map(|(_, b)| b))
}

/// Whether the member may see the task: everyone for ordinary tasks, present participants only
/// for shared-workspace items (spec §3.3 rule 8).
pub(crate) fn can_see_task(store: &Store, task: &TaskView, member: &MemberId) -> Result<bool> {
    match &task.workspace_id {
        None => Ok(true),
        Some(ws) => store.is_participant(ws, member),
    }
}

/// Who hears `TaskStateChanged` / `NewMessage` / `ThreadPaused` for a task: the present
/// participants for a shared-workspace item, everyone otherwise (spec §5.3).
pub(crate) fn audience_for_task(state: &HostState, task: &TaskId) -> Result<Audience> {
    let store = state.store.lock().unwrap();
    Ok(match store.task_workspace(task)? {
        None => Audience::All,
        Some(ws) => Audience::Members(store.participants(&ws)?),
    })
}

/// A member's first socket opened or last socket closed: every open workspace they are in
/// shows their presence, so each gets a `seq` bump and a `WorkspaceChanged` (plan R4). Must be
/// called without holding `connections` (the snapshot reads it).
pub(crate) fn presence_changed(state: &HostState, member: &MemberId) -> Result<()> {
    let ids = {
        let mut store = state.store.lock().unwrap();
        let ids = store.open_workspaces_of(member)?;
        if ids.is_empty() {
            return Ok(());
        }
        let tx = store.conn.transaction()?;
        for id in &ids {
            bump_seq(&tx, id)?;
        }
        tx.commit()?;
        ids
    };
    for id in &ids {
        publish_changed(state, id)?;
    }
    Ok(())
}

/// Builds the snapshot for the new `seq` and tells the present participants it changed.
pub(crate) fn publish_changed(state: &HostState, id: &WorkspaceId) -> Result<()> {
    let online = online_members(state);
    let (seq, members) = {
        let store = state.store.lock().unwrap();
        let Some((seq, _)) = cached(state, &store, id, &online)? else {
            bail!("unknown workspace {id}")
        };
        (seq, store.participants(id)?)
    };
    state.publish(
        Audience::Members(members),
        Event::WorkspaceChanged {
            workspace_id: id.clone(),
            seq,
        },
    );
    Ok(())
}

// ---- Writes the endpoints make (each bumps `seq` once in its own transaction) ----

/// Result text of a cancelled item.
const CANCELLED_RESULT: &str = "취소되었습니다.";
/// Result text of an item the owner stopped.
const STOPPED_RESULT: &str = "주인이 작업을 중단했습니다.";
/// Most members of a workspace, owner included.
const MAX_MEMBERS: usize = 4;
/// Most queued items in one workspace.
const MAX_QUEUE: i64 = 20;
/// Most queued items one requester may have in a workspace (plan R8).
const MAX_QUEUE_PER_MEMBER: i64 = 5;
/// Longest title, in chars.
const MAX_TITLE_CHARS: usize = 80;
/// Longest PR address the runner may report.
const MAX_PR_URL_BYTES: usize = 2048;
/// Longest finish error kept as `end_note`.
const MAX_END_NOTE_BYTES: usize = 2048;
/// Most files and commits in one changes report (spec §3.6 rule 23).
const MAX_CHANGED_FILES: usize = 50;
const MAX_CHANGED_COMMITS: usize = 20;
/// Name shown for a requester or member who is no longer in the room (plan R10).
const DEPARTED_NAME: &str = "나간 참여자";

/// A PR address shown to every participant: plain http(s) only, bounded length.
fn valid_pr_url(url: &str) -> bool {
    url.len() <= MAX_PR_URL_BYTES
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(char::is_control)
}

fn first_line(body: &str) -> &str {
    body.lines().next().unwrap_or("").trim()
}

/// Marks a queued item cancelled; `false` if it was not queued.
fn cancel_tx(tx: &Transaction<'_>, task: &str, now: i64) -> Result<bool> {
    let n = tx.execute(
        "UPDATE tasks SET state = 'failed', result = ?1 WHERE id = ?2 AND state = 'queued'",
        (CANCELLED_RESULT, task),
    )?;
    if n == 1 {
        tx.execute(
            "UPDATE workspace_items SET end_reason = 'cancelled', ended_at = ?1 WHERE task_id = ?2",
            (now, task),
        )?;
    }
    Ok(n == 1)
}

/// Cancels every queued item of the workspace (or of one requester) and returns how many.
fn cancel_queued_tx(
    tx: &Transaction<'_>,
    ws: &WorkspaceId,
    by: Option<&MemberId>,
    now: i64,
) -> Result<usize> {
    let ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT wi.task_id FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
             WHERE wi.workspace_id = ?1 AND t.state = 'queued' AND (?2 IS NULL OR wi.requested_by = ?2)
             ORDER BY wi.position",
        )?;
        let rows = stmt.query_map((ws.as_str(), by.map(MemberId::as_str)), |r| r.get(0))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for id in &ids {
        cancel_tx(tx, id, now)?;
    }
    Ok(ids.len())
}

fn system_tx(tx: &Transaction<'_>, ws: &WorkspaceId, body: &str, now: i64) -> Result<()> {
    append_ws_message(tx, ws, None, WsMsgKind::System, None, None, None, body, now)?;
    Ok(())
}

/// What answering a question did.
#[allow(clippy::large_enum_variant)]
pub(crate) enum AnswerOutcome {
    Answered {
        message: WorkspaceMessage,
        thread: Message,
        notice: Option<Message>,
    },
    UnknownMessage,
    NotAQuestion,
    AlreadyAnswered,
    Paused,
    Closed,
}

impl Store {
    /// Approved member's name; `None` for unknown or not (yet) approved members.
    pub(crate) fn approved_member_name(&self, member: &MemberId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT name FROM members WHERE id = ?1 AND status = 'approved'",
                [member.as_str()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The member's name, or `나간 참여자` when the member is gone (plan R10).
    pub(crate) fn member_name_or_departed(&self, member: &MemberId) -> Result<String> {
        let name: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM members WHERE id = ?1",
                [member.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| DEPARTED_NAME.to_string()))
    }

    /// Whether the artifact was uploaded against this task.
    pub(crate) fn artifact_of_task(&self, artifact: &ArtifactId, task: &TaskId) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM artifacts WHERE id = ?1 AND task_id = ?2",
            (artifact.as_str(), task.as_str()),
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Workspaces the member is present in, newest first.
    pub(crate) fn workspaces_of(&self, member: &MemberId) -> Result<Vec<WorkspaceId>> {
        let mut stmt = self.conn.prepare(
            "SELECT w.id FROM workspaces w JOIN workspace_members wm ON wm.workspace_id = w.id
             WHERE wm.member_id = ?1 AND wm.left_at IS NULL ORDER BY w.created_at DESC, w.rowid DESC",
        )?;
        let rows = stmt.query_map([member.as_str()], |r| r.get::<_, String>(0))?;
        Ok(rows
            .map(|r| r.map(WorkspaceId))
            .collect::<std::result::Result<_, _>>()?)
    }

    /// Requester and task state of an item of this workspace.
    pub(crate) fn ws_item(
        &self,
        ws: &WorkspaceId,
        task: &TaskId,
    ) -> Result<Option<(MemberId, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT wi.requested_by, t.state FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
                 WHERE wi.workspace_id = ?1 AND wi.task_id = ?2",
                (ws.as_str(), task.as_str()),
                |r| Ok((MemberId(r.get(0)?), r.get(1)?)),
            )
            .optional()?)
    }

    /// Why a workspace item ended, if it is one and has ended.
    pub(crate) fn item_end_reason(&self, task: &TaskId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT end_reason FROM workspace_items WHERE task_id = ?1",
                [task.as_str()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Queued items of the workspace, or of one requester in it.
    pub(crate) fn ws_queued_count(&self, ws: &WorkspaceId, by: Option<&MemberId>) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM workspace_items wi JOIN tasks t ON t.id = wi.task_id
             WHERE wi.workspace_id = ?1 AND t.state = 'queued' AND (?2 IS NULL OR wi.requested_by = ?2)",
            (ws.as_str(), by.map(MemberId::as_str)),
            |r| r.get(0),
        )?)
    }

    /// Cancels a queued item and notes it in the conversation; `false` if it was not queued.
    pub(crate) fn ws_cancel_item(
        &mut self,
        ws: &WorkspaceId,
        task: &TaskId,
        now: i64,
    ) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let body: String = tx.query_row(
            "SELECT body FROM tasks WHERE id = ?1",
            [task.as_str()],
            |r| r.get(0),
        )?;
        if !cancel_tx(&tx, task.as_str(), now)? {
            return Ok(false);
        }
        system_tx(
            &tx,
            ws,
            &format!("요청이 취소되었습니다: {}", first_line(&body)),
            now,
        )?;
        bump_seq(&tx, ws)?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn ws_chat(
        &mut self,
        ws: &WorkspaceId,
        by: &MemberId,
        body: &str,
        now: i64,
    ) -> Result<WorkspaceMessage> {
        let tx = self.conn.transaction()?;
        let m = append_ws_message(
            &tx,
            ws,
            Some(by),
            WsMsgKind::Chat,
            None,
            None,
            None,
            body,
            now,
        )?;
        bump_seq(&tx, ws)?;
        tx.commit()?;
        Ok(m)
    }

    /// Answers an open question: marks it answered, puts a human `answer` from the owner's agent
    /// into the item's thread (cap included) and an `answer` into the conversation, all at once.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ws_answer(
        &mut self,
        ws: &WorkspaceRow,
        by: &MemberId,
        question: &MessageId,
        body: &str,
        cap: u32,
        now: i64,
    ) -> Result<AnswerOutcome> {
        let tx = self.conn.transaction()?;
        let q: Option<(String, Option<String>, i64)> = tx
            .query_row(
                "SELECT kind, item_id, answered FROM workspace_messages WHERE id = ?1 AND workspace_id = ?2",
                (question.as_str(), ws.id.as_str()),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((kind, item, answered)) = q else {
            return Ok(AnswerOutcome::UnknownMessage);
        };
        let (true, Some(item)) = (kind == "question", item) else {
            return Ok(AnswerOutcome::NotAQuestion);
        };
        if answered != 0 {
            return Ok(AnswerOutcome::AlreadyAnswered);
        }
        let item = TaskId(item);
        tx.execute(
            "UPDATE workspace_messages SET answered = 1 WHERE id = ?1",
            [question.as_str()],
        )?;
        let (thread, notice) = match crate::threads::post_in_tx(
            &tx,
            &item,
            &ws.agent_id,
            MsgKind::Answer,
            body,
            false,
            Some(AnsweredBy::Human),
            cap,
            now,
        )? {
            PostOutcome::Stored {
                message, notice, ..
            } => (message, notice),
            PostOutcome::Paused => return Ok(AnswerOutcome::Paused),
            PostOutcome::Closed | PostOutcome::NoTask => return Ok(AnswerOutcome::Closed),
        };
        let message = append_ws_message(
            &tx,
            &ws.id,
            Some(by),
            WsMsgKind::Answer,
            Some(&item),
            Some(question),
            Some(&thread.id),
            body,
            now,
        )?;
        if notice.is_some() {
            append_ws_message(
                &tx,
                &ws.id,
                None,
                WsMsgKind::System,
                Some(&item),
                None,
                None,
                PAUSED_NOTICE,
                now,
            )?;
        }
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(AnswerOutcome::Answered {
            message,
            thread,
            notice,
        })
    }

    /// Revokes the running item's lease and ends it as stopped; `false` if it was not running.
    pub(crate) fn ws_stop(
        &mut self,
        ws: &WorkspaceRow,
        by: &MemberId,
        task: &TaskId,
        now: i64,
    ) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE tasks SET state = 'failed', result = ?1, lease_id = NULL, lease_until = NULL, paused_from = NULL
             WHERE id = ?2 AND workspace_id = ?3 AND state IN ('claimed', 'paused')",
            (STOPPED_RESULT, task.as_str(), ws.id.as_str()),
        )?;
        if n != 1 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE workspace_items SET end_reason = 'stopped', ended_at = ?1 WHERE task_id = ?2",
            (now, task.as_str()),
        )?;
        close_questions_tx(&tx, task)?;
        append_ws_message(
            &tx,
            &ws.id,
            None,
            WsMsgKind::Failure,
            Some(task),
            None,
            None,
            STOPPED_RESULT,
            now,
        )?;
        Store::audit(
            &tx,
            by.as_str(),
            "workspace_item_stopped",
            task.as_str(),
            now,
        )?;
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(true)
    }

    /// Adds (or brings back) members, one `system` notice each.
    pub(crate) fn ws_invite(
        &mut self,
        ws: &WorkspaceRow,
        members: &[(MemberId, String)],
        now: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (member, name) in members {
            tx.execute(
                "INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) VALUES (?1, ?2, 'participant', ?3)
                 ON CONFLICT (workspace_id, member_id) DO UPDATE SET left_at = NULL, joined_at = excluded.joined_at",
                (ws.id.as_str(), member.as_str(), now),
            )?;
            system_tx(&tx, &ws.id, &format!("{name} 님이 참여했습니다."), now)?;
            Store::audit(
                &tx,
                ws.owner_member.as_str(),
                "workspace_invited",
                &format!("{} {}", ws.id, member),
                now,
            )?;
        }
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(())
    }

    /// The member leaves (or is removed): their queued items are cancelled, a running one keeps going.
    pub(crate) fn ws_depart(
        &mut self,
        ws: &WorkspaceId,
        member: &MemberId,
        by: &MemberId,
        notice: &str,
        audit: &str,
        now: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE workspace_members SET left_at = ?1 WHERE workspace_id = ?2 AND member_id = ?3 AND left_at IS NULL",
            (now, ws.as_str(), member.as_str()),
        )?;
        cancel_queued_tx(&tx, ws, Some(member), now)?;
        system_tx(&tx, ws, notice, now)?;
        // Removal: the owner acts, the removed member is named in the subject.
        let subject = if by == member { ws.to_string() } else { format!("{ws}:{member}") };
        Store::audit(&tx, by.as_str(), audit, &subject, now)?;
        bump_seq(&tx, ws)?;
        tx.commit()?;
        Ok(())
    }

    /// Sets the base commit once; `false` if it was already set.
    pub(crate) fn ws_set_base(&mut self, ws: &WorkspaceId, base: &str) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE workspaces SET base_commit = ?1 WHERE id = ?2 AND base_commit IS NULL",
            (base, ws.as_str()),
        )?;
        if n != 1 {
            return Ok(false);
        }
        bump_seq(&tx, ws)?;
        tx.commit()?;
        Ok(true)
    }

    /// Position of an item in its workspace.
    fn item_position(&self, ws: &WorkspaceId, task: &TaskId) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT position FROM workspace_items WHERE workspace_id = ?1 AND task_id = ?2",
                (ws.as_str(), task.as_str()),
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Position of the item the last stored report was made after.
    pub(crate) fn last_reported_position(&self, ws: &WorkspaceId) -> Result<Option<i64>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT changes FROM workspaces WHERE id = ?1",
                [ws.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(json) = json else { return Ok(None) };
        let last: WorkspaceChanges = serde_json::from_str(&json)?;
        self.item_position(ws, &last.after_item)
    }

    /// Position of the last item that ended `done` (its commit is the newest of the workspace).
    pub(crate) fn last_done_position(&self, ws: &WorkspaceId) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MAX(position) FROM workspace_items WHERE workspace_id = ?1 AND end_reason = 'done'",
            [ws.as_str()],
            |r| r.get(0),
        )?)
    }

    /// Whether the last done item's change report has not arrived yet (its commit is not in
    /// `head`): finishing and the next claim wait for it.
    pub(crate) fn changes_pending(&self, ws: &WorkspaceId) -> Result<bool> {
        let done = self.last_done_position(ws)?;
        let reported = self.last_reported_position(ws)?;
        Ok(done.is_some_and(|d| reported.is_none_or(|r| r < d)))
    }

    /// Raises the `seq` of every open or finishing workspace (host start: presence was lost).
    pub(crate) fn bump_open_workspaces(&mut self) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE workspaces SET seq = seq + 1 WHERE state IN ('open', 'finishing')",
            [],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// Stores the report, moves `head_commit` and records the item's commit.
    pub(crate) fn ws_report_changes(
        &mut self,
        ws: &WorkspaceId,
        changes: &WorkspaceChanges,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE workspaces SET changes = ?1, head_commit = ?2 WHERE id = ?3",
            (serde_json::to_string(changes)?, &changes.head, ws.as_str()),
        )?;
        tx.execute(
            "UPDATE workspace_items SET commit_sha = ?1 WHERE task_id = ?2 AND workspace_id = ?3",
            (&changes.head, changes.after_item.as_str(), ws.as_str()),
        )?;
        bump_seq(&tx, ws)?;
        tx.commit()?;
        Ok(())
    }

    /// `open` → `finishing`, cancelling every queued item.
    pub(crate) fn ws_finish(&mut self, ws: &WorkspaceRow, now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE workspaces SET state = 'finishing', end_note = NULL WHERE id = ?1",
            [ws.id.as_str()],
        )?;
        let n = cancel_queued_tx(&tx, &ws.id, None, now)?;
        if n > 0 {
            system_tx(
                &tx,
                &ws.id,
                &format!("마무리를 시작해 남은 요청 {n}개를 취소했습니다."),
                now,
            )?;
        }
        Store::audit(
            &tx,
            ws.owner_member.as_str(),
            "workspace_finishing",
            ws.id.as_str(),
            now,
        )?;
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(())
    }

    /// The runner's finish result: a PR ends the workspace, an error reopens it.
    pub(crate) fn ws_finished(
        &mut self,
        ws: &WorkspaceRow,
        pr_url: Option<&str>,
        error: Option<&str>,
        now: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        match pr_url {
            Some(url) => {
                tx.execute(
                    "UPDATE workspaces SET state = 'finished', pr_url = ?1, ended_at = ?2 WHERE id = ?3",
                    (url, now, ws.id.as_str()),
                )?;
                system_tx(&tx, &ws.id, &format!("PR 을 만들었습니다: {url}"), now)?;
                Store::audit(
                    &tx,
                    ws.owner_member.as_str(),
                    "workspace_finished",
                    ws.id.as_str(),
                    now,
                )?;
            }
            None => {
                let error = error.unwrap_or_default().trim();
                tx.execute(
                    "UPDATE workspaces SET state = 'open', end_note = ?1 WHERE id = ?2",
                    (error, ws.id.as_str()),
                )?;
                system_tx(&tx, &ws.id, &format!("마무리하지 못했습니다: {error}"), now)?;
                Store::audit(
                    &tx,
                    ws.owner_member.as_str(),
                    "workspace_finish_failed",
                    ws.id.as_str(),
                    now,
                )?;
            }
        }
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(())
    }

    /// Ends the workspace without a PR, cancelling every queued item.
    pub(crate) fn ws_close(&mut self, ws: &WorkspaceRow, now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE workspaces SET state = 'closed', ended_at = ?1 WHERE id = ?2",
            (now, ws.id.as_str()),
        )?;
        cancel_queued_tx(&tx, &ws.id, None, now)?;
        system_tx(&tx, &ws.id, "주인이 공동 작업 공간을 닫았습니다.", now)?;
        Store::audit(
            &tx,
            ws.owner_member.as_str(),
            "workspace_closed",
            ws.id.as_str(),
            now,
        )?;
        bump_seq(&tx, &ws.id)?;
        tx.commit()?;
        Ok(())
    }
}

/// Closes an item's unanswered questions (marks them answered) when its run ends or is gone:
/// the reply box disappears for everyone and a late answer gets `409 already_answered`.
pub(crate) fn close_questions_tx(tx: &rusqlite::Transaction<'_>, task: &TaskId) -> Result<()> {
    tx.execute(
        "UPDATE workspace_messages SET answered = 1 WHERE item_id = ?1 AND kind = 'question' AND answered = 0",
        [task.as_str()],
    )?;
    Ok(())
}

// ---- HTTP handlers ----

fn fail(status: StatusCode, code: &'static str) -> ApiError {
    ApiError(status, code)
}

fn not_found() -> ApiError {
    fail(StatusCode::NOT_FOUND, "unknown_workspace")
}

/// The workspace, if the caller is a present participant; otherwise it does not exist for them.
fn participant_row(
    store: &Store,
    id: &WorkspaceId,
    member: &MemberId,
) -> Result<WorkspaceRow, ApiError> {
    let row = store
        .workspace_row(id)
        .map_err(internal)?
        .ok_or_else(not_found)?;
    if !store.is_participant(id, member).map_err(internal)? {
        return Err(not_found());
    }
    Ok(row)
}

/// The workspace, if the caller is its owner (plan R7: `403 owner_only` otherwise).
fn owner_row(store: &Store, id: &WorkspaceId, member: &MemberId) -> Result<WorkspaceRow, ApiError> {
    let row = participant_row(store, id, member)?;
    if &row.owner_member != member {
        return Err(fail(StatusCode::FORBIDDEN, "owner_only"));
    }
    Ok(row)
}

fn check_body(body: &str) -> Result<(), ApiError> {
    if body.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "empty_message"));
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "message_too_large"));
    }
    Ok(())
}

fn bytes_response(bytes: Arc<Vec<u8>>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        bytes.as_ref().clone(),
    )
        .into_response()
}

fn empty() -> Json<serde_json::Value> {
    Json(json!({}))
}

/// Builds the new snapshot and tells the participants (after the write committed).
fn changed(state: &HostState, id: &WorkspaceId) -> Result<(), ApiError> {
    publish_changed(state, id).map_err(internal)
}

/// Drops an ended workspace's cached bytes; a later GET rebuilds them once (plan R5).
fn forget_cache(state: &HostState, id: &WorkspaceId) {
    state.ws_cache.lock().unwrap().remove(id);
}

/// Tells the owner's runner about the workspace's next item, if any (after an item ended).
pub(crate) fn announce_next(state: &HostState, id: &WorkspaceId) -> Result<()> {
    let front = {
        let store = state.store.lock().unwrap();
        store.workspace_row(id)?.zip(store.ws_front(id)?)
    };
    match front {
        // `announce` itself checks that nothing runs and tells only the owner.
        Some((row, f)) => queue::announce(state, &f, &Target::Agent(row.agent_id)),
        None => Ok(()),
    }
}

/// Tells the owner's runner about the front item when nothing runs and the front is new.
fn announce_front(
    state: &HostState,
    row: &WorkspaceRow,
    before: Option<&TaskId>,
) -> Result<(), ApiError> {
    let front = {
        let store = state.store.lock().unwrap();
        if store.ws_running(&row.id).map_err(internal)?.is_some() {
            return Ok(());
        }
        store.ws_front(&row.id).map_err(internal)?
    };
    match front {
        Some(f) if Some(&f) != before => {
            queue::announce(state, &f, &Target::Agent(row.agent_id.clone())).map_err(internal)
        }
        _ => Ok(()),
    }
}

pub(crate) async fn ws_create(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Json(new): Json<NewWorkspace>,
) -> Result<Response, ApiError> {
    let title = new.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(fail(StatusCode::BAD_REQUEST, "bad_title"));
    }
    let now = state.now();
    let id = {
        // One lock for the checks and the insert: two creates cannot both pass `workspace_exists`.
        let mut store = state.store.lock().unwrap();
        let agent = match store.agent_row(&new.agent_id).map_err(internal)? {
            Some(a) if a.member == member => a,
            _ => return Err(fail(StatusCode::FORBIDDEN, "not_your_agent")),
        };
        let cap = agent
            .kept
            .iter()
            .find(|c| c.name == new.capability)
            .ok_or(fail(StatusCode::NOT_FOUND, "unknown_capability"))?;
        if cap.kind != "code" {
            return Err(fail(
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_code_capability",
            ));
        }
        let mut invited: Vec<(MemberId, String)> = Vec::new();
        for m in &new.members {
            if m == &member || invited.iter().any(|(i, _)| i == m) {
                continue;
            }
            invited.push((m.clone(), String::new()));
        }
        if invited.len() + 1 > MAX_MEMBERS {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "too_many_members"));
        }
        for (m, name) in invited.iter_mut() {
            *name = store
                .approved_member_name(m)
                .map_err(internal)?
                .ok_or(fail(StatusCode::NOT_FOUND, "unknown_member"))?;
        }
        if store
            .open_workspace_for(&new.agent_id, &new.capability)
            .map_err(internal)?
            .is_some()
        {
            return Err(fail(StatusCode::CONFLICT, "workspace_exists"));
        }
        store
            .create_workspace(
                &state.room_id,
                &member,
                &new.agent_id,
                &new.capability,
                cap.repo.as_deref(),
                &cap.workdir,
                title,
                &invited,
                now,
            )
            .map_err(internal)?
    };
    changed(&state, &id)?;
    let bytes = snapshot_bytes(&state, &id)
        .map_err(internal)?
        .ok_or_else(not_found)?;
    Ok(bytes_response(bytes))
}

pub(crate) async fn ws_list(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
) -> Result<Json<Vec<WorkspaceSummary>>, ApiError> {
    let store = state.store.lock().unwrap();
    let mut out = Vec::new();
    for id in store.workspaces_of(&member).map_err(internal)? {
        let Some(s) = snapshot(&store, &id, &HashSet::new()).map_err(internal)? else {
            continue;
        };
        out.push(WorkspaceSummary {
            id: s.id,
            title: s.title,
            owner_name: s.owner.name,
            phase: s.phase,
            seq: s.seq,
            member_count: s.members.len() as u32,
            queue_len: s.queue.len() as u32,
            created_at: s.created_at,
        });
    }
    Ok(Json(out))
}

pub(crate) async fn ws_get(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = WorkspaceId(id);
    participant_row(&state.store.lock().unwrap(), &id, &member)?;
    let bytes = snapshot_bytes(&state, &id)
        .map_err(internal)?
        .ok_or_else(not_found)?;
    Ok(bytes_response(bytes))
}

pub(crate) async fn ws_request(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(req): Json<WorkspaceRequest>,
) -> Result<Json<WorkspaceItem>, ApiError> {
    let id = WorkspaceId(id);
    let (row, item, before) = {
        let mut store = state.store.lock().unwrap();
        let row = participant_row(&store, &id, &member)?;
        if row.state != WorkspaceState::Open {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        check_body(&req.body)?;
        if store
            .ws_queued_count(&id, Some(&member))
            .map_err(internal)?
            >= MAX_QUEUE_PER_MEMBER
            || store.ws_queued_count(&id, None).map_err(internal)? >= MAX_QUEUE
        {
            return Err(fail(StatusCode::CONFLICT, "queue_full"));
        }
        let before = store.ws_front(&id).map_err(internal)?;
        let item = store
            .add_item(&state.room_id, &row, &member, &req.body, state.now())
            .map_err(internal)?;
        (row, item, before)
    };
    changed(&state, &id)?;
    announce_front(&state, &row, before.as_ref())?;
    Ok(Json(item))
}

pub(crate) async fn ws_cancel(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path((id, task)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (id, task) = (WorkspaceId(id), TaskId(task));
    let (row, before) = {
        let mut store = state.store.lock().unwrap();
        let row = participant_row(&store, &id, &member)?;
        let (requester, task_state) = store
            .ws_item(&id, &task)
            .map_err(internal)?
            .ok_or(fail(StatusCode::NOT_FOUND, "unknown_task"))?;
        if requester != member && row.owner_member != member {
            return Err(fail(StatusCode::FORBIDDEN, "not_your_item"));
        }
        if task_state != "queued" {
            return Err(fail(StatusCode::CONFLICT, "not_queued"));
        }
        let before = store.ws_front(&id).map_err(internal)?;
        if !store
            .ws_cancel_item(&id, &task, state.now())
            .map_err(internal)?
        {
            return Err(fail(StatusCode::CONFLICT, "not_queued"));
        }
        (row, before)
    };
    changed(&state, &id)?;
    announce_front(&state, &row, before.as_ref())?;
    Ok(empty())
}

pub(crate) async fn ws_post(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(post): Json<WorkspacePost>,
) -> Result<Json<WorkspaceMessage>, ApiError> {
    let id = WorkspaceId(id);
    let now = state.now();
    let (message, thread) = {
        let mut store = state.store.lock().unwrap();
        let row = participant_row(&store, &id, &member)?;
        if !matches!(row.state, WorkspaceState::Open | WorkspaceState::Finishing) {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        check_body(&post.body)?;
        match &post.reply_to {
            None => (
                store
                    .ws_chat(&id, &member, &post.body, now)
                    .map_err(internal)?,
                None,
            ),
            Some(q) => match store
                .ws_answer(&row, &member, q, &post.body, state.thread_cap, now)
                .map_err(internal)?
            {
                AnswerOutcome::Answered {
                    message,
                    thread,
                    notice,
                } => (message, Some((thread, notice))),
                AnswerOutcome::UnknownMessage => {
                    return Err(fail(StatusCode::NOT_FOUND, "unknown_message"))
                }
                AnswerOutcome::NotAQuestion => {
                    return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "not_a_question"))
                }
                AnswerOutcome::AlreadyAnswered => {
                    return Err(fail(StatusCode::CONFLICT, "already_answered"))
                }
                AnswerOutcome::Paused => return Err(fail(StatusCode::LOCKED, "thread_paused")),
                AnswerOutcome::Closed => return Err(fail(StatusCode::CONFLICT, "task_finished")),
            },
        }
    };
    changed(&state, &id)?;
    if let Some((thread, notice)) = thread {
        // The AI side picks the answer up from its thread, as with any human answer.
        threads::announce_message(&state, &thread).map_err(internal)?;
        if let Some(n) = notice {
            threads::announce_paused(&state, &n).map_err(internal)?;
        }
    }
    Ok(Json(message))
}

pub(crate) async fn ws_stop(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(stop): Json<WorkspaceStop>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    let row = {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        store
            .ws_item(&id, &stop.item_id)
            .map_err(internal)?
            .ok_or(fail(StatusCode::NOT_FOUND, "unknown_task"))?;
        if !store
            .ws_stop(&row, &member, &stop.item_id, state.now())
            .map_err(internal)?
        {
            return Err(fail(StatusCode::CONFLICT, "not_running"));
        }
        row
    };
    changed(&state, &id)?;
    announce_front(&state, &row, None)?;
    Ok(empty())
}

/// The owner resumes the current item paused at the thread cap (spec §5.2 "이어 가기").
pub(crate) async fn ws_resume(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    let task = {
        let store = state.store.lock().unwrap();
        owner_row(&store, &id, &member)?;
        let running = store.ws_running(&id).map_err(internal)?;
        let paused = match &running {
            Some(t) => store.task(t).map_err(internal)?.is_some_and(|t| t.state == TaskState::Paused),
            None => false,
        };
        match running {
            Some(t) if paused => t,
            _ => return Err(fail(StatusCode::CONFLICT, "not_paused")),
        }
    };
    // Bumps `seq` and publishes `workspace_changed` (threads::resume).
    threads::resume(&state, &task).map_err(internal)?;
    Ok(empty())
}

pub(crate) async fn ws_invite(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(invite): Json<WorkspaceInvite>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if !matches!(row.state, WorkspaceState::Open | WorkspaceState::Finishing) {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        let present = store.participants(&id).map_err(internal)?;
        let mut added: Vec<(MemberId, String)> = Vec::new();
        for m in &invite.members {
            if present.contains(m) || added.iter().any(|(a, _)| a == m) {
                continue;
            }
            let name = store
                .approved_member_name(m)
                .map_err(internal)?
                .ok_or(fail(StatusCode::NOT_FOUND, "unknown_member"))?;
            added.push((m.clone(), name));
        }
        if present.len() + added.len() > MAX_MEMBERS {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "too_many_members"));
        }
        if added.is_empty() {
            return Ok(empty());
        }
        store
            .ws_invite(&row, &added, state.now())
            .map_err(internal)?;
    }
    changed(&state, &id)?;
    Ok(empty())
}

/// Shared path of leave and remove.
fn depart(
    state: &HostState,
    id: &WorkspaceId,
    row: &WorkspaceRow,
    who: &MemberId,
    by: &MemberId,
    notice: &str,
    audit: &str,
) -> Result<(), ApiError> {
    let (before, seq) = {
        let mut store = state.store.lock().unwrap();
        let before = store.ws_front(id).map_err(internal)?;
        store
            .ws_depart(id, who, by, notice, audit, state.now())
            .map_err(internal)?;
        let seq = store.workspace_row(id).map_err(internal)?.map(|r| r.seq);
        (before, seq)
    };
    changed(state, id)?;
    // The one who left is no participant any more: one last event so their screen updates
    // (and reads 404) instead of showing the old state as if live.
    if let Some(seq) = seq {
        state.publish(Audience::Members(vec![who.clone()]), Event::WorkspaceChanged { workspace_id: id.clone(), seq });
    }
    announce_front(state, row, before.as_ref())
}

pub(crate) async fn ws_remove(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path((id, target)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (id, target) = (WorkspaceId(id), MemberId(target));
    let (row, name) = {
        let store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if target == row.owner_member {
            return Err(fail(
                StatusCode::UNPROCESSABLE_ENTITY,
                "cannot_remove_owner",
            ));
        }
        if !store.is_participant(&id, &target).map_err(internal)? {
            return Err(fail(StatusCode::NOT_FOUND, "unknown_member"));
        }
        let name = store.member_name_or_departed(&target).map_err(internal)?;
        (row, name)
    };
    depart(
        &state,
        &id,
        &row,
        &target,
        &member,
        &format!("{name} 님을 내보냈습니다."),
        "workspace_removed",
    )?;
    Ok(empty())
}

pub(crate) async fn ws_leave(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    let (row, name) = {
        let store = state.store.lock().unwrap();
        let row = participant_row(&store, &id, &member)?;
        if row.owner_member == member {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "owner_cannot_leave"));
        }
        let name = store.member_name_or_departed(&member).map_err(internal)?;
        (row, name)
    };
    depart(
        &state,
        &id,
        &row,
        &member,
        &member,
        &format!("{name} 님이 나갔습니다."),
        "workspace_left",
    )?;
    Ok(empty())
}

pub(crate) async fn ws_base(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(base): Json<WorkspaceBase>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        owner_row(&store, &id, &member)?;
        if !store
            .ws_set_base(&id, &base.base_commit)
            .map_err(internal)?
        {
            return Err(fail(StatusCode::CONFLICT, "base_already_set"));
        }
    }
    changed(&state, &id)?;
    Ok(empty())
}

pub(crate) async fn ws_changes(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(report): Json<WorkspaceChangesReport>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if !matches!(row.state, WorkspaceState::Open | WorkspaceState::Finishing) {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        let c = &report.changes;
        if c.files.len() > MAX_CHANGED_FILES || c.commits.len() > MAX_CHANGED_COMMITS {
            return Err(fail(StatusCode::BAD_REQUEST, "bad_changes"));
        }
        if let Some(a) = &c.patch_artifact_id {
            if !store.artifact_of_task(a, &c.after_item).map_err(internal)? {
                return Err(fail(StatusCode::NOT_FOUND, "unknown_artifact"));
            }
        }
        let at = store
            .item_position(&id, &report.changes.after_item)
            .map_err(internal)?
            .ok_or(fail(StatusCode::NOT_FOUND, "unknown_task"))?;
        if store
            .last_reported_position(&id)
            .map_err(internal)?
            .is_some_and(|last| at < last)
        {
            return Err(fail(StatusCode::CONFLICT, "stale_report"));
        }
        store
            .ws_report_changes(&id, &report.changes)
            .map_err(internal)?;
    }
    changed(&state, &id)?;
    Ok(empty())
}

pub(crate) async fn ws_finish(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if row.state != WorkspaceState::Open {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        if store.ws_running(&id).map_err(internal)?.is_some() {
            return Err(fail(StatusCode::CONFLICT, "item_running"));
        }
        // The last done item's commit reaches `head` only with its change report: finishing
        // before it would leave that commit out of the PR.
        if store.changes_pending(&id).map_err(internal)? {
            return Err(fail(StatusCode::CONFLICT, "changes_pending"));
        }
        store.ws_finish(&row, state.now()).map_err(internal)?;
    }
    changed(&state, &id)?;
    Ok(empty())
}

pub(crate) async fn ws_finished(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(done): Json<WorkspaceFinished>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if row.state != WorkspaceState::Finishing {
            return Err(fail(StatusCode::CONFLICT, "not_finishing"));
        }
        let bad = || fail(StatusCode::BAD_REQUEST, "bad_finished");
        match (&done.pr_url, &done.error) {
            (Some(url), _) if !valid_pr_url(url) => return Err(bad()),
            (None, Some(e)) if e.trim().is_empty() || e.len() > MAX_END_NOTE_BYTES => {
                return Err(bad())
            }
            (None, None) => return Err(bad()),
            _ => {}
        }
        store
            .ws_finished(
                &row,
                done.pr_url.as_deref(),
                done.error.as_deref(),
                state.now(),
            )
            .map_err(internal)?;
    }
    changed(&state, &id)?;
    if done.pr_url.is_some() {
        forget_cache(&state, &id);
    }
    Ok(empty())
}

pub(crate) async fn ws_close(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = WorkspaceId(id);
    {
        let mut store = state.store.lock().unwrap();
        let row = owner_row(&store, &id, &member)?;
        if !matches!(row.state, WorkspaceState::Open | WorkspaceState::Finishing) {
            return Err(fail(StatusCode::CONFLICT, "workspace_not_open"));
        }
        if store.ws_running(&id).map_err(internal)?.is_some() {
            return Err(fail(StatusCode::CONFLICT, "item_running"));
        }
        store.ws_close(&row, state.now()).map_err(internal)?;
    }
    changed(&state, &id)?;
    forget_cache(&state, &id);
    Ok(empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::{
        AgentRegistration, Autonomy, CapabilityInfo, ItemState, WorkspacePhase, WorkspaceRole,
        WsMsgKind,
    };
    use std::collections::HashSet;

    struct Fx {
        s: Store,
        room: RoomId,
        owner: MemberId,
        a: MemberId,
        agent: AgentId,
    }

    fn add_member(s: &Store, room: &RoomId, id: &str, name: &str) -> MemberId {
        s.conn
            .execute(
                "INSERT INTO members (id, room_id, name, token_hash, status, created_at, poll_hash) VALUES (?1, ?2, ?3, ?1, 'approved', 1, '')",
                (id, room.as_str(), name),
            )
            .unwrap();
        MemberId(id.into())
    }

    fn fx() -> Fx {
        let mut s = Store::open_in_memory().unwrap();
        let (room, _) = s.ensure_room("방", Autonomy::A, 20, 1).unwrap();
        let owner = add_member(&s, &room.id, "m-owner", "주인");
        let a = add_member(&s, &room.id, "m-a", "가람");
        let cap = CapabilityInfo {
            name: "shop".into(),
            kind: "code".into(),
            workdir: "/Users/x/shop".into(),
            repo: Some("github.com/o/shop".into()),
            home: "/Users/x".into(),
        };
        s.register_agents(
            &owner,
            &[AgentRegistration {
                name: "코더".into(),
                runtime: "claude".into(),
                capabilities: vec![cap],
            }],
            1,
        )
        .unwrap();
        let agent = s.agents().unwrap()[0].id.clone();
        Fx {
            s,
            room: room.id,
            owner,
            a,
            agent,
        }
    }

    fn create(f: &mut Fx, cap: &str) -> WorkspaceId {
        let members = vec![(f.a.clone(), "가람".to_string())];
        f.s.create_workspace(
            &f.room,
            &f.owner,
            &f.agent,
            cap,
            Some("github.com/o/shop"),
            "/Users/x/shop",
            "결제 화면",
            &members,
            10,
        )
        .unwrap()
    }

    fn snap(f: &Fx, id: &WorkspaceId) -> WorkspaceSnapshot {
        snapshot(&f.s, id, &HashSet::new()).unwrap().unwrap()
    }

    #[test]
    fn migration_6_creates_tables() {
        let f = fx();
        let v: i64 =
            f.s.conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
        assert_eq!(v, 6);
        for t in [
            "workspaces",
            "workspace_members",
            "workspace_items",
            "workspace_messages",
        ] {
            let n: i64 =
                f.s.conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                        [t],
                        |r| r.get(0),
                    )
                    .unwrap();
            assert_eq!(n, 1, "missing table {t}");
        }
        let cols: Vec<String> = {
            let mut st =
                f.s.conn
                    .prepare("SELECT name FROM pragma_table_info('tasks')")
                    .unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert!(cols.iter().any(|c| c == "workspace_id"));
        let item_cols: Vec<String> = {
            let mut st =
                f.s.conn
                    .prepare("SELECT name FROM pragma_table_info('workspace_items')")
                    .unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert!(
            item_cols.iter().any(|c| c == "started_at")
                && item_cols.iter().any(|c| c == "commit_sha")
        );
    }

    #[test]
    fn create_sets_seq_1_and_owner_first() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        assert!(proto::is_safe_id(id.as_str()));
        let s = snap(&f, &id);
        assert_eq!(s.seq, 1);
        assert_eq!(s.members[0].role, WorkspaceRole::Owner);
        assert_eq!(s.members[0].member_id, f.owner);
        assert_eq!(
            (
                s.members[1].member_id.clone(),
                s.members[1].name.as_str(),
                s.members[1].role
            ),
            (f.a.clone(), "가람", WorkspaceRole::Participant)
        );
        assert_eq!(s.owner.name, "주인");
        assert_eq!(s.phase, WorkspacePhase::Idle);
        assert_eq!(s.branch, format!("agent-room/ws-{id}"));
        assert_eq!(s.folder_name, "shop");
        assert!(!s.folder_name.contains('/'));
        assert_eq!(s.agent_name, "코더");
        assert_eq!(s.title, "결제 화면");
        // One system invite message per invited member.
        assert_eq!(s.conversation.len(), 1);
        assert_eq!(
            (s.conversation[0].kind, s.conversation[0].body.as_str()),
            (WsMsgKind::System, "가람 님이 참여했습니다.")
        );
        let row = f.s.workspace_row(&id).unwrap().unwrap();
        assert_eq!(
            (row.seq, row.state, row.owner_member.clone()),
            (1, WorkspaceState::Open, f.owner.clone())
        );
        assert!(f.s.is_participant(&id, &f.a).unwrap());
        assert_eq!(
            f.s.participants(&id).unwrap(),
            vec![f.owner.clone(), f.a.clone()]
        );
        assert_eq!(f.s.open_workspaces_of(&f.a).unwrap(), vec![id.clone()]);
        let audits: i64 = f
            .s
            .conn
            .query_row(
                "SELECT COUNT(*) FROM audit WHERE action = 'workspace_created' AND subject = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 1);
    }

    #[test]
    fn add_item_bumps_seq_and_queues_fifo() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        let row = f.s.workspace_row(&id).unwrap().unwrap();
        let mut ids = Vec::new();
        for (who, body) in [
            (f.a.clone(), "첫째"),
            (f.owner.clone(), "둘째"),
            (f.a.clone(), "셋째"),
        ] {
            let item = f.s.add_item(&f.room, &row, &who, body, 20).unwrap();
            assert_eq!(
                (item.state, item.requested_by.clone(), item.body.as_str()),
                (ItemState::Queued, who, body)
            );
            ids.push(item.id);
        }
        let s = snap(&f, &id);
        assert_eq!(s.seq, 4);
        assert_eq!(
            s.queue.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
            ids
        );
        assert_eq!(s.phase, WorkspacePhase::Queued);
        assert!(s.current.is_none());
        let reqs: Vec<_> = s
            .conversation
            .iter()
            .filter(|m| m.kind == WsMsgKind::Request)
            .collect();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].by_member.as_ref(), Some(&f.a));
        assert_eq!(reqs[1].by_member.as_ref(), Some(&f.owner));
        assert_eq!(reqs[0].item_id.as_ref(), Some(&ids[0]));
        assert_eq!(f.s.ws_front(&id).unwrap(), Some(ids[0].clone()));
        assert_eq!(f.s.ws_running(&id).unwrap(), None);
        // Claiming the front makes it the current item.
        assert!(f.s.claim_task(&ids[0], &f.agent, "lease", 30).unwrap());
        let s = snap(&f, &id);
        assert_eq!(s.phase, WorkspacePhase::Running);
        assert_eq!(
            s.current.as_ref().map(|i| (i.id.clone(), i.state)),
            Some((ids[0].clone(), ItemState::Running))
        );
        assert_eq!(f.s.ws_running(&id).unwrap(), Some(ids[0].clone()));
        assert_eq!(f.s.ws_front(&id).unwrap(), Some(ids[1].clone()));
    }

    #[test]
    fn snapshot_is_deterministic() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        let row = f.s.workspace_row(&id).unwrap().unwrap();
        f.s.add_item(&f.room, &row, &f.a, "하나", 20).unwrap();
        let online: HashSet<MemberId> = [f.a.clone()].into();
        let one = serde_json::to_vec(&snapshot(&f.s, &id, &online).unwrap().unwrap()).unwrap();
        let two = serde_json::to_vec(&snapshot(&f.s, &id, &online).unwrap().unwrap()).unwrap();
        assert_eq!(one, two);
        let s = snapshot(&f.s, &id, &online).unwrap().unwrap();
        assert!(s.members.iter().any(|m| m.member_id == f.a && m.online));
        assert!(!s.owner.online);
    }

    #[test]
    fn snapshot_truncates() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        let row = f.s.workspace_row(&id).unwrap().unwrap();
        let mut items = Vec::new();
        for n in 0..56 {
            items.push(
                f.s.add_item(&f.room, &row, &f.a, &format!("요청 {n}"), 20 + n)
                    .unwrap()
                    .id,
            );
        }
        // The first 55 finished; the last one runs.
        for (n, t) in items[..55].iter().enumerate() {
            f.s.conn
                .execute(
                    "UPDATE tasks SET state = 'done', result = 'ok' WHERE id = ?1",
                    [t.as_str()],
                )
                .unwrap();
            f.s.conn.execute("UPDATE workspace_items SET end_reason = 'done', ended_at = ?2 WHERE task_id = ?1", (t.as_str(), 100 + n as i64)).unwrap();
        }
        let running = items[55].clone();
        assert!(f.s.claim_task(&running, &f.agent, "lease", 200).unwrap());
        let entries: Vec<WorklogEntry> = (0..510)
            .map(|n| WorklogEntry {
                at: 300 + n,
                kind: proto::WorklogKind::Note,
                text: format!("줄 {n}"),
            })
            .collect();
        f.s.append_worklog(&running, &entries).unwrap();
        {
            let tx = f.s.conn.transaction().unwrap();
            for n in 0..305 {
                append_ws_message(
                    &tx,
                    &id,
                    Some(&f.a),
                    WsMsgKind::Chat,
                    None,
                    None,
                    None,
                    &format!("말 {n}"),
                    1000 + n,
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let s = snap(&f, &id);
        assert_eq!(s.conversation.len(), 300);
        assert!(s.conversation_truncated);
        assert_eq!(s.conversation.last().unwrap().body, "말 304");
        assert_eq!(s.worklog.len(), 500);
        assert!(s.worklog_truncated);
        assert_eq!(s.worklog.last().unwrap().text, "줄 509");
        assert_eq!(s.worklog_item.as_ref(), Some(&running));
        assert_eq!(s.history.len(), 50);
        assert_eq!(s.history.first().unwrap().id, items[5]);
        assert_eq!(s.history.last().unwrap().id, items[54]);
        assert!(s.history.iter().all(|i| i.state == ItemState::Done));
    }

    #[test]
    fn item_task_carries_workspace_id() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        let row = f.s.workspace_row(&id).unwrap().unwrap();
        let item = f.s.add_item(&f.room, &row, &f.a, "하나", 20).unwrap();
        let task = f.s.task(&item.id).unwrap().unwrap();
        assert_eq!(task.workspace_id.as_ref(), Some(&id));
        assert_eq!(
            (task.from_agent.clone(), task.target.clone()),
            (f.agent.clone(), proto::Target::Agent(f.agent.clone()))
        );
        assert_eq!(
            (task.kind.as_str(), task.autonomy, task.attachments.len()),
            ("shop", Autonomy::A, 0)
        );
        assert_eq!(f.s.task_workspace(&item.id).unwrap(), Some(id));
    }

    #[test]
    fn departed_member_name_falls_back() {
        let f = fx();
        assert_eq!(f.s.member_name_or_departed(&f.a).unwrap(), "가람");
        assert_eq!(
            f.s.member_name_or_departed(&MemberId("gone".into()))
                .unwrap(),
            "나간 참여자"
        );
    }

    #[test]
    fn open_workspace_for_finds_open_only() {
        let mut f = fx();
        assert_eq!(f.s.open_workspace_for(&f.agent, "shop").unwrap(), None);
        let id = create(&mut f, "shop");
        assert_eq!(
            f.s.open_workspace_for(&f.agent, "shop").unwrap(),
            Some(id.clone())
        );
        assert_eq!(f.s.open_workspace_for(&f.agent, "other").unwrap(), None);
        f.s.conn
            .execute(
                "UPDATE workspaces SET state = 'finishing' WHERE id = ?1",
                [id.as_str()],
            )
            .unwrap();
        assert_eq!(
            f.s.open_workspace_for(&f.agent, "shop").unwrap(),
            Some(id.clone())
        );
        f.s.conn
            .execute(
                "UPDATE workspaces SET state = 'closed' WHERE id = ?1",
                [id.as_str()],
            )
            .unwrap();
        assert_eq!(f.s.open_workspace_for(&f.agent, "shop").unwrap(), None);
        assert!(f.s.open_workspaces_of(&f.a).unwrap().is_empty());
        assert_eq!(snap(&f, &id).phase, WorkspacePhase::Closed);
    }

    fn host_state(store: Store, room: RoomId) -> HostState {
        let (events, _) = tokio::sync::broadcast::channel(16);
        HostState {
            store: std::sync::Mutex::new(store),
            room_id: room,
            room_name: "방".into(),
            room_max: Autonomy::A,
            thread_cap: 20,
            data_dir: std::path::PathBuf::from("unused"),
            artifact_max_bytes: 0,
            events,
            clock: Arc::new(crate::ManualClock::new(0)),
            undelivered: Default::default(),
            connections: Default::default(),
            ws_cache: Default::default(),
            closing: tokio::sync::watch::Sender::new(false),
            ws: crate::WsTiming::default(),
            addr: "127.0.0.1:1".parse().unwrap(),
            fingerprint: [0; 32],
        }
    }

    #[test]
    fn bytes_cached_per_seq_and_change_published_to_participants() {
        let mut f = fx();
        let id = create(&mut f, "shop");
        let (owner, a, room) = (f.owner.clone(), f.a.clone(), f.room.clone());
        let state = host_state(f.s, room.clone());
        let mut rx = state.events.subscribe();
        let first = snapshot_bytes(&state, &id).unwrap().unwrap();
        // A presence change without a seq bump must not change the bytes of this seq.
        state.connections.lock().unwrap().insert(a.clone(), 1);
        let again = snapshot_bytes(&state, &id).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        let row = state
            .store
            .lock()
            .unwrap()
            .workspace_row(&id)
            .unwrap()
            .unwrap();
        state
            .store
            .lock()
            .unwrap()
            .add_item(&room, &row, &a, "하나", 20)
            .unwrap();
        publish_changed(&state, &id).unwrap();
        let env = rx.try_recv().unwrap();
        assert_eq!(
            env.event,
            Event::WorkspaceChanged {
                workspace_id: id.clone(),
                seq: 2
            }
        );
        match env.audience {
            Audience::Members(m) => assert_eq!(m, vec![owner, a.clone()]),
            Audience::All => panic!("workspace change went to everyone"),
        }
        let fresh = snapshot_bytes(&state, &id).unwrap().unwrap();
        let parsed: WorkspaceSnapshot = serde_json::from_slice(&fresh).unwrap();
        assert_eq!(parsed.seq, 2);
        assert!(parsed.members.iter().any(|m| m.member_id == a && m.online));
        assert!(snapshot_bytes(&state, &WorkspaceId::new())
            .unwrap()
            .is_none());
    }
}
