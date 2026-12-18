//! Shared workspaces: storage, the snapshot every participant sees, its `seq` and byte cache.
//!
//! Every write that changes what the snapshot shows runs in one transaction that also calls
//! [`bump_seq`]. The snapshot is a pure function of the database plus who is online, and its bytes
//! are cached per `seq` in `HostState.ws_cache`, so one `seq` always maps to one byte string.

use crate::store::Store;
use crate::{Audience, HostState};
use anyhow::{bail, Result};
use proto::{
    AgentId, Autonomy, Event, ItemState, MemberId, MessageId, NewTask, RoomId, Target, TaskId,
    WorklogEntry, WorkspaceChanges, WorkspaceId, WorkspaceItem, WorkspaceMember, WorkspaceMessage,
    WorkspacePhase, WorkspaceRole, WorkspaceSnapshot, WorkspaceState, WsMsgKind,
};
use rusqlite::{OptionalExtension, Transaction};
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
