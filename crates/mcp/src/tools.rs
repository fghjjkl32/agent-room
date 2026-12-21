//! The 13 MCP tools. Results are JSON text; problems the AI should read (unknown room, host
//! refusals, ...) come back as tool errors with Korean text.

use crate::{RoomRegistry, RunnerSide, Session};
use member::{MemberError, RoomClient};
use proto::*;
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::tool::{Extension, ToolCallContext, ToolRouter};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult, PaginatedRequestParams};
use rmcp::schemars::{self, JsonSchema};
use rmcp::service::RequestContext;
use rmcp::{tool, tool_handler, tool_router, ErrorData, RoleServer, ServerHandler};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// Tools a user session sees.
pub const TOOLS_USER: [&str; 13] = [
    "list_rooms",
    "list_agents",
    "send_request",
    "get_thread",
    "reply",
    "wait_for_update",
    "download_artifact",
    "list_workspaces",
    "get_workspace",
    "workspace_request",
    "workspace_post",
    "workspace_cancel",
    "wait_for_workspace",
];
/// Tools a runner session sees (R22).
pub const TOOLS_RUNNER: [&str; 4] = ["get_thread", "reply", "wait_for_update", "download_artifact"];

const MAX_WAIT_SECS: u64 = 600;
/// `include_diff` returns the patch text up to this size.
const MAX_DIFF_BYTES: u64 = 512 * 1024;
const POLL_EVERY: Duration = Duration::from_secs(2);

type Parts = Extension<http::request::Parts>;
type ToolResult = Result<CallToolResult, ErrorData>;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RoomArgs {
    /// Room name or id.
    room: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendRequestArgs {
    /// Room name or id.
    room: String,
    /// Agent name or agent id, or a capability ("할 줄 아는 일") name. Agent ids and names are
    /// matched first; a name two members both use is refused with the candidates' ids.
    to: String,
    /// Kind of work, e.g. "code".
    kind: String,
    /// What to do.
    body: String,
    /// "A" (open a PR, default), "B" (merge) or "C" (deploy). v1 runs only A.
    autonomy: Option<String>,
    /// Artifact ids, or absolute paths (`/...`, `~/...`, on Windows also `C:\...`) of local files to
    /// upload and attach.
    /// Files in hidden folders of the home, in the Agent Room folder, symlinks, or outside the
    /// member's `[access]` folders are refused.
    attachments: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskArgs {
    /// Room name or id.
    room: String,
    task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReplyArgs {
    /// Room name or id.
    room: String,
    task_id: String,
    body: String,
    /// Set when a person must look at this (raises a notification).
    needs_human: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitArgs {
    /// Room name or id.
    room: String,
    task_id: String,
    /// Seconds to wait, at most 600.
    timeout_secs: u64,
    /// Only count messages after this message id (default: the newest message when called).
    after_message_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DownloadArgs {
    /// Room name or id.
    room: String,
    artifact_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetWorkspaceArgs {
    /// Room name or id.
    room: String,
    workspace_id: String,
    /// Also return the cumulative patch text (up to 512 KB; larger ones are left to download_artifact).
    include_diff: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceRequestArgs {
    /// Room name or id.
    room: String,
    workspace_id: String,
    /// What the workspace's AI should do.
    body: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspacePostArgs {
    /// Room name or id.
    room: String,
    workspace_id: String,
    body: String,
    /// Id of the AI question this answers; leave out for a plain chat message.
    reply_to: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceCancelArgs {
    /// Room name or id.
    room: String,
    workspace_id: String,
    /// A queued request (item) id. Yours, or anyone's if you own the workspace.
    item_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitWorkspaceArgs {
    /// Room name or id.
    room: String,
    workspace_id: String,
    /// Return once the workspace's seq is greater than this.
    after_seq: u64,
    /// Seconds to wait (default and maximum 600).
    timeout_secs: Option<u64>,
}

/// One MCP session's handler. The session kind is read per request from the HTTP request
/// extensions that the auth middleware filled in.
#[derive(Clone)]
pub struct McpServer {
    reg: Arc<RoomRegistry>,
    tool_router: ToolRouter<McpServer>,
}

fn session_of(parts: &http::request::Parts) -> Result<Session, ErrorData> {
    parts.extensions.get::<Session>().cloned().ok_or_else(|| ErrorData::invalid_request("unauthenticated", None))
}

fn allowed(session: &Session, tool: &str) -> bool {
    match session {
        Session::User => TOOLS_USER.contains(&tool),
        Session::Runner { .. } => TOOLS_RUNNER.contains(&tool),
    }
}

fn fail(msg: impl Into<String>) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(msg.into())]))
}

fn ok_json(v: serde_json::Value) -> ToolResult {
    Ok(CallToolResult::success(vec![ContentBlock::text(v.to_string())]))
}

/// Korean text for a host/member error, with friendlier wording for the codes an AI hits.
fn host_error(e: &MemberError) -> String {
    match e.code() {
        Some("autonomy_not_supported") => "지금 버전은 자율 단계 A(PR 까지)만 실행합니다. autonomy 를 빼거나 \"A\" 로 보내 주세요.".into(),
        Some("runner_cannot_request") => "작업 실행 중인 AI 는 새 요청을 보낼 수 없습니다.".into(),
        Some("unknown_target") => "받는 에이전트나 할 줄 아는 일을 방에서 찾지 못했습니다.".into(),
        Some("unknown_task") => "작업을 찾지 못했습니다.".into(),
        Some("unknown_artifact") => "파일을 찾지 못했습니다.".into(),
        Some("thread_paused") => "대화가 메시지 한도에 닿아 멈췄습니다. 사람이 이어가기를 눌러야 합니다.".into(),
        Some("task_finished") => "이미 끝난 작업이라 메시지를 보낼 수 없습니다.".into(),
        Some("not_participant") | Some("not_your_agent") => "이 작업의 요청자나 담당자가 아니라서 메시지를 보낼 수 없습니다.".into(),
        _ => e.to_string(),
    }
}

/// `to` of `send_request`: an agent id, else a unique agent name, else a capability name. Two
/// agents with the same name (on different PCs) are never guessed between.
fn resolve_target(agents: &[AgentInfo], to: &str) -> Result<Target, String> {
    if let Some(x) = agents.iter().find(|x| x.id.as_str() == to) {
        return Ok(Target::Agent(x.id.clone()));
    }
    let named: Vec<&AgentInfo> = agents.iter().filter(|x| x.name == to).collect();
    match named.as_slice() {
        [] => Ok(Target::Capability(to.to_string())),
        [one] => Ok(Target::Agent(one.id.clone())),
        many => {
            let list = many
                .iter()
                .map(|x| {
                    let owner = if x.member_name.is_empty() { x.member_id.to_string() } else { x.member_name.clone() };
                    format!("- {owner} 의 PC: 에이전트 id {}", x.id)
                })
                .collect::<Vec<_>>()
                .join("\n");
            Err(format!("'{to}' 이름의 에이전트가 방에 여러 개 있어 누구에게 보낼지 정하지 않았습니다.\n{list}\n받을 에이전트의 id 를 to 에 넣어 다시 보내 주세요."))
        }
    }
}

macro_rules! tri {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return fail(host_error(&e)),
        }
    };
}

impl McpServer {
    pub fn new(reg: Arc<RoomRegistry>) -> McpServer {
        McpServer { reg, tool_router: Self::tool_router() + Self::workspace_router() }
    }

    fn room(&self, name_or_id: &str) -> Result<(String, RoomClient), String> {
        self.reg.room(name_or_id).ok_or_else(|| format!("'{name_or_id}' 방을 찾지 못했습니다. list_rooms 로 이름을 확인해 주세요."))
    }

    /// Client for a call; runner sessions carry `X-Agent-Session: runner:<task>` to the host too.
    fn client_for(&self, session: &Session, client: RoomClient) -> RoomClient {
        match session {
            Session::User => client,
            Session::Runner { task_id, .. } => client.with_session(format!("runner:{task_id}")),
        }
    }

    /// Runner sessions may only touch their own task.
    fn check_task(session: &Session, task: &str) -> Result<(), String> {
        match session {
            Session::Runner { task_id, .. } if task_id.as_str() != task => Err("이 작업에는 접근할 수 없습니다. 지금 맡은 작업만 볼 수 있습니다.".into()),
            _ => Ok(()),
        }
    }

    async fn my_agents(client: &RoomClient) -> Result<Vec<AgentInfo>, MemberError> {
        Ok(client.agents().await?.into_iter().filter(|a| a.member_id == *client.member_id()).collect())
    }
}

#[tool_router]
impl McpServer {
    #[tool(description = "List the rooms this PC has joined (참여한 방 목록).")]
    async fn list_rooms(&self) -> ToolResult {
        let rooms: Vec<_> = self.reg.list_rooms().into_iter().map(|(id, name)| serde_json::json!({"id": id, "name": name})).collect();
        ok_json(serde_json::Value::Array(rooms))
    }

    #[tool(description = "List agents in a room with their status and capabilities (방의 에이전트 목록).")]
    async fn list_agents(&self, Parameters(a): Parameters<RoomArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let agents = tri!(client.agents().await);
        ok_json(serde_json::to_value(agents).unwrap_or_default())
    }

    #[tool(description = "Send a task to another agent (by agent name) or to whoever offers a capability. Returns the task id (작업 요청 보내기).")]
    async fn send_request(&self, Parameters(a): Parameters<SendRequestArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let autonomy = match a.autonomy.as_deref().map(|s| s.trim().to_ascii_uppercase()) {
            None => None,
            Some(s) if s.is_empty() => None,
            Some(s) => match s.as_str() {
                "A" => Some(Autonomy::A),
                "B" => Some(Autonomy::B),
                "C" => Some(Autonomy::C),
                _ => return fail("autonomy 는 \"A\", \"B\", \"C\" 중 하나여야 합니다."),
            },
        };
        let agents = tri!(client.agents().await);
        let from_agent = match self.reg.default_agent(client.room_id()) {
            Some(id) => id,
            None => match agents.iter().find(|x| x.member_id == *client.member_id()) {
                Some(x) => x.id.clone(),
                None => return fail("이 PC 에 등록된 에이전트가 이 방에 없습니다. 먼저 에이전트를 등록해 주세요."),
            },
        };
        let target = match resolve_target(&agents, a.to.trim()) {
            Ok(t) => t,
            Err(m) => return fail(m),
        };
        let mut attachments = Vec::new();
        for item in a.attachments.unwrap_or_default() {
            // Anything that is not an id (`/`, `\`, `:`, `~`, `.`) is a local file and must pass the
            // checks; it never falls back to being an artifact id (`C:\x` on Windows).
            if !proto::is_safe_id(&item) {
                let path = match self.reg.check_attachment(&item) {
                    Ok(p) => p,
                    Err(m) => return fail(m),
                };
                attachments.push(tri!(client.upload_artifact_file(None, &path).await));
            } else {
                attachments.push(ArtifactId(item));
            }
        }
        let task = NewTask { from_agent, target: target.clone(), kind: a.kind, body: a.body, autonomy, attachments };
        let id = tri!(client.create_task(&task).await);
        ok_json(serde_json::json!({"task_id": id, "target": target}))
    }

    #[tool(description = "Show a task with its state, result, messages (the request first) and worklog (작업과 대화 보기). For code tasks a worklog entry of kind `changes` lists the commits and changed files with +/- line counts, and names the artifact id of the full diff (fetch it with download_artifact).")]
    async fn get_thread(&self, Extension(parts): Parts, Parameters(a): Parameters<TaskArgs>) -> ToolResult {
        let session = session_of(&parts)?;
        if let Err(m) = Self::check_task(&session, &a.task_id) {
            return fail(m);
        }
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let client = self.client_for(&session, client);
        let id = TaskId(a.task_id);
        let task = tri!(client.task(&id).await);
        let messages = tri!(client.messages(&id, None).await);
        let worklog = tri!(client.worklog(&id).await);
        // R21: the host stores no Request message; the task body is shown as the first entry.
        let mut thread = vec![serde_json::json!({
            "id": null, "from": task.from_agent, "kind": "request", "body": task.body,
            "needs_human": false, "answered_by": null, "at": task.created_at,
        })];
        thread.extend(messages.iter().map(|m| serde_json::to_value(m).unwrap_or_default()));
        ok_json(serde_json::json!({"task": task, "messages": thread, "worklog": worklog}))
    }

    #[tool(description = "Post a message on a task thread: a question from the worker side, or an answer from the requester side (대화에 답하기).")]
    async fn reply(&self, Extension(parts): Parts, Parameters(a): Parameters<ReplyArgs>) -> ToolResult {
        let session = session_of(&parts)?;
        if let Err(m) = Self::check_task(&session, &a.task_id) {
            return fail(m);
        }
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let client = self.client_for(&session, client);
        let id = TaskId(a.task_id);
        let task = tri!(client.task(&id).await);
        let mine: HashSet<AgentId> = tri!(Self::my_agents(&client).await).into_iter().map(|x| x.id).collect();
        let requester = mine.contains(&task.from_agent).then(|| task.from_agent.clone());
        let claimer = task.claimed_by.clone().filter(|c| mine.contains(c));
        let as_requester = |by| requester.clone().map(|from| (from, MsgKind::Answer, Some(by)));
        let as_claimer = || claimer.clone().map(|from| (from, MsgKind::Question, None));
        // Side rules (documented in the task report): user sessions speak for the requester
        // first; runner sessions for the claimer first unless registered as the requester side.
        let pick = match &session {
            Session::User => as_requester(AnsweredBy::Human).or_else(as_claimer),
            Session::Runner { side: RunnerSide::Auto, .. } => as_claimer().or_else(|| as_requester(AnsweredBy::Ai)),
            Session::Runner { side: RunnerSide::Claimer, .. } => as_claimer(),
            Session::Runner { side: RunnerSide::Requester, .. } => as_requester(AnsweredBy::Ai),
        };
        let Some((from, kind, answered_by)) = pick else {
            return fail("이 작업의 요청자나 담당자가 아니라서 메시지를 보낼 수 없습니다.");
        };
        let msg = PostMessage { from, kind, body: a.body, needs_human: a.needs_human.unwrap_or(false), answered_by };
        let posted = tri!(client.post_message(&id, &msg).await);
        ok_json(serde_json::to_value(posted).unwrap_or_default())
    }

    #[tool(description = "Wait (at most timeout_secs, ≤ 600) until a task gets a new message or changes state (새 소식 기다리기).")]
    async fn wait_for_update(&self, Extension(parts): Parts, Parameters(a): Parameters<WaitArgs>) -> ToolResult {
        let session = session_of(&parts)?;
        if let Err(m) = Self::check_task(&session, &a.task_id) {
            return fail(m);
        }
        if a.timeout_secs > MAX_WAIT_SECS {
            return fail(format!("timeout_secs 는 {MAX_WAIT_SECS} 이하로 주세요."));
        }
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let client = self.client_for(&session, client);
        let id = TaskId(a.task_id);
        let start_state = tri!(client.task(&id).await).state;
        let after = match a.after_message_id {
            Some(m) => Some(MessageId(m)),
            None => tri!(client.messages(&id, None).await).last().map(|m| m.id.clone()),
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(a.timeout_secs);
        // Events only wake us up early; each wake (and every POLL_EVERY) re-reads the host, so a
        // missed event costs at most one poll interval.
        let mut events = Some(Box::pin(client.events()));
        loop {
            let messages = tri!(client.messages(&id, after.as_ref()).await);
            let state = tri!(client.task(&id).await).state;
            if !messages.is_empty() || state != start_state {
                return ok_json(serde_json::json!({"update": true, "state": state, "messages": messages}));
            }
            let next_event = async {
                match events.as_mut() {
                    Some(ev) => futures_util::StreamExt::next(ev).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    return ok_json(serde_json::json!({"update": false, "state": state, "messages": [], "note": "새 소식이 없습니다."}));
                }
                ev = next_event => if ev.is_none() { events = None; },
                _ = tokio::time::sleep(POLL_EVERY) => {}
            }
        }
    }

    #[tool(description = "Download a shared file and return its local path: ~/AgentRoom/받은 파일/ for user sessions, <workdir>/agent-room-in/ inside a task run (파일 받기).")]
    async fn download_artifact(&self, Extension(parts): Parts, Parameters(a): Parameters<DownloadArgs>) -> ToolResult {
        let session = session_of(&parts)?;
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let client = self.client_for(&session, client);
        let dir = match &session {
            Session::Runner { download_dir: Some(d), .. } => d.clone(),
            _ => self.reg.download_dir().to_path_buf(),
        };
        let path = tri!(client.download_artifact_into(&ArtifactId(a.artifact_id), &dir).await);
        Ok(CallToolResult::success(vec![ContentBlock::text(path.display().to_string())]))
    }
}

#[tool_router(router = workspace_router)]
impl McpServer {
    #[tool(description = "List the shared workspaces you take part in, in a room (공동 작업 공간 목록).")]
    async fn list_workspaces(&self, Parameters(a): Parameters<RoomArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let list = tri!(client.workspaces().await);
        ok_json(serde_json::to_value(list).unwrap_or_default())
    }

    #[tool(description = "Read the shared workspace state: queue, live worklog, cumulative changes and conversation (공동 작업 공간 보기). With include_diff the cumulative patch text is returned as {\"snapshot\", \"diff\"}; over 512 KB it is left out (diff_too_large) and download_artifact fetches it.")]
    async fn get_workspace(&self, Parameters(a): Parameters<GetWorkspaceArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let id = WorkspaceId(a.workspace_id);
        let raw = tri!(client.workspace_raw(&id).await);
        let snapshot: serde_json::Value = match serde_json::from_slice(&raw) {
            Ok(v) => v,
            Err(e) => return fail(format!("방 서버의 응답을 읽지 못했습니다: {e}")),
        };
        if a.include_diff != Some(true) {
            return ok_json(snapshot);
        }
        let artifact = snapshot.pointer("/changes/patch_artifact_id").and_then(|v| v.as_str()).map(|s| ArtifactId(s.to_string()));
        let Some(artifact) = artifact else {
            return ok_json(serde_json::json!({"snapshot": snapshot, "diff": ""}));
        };
        let dir = tempfile::tempdir().map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let path = dir.path().join("changes.patch");
        let size = tri!(client.download_artifact(&artifact, &path).await);
        if size > MAX_DIFF_BYTES {
            return ok_json(serde_json::json!({
                "snapshot": snapshot,
                "diff_too_large": true,
                "hint": format!("diff 가 512 KB 를 넘습니다. download_artifact 로 artifact_id {artifact} 를 받아 파일로 읽어 주세요."),
            }));
        }
        let bytes = tokio::fs::read(&path).await.map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        ok_json(serde_json::json!({"snapshot": snapshot, "diff": String::from_utf8_lossy(&bytes)}))
    }

    #[tool(description = "Add a request to the shared workspace queue; the owner's AI runs it in order. Returns the queued item (공동 작업 공간에 요청 보내기).")]
    async fn workspace_request(&self, Parameters(a): Parameters<WorkspaceRequestArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let item = tri!(client.workspace_request(&WorkspaceId(a.workspace_id), &a.body).await);
        ok_json(serde_json::to_value(item).unwrap_or_default())
    }

    #[tool(description = "Post a message in the shared workspace conversation; with reply_to it answers an AI question (공동 대화에 글 남기기).")]
    async fn workspace_post(&self, Parameters(a): Parameters<WorkspacePostArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let post = WorkspacePost { body: a.body, reply_to: a.reply_to.map(MessageId) };
        let msg = tri!(client.workspace_post(&WorkspaceId(a.workspace_id), &post).await);
        ok_json(serde_json::to_value(msg).unwrap_or_default())
    }

    #[tool(description = "Cancel a queued request: your own, or anyone's if you own the workspace (공동 작업 요청 취소).")]
    async fn workspace_cancel(&self, Parameters(a): Parameters<WorkspaceCancelArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        tri!(client.workspace_cancel(&WorkspaceId(a.workspace_id), &TaskId(a.item_id)).await);
        ok_json(serde_json::json!({}))
    }

    #[tool(description = "Wait (at most timeout_secs, ≤ 600) until the shared workspace's seq passes after_seq; returns the new state, or {\"timeout\": true, \"seq\": n} (공동 작업 공간 새 소식 기다리기).")]
    async fn wait_for_workspace(&self, Parameters(a): Parameters<WaitWorkspaceArgs>) -> ToolResult {
        let (_, client) = match self.room(&a.room) {
            Ok(r) => r,
            Err(m) => return fail(m),
        };
        let id = WorkspaceId(a.workspace_id);
        let secs = a.timeout_secs.unwrap_or(MAX_WAIT_SECS).min(MAX_WAIT_SECS);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let raw = tri!(client.workspace_raw(&id).await);
            let snapshot: serde_json::Value = match serde_json::from_slice(&raw) {
                Ok(v) => v,
                Err(e) => return fail(format!("방 서버의 응답을 읽지 못했습니다: {e}")),
            };
            let seq = snapshot["seq"].as_u64().unwrap_or(0);
            if seq > a.after_seq {
                return ok_json(snapshot);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return ok_json(serde_json::json!({"timeout": true, "seq": seq}));
            }
            tokio::time::sleep(POLL_EVERY.min(deadline - now)).await;
        }
    }
}

#[tool_handler(name = "agent-room", instructions = "Agent Room: 같은 사무실 PC 의 AI 에이전트끼리 작업을 주고받는 방입니다.")]
impl ServerHandler for McpServer {
    async fn list_tools(&self, request: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        let parts = context.extensions.get::<http::request::Parts>().ok_or_else(|| ErrorData::invalid_request("unauthenticated", None))?;
        let session = session_of(parts)?;
        let tools = self.tool_router.list_all().into_iter().filter(|t| allowed(&session, &t.name)).collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let parts = context.extensions.get::<http::request::Parts>().ok_or_else(|| ErrorData::invalid_request("unauthenticated", None))?;
        if !allowed(&session_of(parts)?, &request.name) {
            return Err(ErrorData::invalid_request(format!("이 세션에서는 '{}' 도구를 쓸 수 없습니다.", request.name), None));
        }
        self.tool_router.call(ToolCallContext::new(self, request, context)).await
    }
}
