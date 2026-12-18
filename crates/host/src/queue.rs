//! Task queue: creation, atomic claims, leases and the sweeper that requeues expired claims.
//!
//! A task is `queued` until an agent of an approved member claims it. A claim carries a lease
//! (`LEASE_MS`) that heartbeats extend; when it runs out the sweeper puts the task back in the
//! queue. Nothing here ever deletes a task, so a task cannot vanish silently.

use crate::api::{internal, ApiError, Caller, Shared};
use crate::store::Store;
use crate::workspaces::{append_ws_message, audience_for_task, bump_seq, can_see_task};
use crate::{Audience, HostState};
use anyhow::{bail, Result};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use proto::{
    effective_autonomy, AgentId, ArtifactId, Autonomy, CapabilityInfo, ClaimRequest, ClaimResponse, Event, FinishRequest, HeartbeatRequest,
    MemberId, Message, MsgKind, NewTask, RoomId, Target, TaskId, TaskState, TaskView, WorkspaceId, WsMsgKind,
};
use rusqlite::OptionalExtension;
use serde_json::json;
use std::time::Duration;

/// A claim must be renewed within this long or the task goes back to the queue.
pub const LEASE_MS: i64 = 120_000;
/// Shared-conversation notice when an item's lease ran out and it went back to the queue.
pub(crate) const REQUEUE_NOTICE: &str = "주인의 PC 연결이 끊겨 작업을 다시 기다립니다.";
/// How often the sweeper looks for expired leases.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

fn state_str(s: TaskState) -> &'static str {
    match s {
        TaskState::Queued => "queued",
        TaskState::Claimed => "claimed",
        TaskState::Done => "done",
        TaskState::Failed => "failed",
        TaskState::Paused => "paused",
    }
}

fn parse_state(s: &str) -> Result<TaskState> {
    Ok(match s {
        "queued" => TaskState::Queued,
        "claimed" => TaskState::Claimed,
        "done" => TaskState::Done,
        "failed" => TaskState::Failed,
        "paused" => TaskState::Paused,
        other => bail!("unknown task state {other:?} in store"),
    })
}

fn parse_autonomy(s: &str) -> Result<Autonomy> {
    Ok(match s {
        "A" => Autonomy::A,
        "B" => Autonomy::B,
        "C" => Autonomy::C,
        other => bail!("unknown autonomy {other:?} in store"),
    })
}

/// An agent as the queue needs it: owner plus the capabilities that pass the room scope (`kept`)
/// and everything the member submitted.
pub struct AgentRow {
    pub member: MemberId,
    pub kept: Vec<CapabilityInfo>,
    pub submitted: Vec<CapabilityInfo>,
}

const TASK_COLS: &str = "id, room_id, from_agent, target_kind, target_value, kind, body, autonomy, attachments, state, claimed_by, result, created_at, workspace_id";

fn task_from_row(r: &rusqlite::Row<'_>) -> Result<TaskView> {
    let (kind, value): (String, String) = (r.get(3)?, r.get(4)?);
    let target = match kind.as_str() {
        "agent" => Target::Agent(AgentId(value)),
        "capability" => Target::Capability(value),
        other => bail!("unknown target kind {other:?} in store"),
    };
    let attachments: Vec<ArtifactId> = serde_json::from_str(&r.get::<_, String>(8)?)?;
    Ok(TaskView {
        id: TaskId(r.get(0)?),
        room_id: RoomId(r.get(1)?),
        from_agent: AgentId(r.get(2)?),
        target,
        kind: r.get(5)?,
        body: r.get(6)?,
        autonomy: parse_autonomy(&r.get::<_, String>(7)?)?,
        attachments,
        state: parse_state(&r.get::<_, String>(9)?)?,
        claimed_by: r.get::<_, Option<String>>(10)?.map(AgentId),
        result: r.get(11)?,
        created_at: r.get(12)?,
        workspace_id: r.get::<_, Option<String>>(13)?.map(WorkspaceId),
    })
}

impl Store {
    pub fn agent_row(&self, agent: &AgentId) -> Result<Option<AgentRow>> {
        let mut stmt = self.conn.prepare("SELECT member_id, capabilities, submitted_capabilities FROM agents WHERE id = ?1")?;
        let mut rows = stmt.query([agent.as_str()])?;
        let Some(r) = rows.next()? else { return Ok(None) };
        Ok(Some(AgentRow {
            member: MemberId(r.get(0)?),
            kept: serde_json::from_str(&r.get::<_, String>(1)?)?,
            submitted: serde_json::from_str(&r.get::<_, String>(2)?)?,
        }))
    }

    /// Creates a queued task; `workspace` marks it as an item of that shared workspace.
    pub fn create_task(&mut self, room: &RoomId, t: &NewTask, autonomy: Autonomy, workspace: Option<&WorkspaceId>, now: i64) -> Result<TaskId> {
        let tx = self.conn.transaction()?;
        let id = Store::create_task_tx(&tx, room, t, autonomy, workspace, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// [`Store::create_task`] inside the caller's transaction (workspace items are created with
    /// their `workspace_items` row atomically).
    pub(crate) fn create_task_tx(
        tx: &rusqlite::Transaction<'_>,
        room: &RoomId,
        t: &NewTask,
        autonomy: Autonomy,
        workspace: Option<&WorkspaceId>,
        now: i64,
    ) -> Result<TaskId> {
        let id = TaskId::new();
        let (kind, value) = match &t.target {
            Target::Agent(a) => ("agent", a.as_str()),
            Target::Capability(c) => ("capability", c.as_str()),
        };
        let autonomy = match autonomy {
            Autonomy::A => "A",
            Autonomy::B => "B",
            Autonomy::C => "C",
        };
        tx.execute(
            "INSERT INTO tasks (id, room_id, from_agent, target_kind, target_value, kind, body, autonomy, state, attachments, created_at, workspace_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'queued', ?9, ?10, ?11)",
            (
                id.as_str(),
                room.as_str(),
                t.from_agent.as_str(),
                kind,
                value,
                &t.kind,
                &t.body,
                autonomy,
                serde_json::to_string(&t.attachments)?,
                now,
                workspace.map(WorkspaceId::as_str),
            ),
        )?;
        Store::audit(tx, t.from_agent.as_str(), "task_created", id.as_str(), now)?;
        Ok(id)
    }

    pub fn task(&self, id: &TaskId) -> Result<Option<TaskView>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {TASK_COLS} FROM tasks WHERE id = ?1"))?;
        let mut rows = stmt.query([id.as_str()])?;
        rows.next()?.map(task_from_row).transpose()
    }

    pub fn queued_tasks(&self) -> Result<Vec<TaskView>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {TASK_COLS} FROM tasks WHERE state = 'queued' ORDER BY id"))?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(task_from_row(r)?);
        }
        Ok(out)
    }

    /// Atomic claim: a single `UPDATE ... WHERE state = 'queued'`; `false` means someone else won.
    /// `lease_id` fences later heartbeat/finish calls. A workspace item also gets its
    /// `started_at` and a `seq` bump in the same transaction.
    pub fn claim_task(&mut self, id: &TaskId, agent: &AgentId, lease_id: &str, now: i64) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE tasks SET state = 'claimed', claimed_by = ?1, lease_until = ?2, lease_id = ?3 WHERE id = ?4 AND state = 'queued'",
            (agent.as_str(), now + LEASE_MS, lease_id, id.as_str()),
        )?;
        if n == 1 {
            Store::audit(&tx, agent.as_str(), "task_claimed", id.as_str(), now)?;
            if let Some(ws) = workspace_of(&tx, id)? {
                tx.execute("UPDATE workspace_items SET started_at = ?1 WHERE task_id = ?2", (now, id.as_str()))?;
                bump_seq(&tx, &ws)?;
            }
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// Extends the lease; `false` if the agent/lease does not hold the claim. A claim whose thread
    /// is paused still counts, so the runner is not told it lost the task.
    pub fn heartbeat_task(&mut self, id: &TaskId, agent: &AgentId, lease_id: &str, now: i64) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE tasks SET lease_until = ?1 WHERE id = ?2 AND state IN ('claimed', 'paused') AND claimed_by = ?3 AND lease_id = ?4",
            (now + LEASE_MS, id.as_str(), agent.as_str(), lease_id),
        )?;
        if n == 1 {
            Store::audit(&tx, agent.as_str(), "task_heartbeat", id.as_str(), now)?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// Ends a claim as `Done` or `Failed`, keeping the final text and posting it to the thread as
    /// a `Result`/`Failure` message in the same transaction. `None` if not held by `agent` with `lease_id`.
    pub fn finish_task(&mut self, id: &TaskId, agent: &AgentId, lease_id: &str, state: TaskState, result: &str, now: i64) -> Result<Option<Message>> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE tasks SET state = ?1, result = ?2, lease_until = NULL, paused_from = NULL
             WHERE id = ?3 AND state IN ('claimed', 'paused') AND claimed_by = ?4 AND lease_id = ?5",
            (state_str(state), result, id.as_str(), agent.as_str(), lease_id),
        )?;
        if n != 1 {
            return Ok(None);
        }
        Store::audit(&tx, agent.as_str(), &format!("task_{}", state_str(state)), id.as_str(), now)?;
        let kind = if state == TaskState::Done { MsgKind::Result } else { MsgKind::Failure };
        let msg = crate::threads::insert_message(&tx, id, agent, kind, result, false, None, now)?;
        if let Some(ws) = workspace_of(&tx, id)? {
            let (reason, ws_kind) = if state == TaskState::Done { ("done", WsMsgKind::Result) } else { ("failed", WsMsgKind::Failure) };
            tx.execute("UPDATE workspace_items SET end_reason = ?1, ended_at = ?2 WHERE task_id = ?3", (reason, now, id.as_str()))?;
            // The run that asked is over: nobody can answer its open questions any more.
            crate::workspaces::close_questions_tx(&tx, id)?;
            append_ws_message(&tx, &ws, None, ws_kind, Some(id), None, None, result, now)?;
            bump_seq(&tx, &ws)?;
        }
        tx.commit()?;
        Ok(Some(msg))
    }

    /// Newest first; `limit` is applied after the optional state filter. Shared-workspace items
    /// are never listed: only their participants may see them.
    pub fn list_tasks(&self, state: Option<TaskState>, limit: u32) -> Result<Vec<TaskView>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TASK_COLS} FROM tasks WHERE (?1 IS NULL OR state = ?1) AND workspace_id IS NULL ORDER BY created_at DESC, rowid DESC LIMIT ?2"
        ))?;
        let mut rows = stmt.query((state.map(state_str), limit))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(task_from_row(r)?);
        }
        Ok(out)
    }

    /// Puts every claim whose lease ran out back in the queue and returns those tasks. A
    /// workspace item loses its `started_at` and its open questions, gets a notice in the shared
    /// conversation and a `seq` bump; it keeps its position, so it is the front again.
    pub fn requeue_expired(&mut self, now: i64) -> Result<Vec<TaskId>> {
        let tx = self.conn.transaction()?;
        let rows: Vec<(String, Option<String>)> = {
            let mut stmt =
                tx.prepare("SELECT id, workspace_id FROM tasks WHERE state = 'claimed' AND (lease_until IS NULL OR lease_until <= ?1)")?;
            let rows = stmt.query_map([now], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for (id, ws) in &rows {
            tx.execute("UPDATE tasks SET state = 'queued', claimed_by = NULL, lease_until = NULL, lease_id = NULL WHERE id = ?1", [id])?;
            Store::audit(&tx, "host", "lease_expired", id, now)?;
            if let Some(ws) = ws {
                let (ws, task) = (WorkspaceId(ws.clone()), TaskId(id.clone()));
                tx.execute("UPDATE workspace_items SET started_at = NULL WHERE task_id = ?1", [id])?;
                // The run that asked is gone: its open questions are closed so the rerun does not
                // start in `waiting_answer` and a late answer cannot reach the new run's thread.
                crate::workspaces::close_questions_tx(&tx, &task)?;
                append_ws_message(&tx, &ws, None, WsMsgKind::System, Some(&task), None, None, REQUEUE_NOTICE, now)?;
                bump_seq(&tx, &ws)?;
            }
        }
        tx.commit()?;
        Ok(rows.into_iter().map(|(id, _)| TaskId(id)).collect())
    }
}

/// The shared workspace a task is an item of, read inside an open transaction.
fn workspace_of(tx: &rusqlite::Transaction<'_>, task: &TaskId) -> Result<Option<WorkspaceId>> {
    let ws: Option<Option<String>> =
        tx.query_row("SELECT workspace_id FROM tasks WHERE id = ?1", [task.as_str()], |r| r.get(0)).optional()?;
    Ok(ws.flatten().map(WorkspaceId))
}

/// Members that should hear about a task: the target's owner for agent tasks; for capability
/// tasks every member with a connected agent offering it (within the room scope).
fn audience_for(state: &HostState, target: &Target) -> Result<Vec<MemberId>> {
    match target {
        Target::Agent(a) => Ok(state.store.lock().unwrap().agent_row(a)?.map(|r| r.member).into_iter().collect()),
        Target::Capability(name) => {
            let online: std::collections::HashSet<MemberId> =
                state.connections.lock().unwrap().iter().filter(|(_, n)| **n > 0).map(|(m, _)| m.clone()).collect();
            let agents = state.store.lock().unwrap().agents()?;
            let mut out: Vec<MemberId> = Vec::new();
            for a in agents {
                if online.contains(&a.member_id) && a.capabilities.iter().any(|c| &c.name == name) && !out.contains(&a.member_id) {
                    out.push(a.member_id);
                }
            }
            Ok(out)
        }
    }
}

/// Tells the right members that a queued task can be claimed. A shared-workspace item is only
/// announced to the workspace owner, and only while it is the front with nothing running.
pub(crate) fn announce(state: &HostState, task_id: &TaskId, target: &Target) -> Result<()> {
    let ws_owner = {
        let store = state.store.lock().unwrap();
        match store.task_workspace(task_id)? {
            None => None,
            Some(ws) => {
                if !is_next_item(&store, &ws, task_id)? {
                    return Ok(());
                }
                store.workspace_row(&ws)?.map(|r| r.owner_member)
            }
        }
    };
    if let Some(owner) = ws_owner {
        state.publish(Audience::Members(vec![owner]), Event::TaskAvailable { task_id: task_id.clone() });
        return Ok(());
    }
    let members = audience_for(state, target)?;
    if !members.is_empty() {
        state.publish(Audience::Members(members), Event::TaskAvailable { task_id: task_id.clone() });
    }
    Ok(())
}

/// Whether a workspace item is the one its owner's agent should run next: the queue front while
/// nothing in the workspace runs.
fn is_next_item(store: &Store, ws: &WorkspaceId, task: &TaskId) -> Result<bool> {
    Ok(store.ws_running(ws)?.is_none() && store.ws_front(ws)?.as_ref() == Some(task))
}

/// `TaskAvailable` events for every queued task this member's agents could take; sent when its
/// socket connects. Of shared-workspace items only the next item of the member's own workspaces.
pub(crate) fn available_for_member(state: &HostState, member: &MemberId) -> Result<Vec<Event>> {
    let store = state.store.lock().unwrap();
    let mine: Vec<_> = store.agents()?.into_iter().filter(|a| &a.member_id == member).collect();
    let mut out = Vec::new();
    for t in store.queued_tasks()? {
        let takes = match &t.workspace_id {
            Some(ws) => {
                store.workspace_row(ws)?.is_some_and(|r| &r.owner_member == member) && is_next_item(&store, ws, &t.id)?
            }
            None => match &t.target {
                Target::Agent(a) => mine.iter().any(|m| &m.id == a),
                Target::Capability(c) => mine.iter().any(|m| m.capabilities.iter().any(|cap| &cap.name == c)),
            },
        };
        if takes {
            out.push(Event::TaskAvailable { task_id: t.id });
        }
    }
    Ok(out)
}

/// Requeues expired leases and announces the tasks again. Returns how many were requeued.
pub(crate) fn sweep(state: &HostState) -> Result<usize> {
    let now = state.now();
    let ids = state.store.lock().unwrap().requeue_expired(now)?;
    for id in &ids {
        state.publish(audience_for_task(state, id)?, Event::TaskStateChanged { task_id: id.clone(), state: TaskState::Queued });
        let task = state.store.lock().unwrap().task(id)?;
        if let Some(task) = task {
            if let Some(ws) = &task.workspace_id {
                crate::workspaces::publish_changed(state, ws)?;
            }
            announce(state, id, &task.target)?;
        }
    }
    Ok(ids.len())
}

pub(crate) async fn sweeper(state: std::sync::Arc<HostState>) {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
    loop {
        tick.tick().await;
        if let Err(e) = sweep(&state) {
            eprintln!("host sweep failed: {e}");
        }
    }
}

// ---- HTTP handlers ----

const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;

pub(crate) async fn create_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    headers: HeaderMap,
    Json(new): Json<NewTask>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if headers.get("x-agent-session").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("runner")) {
        return Err(ApiError(FORBIDDEN, "runner_cannot_request"));
    }
    // v1 executes autonomy A only; the owner's own setting is unknown here, so assume A.
    if matches!(new.autonomy, Some(Autonomy::B | Autonomy::C)) || effective_autonomy(Autonomy::A, state.room_max, new.autonomy) != Autonomy::A {
        return Err(ApiError(StatusCode::UNPROCESSABLE_ENTITY, "autonomy_not_supported"));
    }
    if matches!(&new.target, Target::Capability(c) if c.trim().is_empty()) || new.kind.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad_task"));
    }
    let id = {
        let mut store = state.store.lock().unwrap();
        match store.agent_row(&new.from_agent).map_err(internal)? {
            Some(a) if a.member == member => {}
            _ => return Err(ApiError(FORBIDDEN, "not_your_agent")),
        }
        if let Target::Agent(a) = &new.target {
            if store.agent_row(a).map_err(internal)?.is_none() {
                return Err(ApiError(StatusCode::NOT_FOUND, "unknown_target"));
            }
        }
        store.create_task(&state.room_id, &new, Autonomy::A, None, state.now()).map_err(internal)?
    };
    announce(&state, &id, &new.target).map_err(internal)?;
    Ok(Json(json!({ "task_id": id })))
}

#[derive(serde::Deserialize)]
pub(crate) struct ListQuery {
    state: Option<String>,
    limit: Option<u32>,
}

/// Every task in the room, newest first (any member may look).
pub(crate) async fn list_tasks(
    State(state): State<Shared>,
    Extension(_caller): Extension<Caller>,
    axum::extract::Query(q): axum::extract::Query<ListQuery>,
) -> Result<Json<Vec<TaskView>>, ApiError> {
    let filter = match q.state.as_deref() {
        None => None,
        Some(s) => Some(parse_state(s).map_err(|_| ApiError(StatusCode::BAD_REQUEST, "bad_state"))?),
    };
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    state.store.lock().unwrap().list_tasks(filter, limit).map(Json).map_err(internal)
}

pub(crate) async fn get_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<TaskView>, ApiError> {
    let store = state.store.lock().unwrap();
    visible_task(&store, &TaskId(id), &member).map(Json)
}

/// The task, if it exists for this member: shared-workspace items only exist for their
/// participants (`404 unknown_task` otherwise, hiding that they exist).
pub(crate) fn visible_task(store: &Store, id: &TaskId, member: &MemberId) -> Result<TaskView, ApiError> {
    let unknown = || ApiError(StatusCode::NOT_FOUND, "unknown_task");
    let task = store.task(id).map_err(internal)?.ok_or_else(unknown)?;
    if !can_see_task(store, &task, member).map_err(internal)? {
        return Err(unknown());
    }
    Ok(task)
}

pub(crate) async fn claim_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(req): Json<ClaimRequest>,
) -> Result<Json<ClaimResponse>, ApiError> {
    let id = TaskId(id);
    let lease_id = crate::random_secret();
    let ws = {
        let mut store = state.store.lock().unwrap();
        let task = visible_task(&store, &id, &member)?;
        let agent = match store.agent_row(&req.agent_id).map_err(internal)? {
            Some(a) if a.member == member => a,
            _ => return Err(ApiError(FORBIDDEN, "not_your_agent")),
        };
        if let Some(ws) = &task.workspace_id {
            // Only the workspace's agent runs its items, one at a time, in queue order.
            let row = store.workspace_row(ws).map_err(internal)?.ok_or_else(|| internal(format!("unknown workspace {ws}")))?;
            if req.agent_id != row.agent_id {
                return Err(ApiError(FORBIDDEN, "not_workspace_agent"));
            }
            if task.state != TaskState::Queued {
                return Err(ApiError(StatusCode::CONFLICT, "not_queued"));
            }
            if !is_next_item(&store, ws, &id).map_err(internal)? {
                return Err(ApiError(StatusCode::CONFLICT, "not_your_turn"));
            }
            // The run resets to the reported `head`: before the last done item's change report
            // arrives, that item's commit would be dropped (spec §6.1, final review I1).
            if store.changes_pending(ws).map_err(internal)? {
                return Err(ApiError(StatusCode::CONFLICT, "changes_pending"));
            }
        }
        match &task.target {
            Target::Agent(a) if a != &req.agent_id => return Err(ApiError(FORBIDDEN, "not_target")),
            Target::Agent(_) => {}
            Target::Capability(name) => {
                if !agent.kept.iter().any(|c| &c.name == name) {
                    // Registered once but filtered out by the room rules since.
                    let code = if agent.submitted.iter().any(|c| &c.name == name) { "out_of_scope" } else { "not_target" };
                    return Err(ApiError(FORBIDDEN, code));
                }
            }
        }
        if !store.claim_task(&id, &req.agent_id, &lease_id, state.now()).map_err(internal)? {
            return Err(ApiError(StatusCode::CONFLICT, "not_queued"));
        }
        task.workspace_id
    };
    if let Some(ws) = &ws {
        crate::workspaces::publish_changed(&state, ws).map_err(internal)?;
    }
    state.publish(audience_for_task(&state, &id).map_err(internal)?, Event::TaskStateChanged { task_id: id.clone(), state: TaskState::Claimed });
    Ok(Json(ClaimResponse { task_id: id, lease_id, lease_ms: LEASE_MS }))
}

/// The agent holding the claim, if it belongs to the caller's member.
fn require_claimer(store: &Store, id: &TaskId, member: &MemberId) -> Result<AgentId, ApiError> {
    let task = visible_task(store, id, member)?;
    // A paused thread keeps its claim: `claimed_by` is only set while someone holds the task.
    let (TaskState::Claimed | TaskState::Paused, Some(agent)) = (task.state, task.claimed_by) else {
        // The owner stopped this workspace item: its lease was revoked (plan R3).
        if task.workspace_id.is_some() && store.item_end_reason(id).map_err(internal)?.as_deref() == Some("stopped") {
            return Err(ApiError(StatusCode::CONFLICT, "stale_lease"));
        }
        return Err(ApiError(StatusCode::CONFLICT, "not_claimed"));
    };
    match store.agent_row(&agent).map_err(internal)? {
        Some(a) if &a.member == member => Ok(agent),
        _ => Err(ApiError(FORBIDDEN, "not_claimer")),
    }
}

pub(crate) async fn heartbeat_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(req): Json<HeartbeatRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = TaskId(id);
    let mut store = state.store.lock().unwrap();
    let agent = require_claimer(&store, &id, &member)?;
    if !store.heartbeat_task(&id, &agent, &req.lease_id, state.now()).map_err(internal)? {
        return Err(ApiError(StatusCode::CONFLICT, "stale_lease"));
    }
    Ok(Json(json!({ "lease_ms": LEASE_MS })))
}

pub(crate) async fn finish_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
    Json(req): Json<FinishRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !matches!(req.state, TaskState::Done | TaskState::Failed) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad_state"));
    }
    let id = TaskId(id);
    let (message, ws) = {
        let mut store = state.store.lock().unwrap();
        let agent = require_claimer(&store, &id, &member)?;
        let message = store
            .finish_task(&id, &agent, &req.lease_id, req.state, &req.body, state.now())
            .map_err(internal)?
            .ok_or(ApiError(StatusCode::CONFLICT, "stale_lease"))?;
        (message, store.task_workspace(&id).map_err(internal)?)
    };
    if let Some(ws) = &ws {
        crate::workspaces::publish_changed(&state, ws).map_err(internal)?;
    }
    crate::threads::announce_message(&state, &message).map_err(internal)?;
    state.publish(audience_for_task(&state, &id).map_err(internal)?, Event::TaskStateChanged { task_id: id, state: req.state });
    if let Some(ws) = &ws {
        crate::workspaces::announce_next(&state, ws).map_err(internal)?;
    }
    Ok(Json(json!({ "ok": true })))
}
