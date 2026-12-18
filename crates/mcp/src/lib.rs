//! Local MCP server: exposes the joined rooms to AI coding tools on this PC over streamable HTTP
//! at `http://127.0.0.1:<port>/mcp`.
//!
//! Auth (R22), checked on every HTTP request before rmcp sees it:
//! - user session: `Authorization: Bearer <local mcp token>` (see [`load_or_create_mcp_token`]);
//!   all 7 tools.
//! - runner session: `X-Agent-Session: runner:<task_id>:<run secret>`, where the secret came from
//!   [`RoomRegistry::register_runner_session`] and is still registered; only `get_thread`,
//!   `reply`, `wait_for_update`, `download_artifact`, and only for that task.
//! - anything else: `401`.

mod tools;

use member::RoomClient;
use proto::{RoomId, TaskId};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;

pub use tools::{McpServer, TOOLS_RUNNER, TOOLS_USER};

/// Which side of a task a runner session writes for (decides the `reply` message kind).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerSide {
    /// Pick from the task: claimer if one of this member's agents claimed it, else requester.
    Auto,
    /// The worker's AI: `reply` posts a `Question` from the claimer agent.
    Claimer,
    /// The requester's auto-answer AI (Task 11): `reply` posts an `Answer` with `answered_by: ai`.
    Requester,
}

/// Who is calling, derived per HTTP request by the auth middleware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    User,
    Runner { task_id: TaskId, side: RunnerSide },
}

#[derive(Clone)]
struct RoomEntry {
    name: String,
    client: RoomClient,
}

#[derive(Clone)]
struct RunnerReg {
    task_id: TaskId,
    side: RunnerSide,
}

/// The rooms this PC has joined plus the local MCP credentials. Shared by the MCP server and the
/// runner (which registers a secret per AI run).
pub struct RoomRegistry {
    user_token: String,
    rooms: RwLock<Vec<RoomEntry>>,
    runners: RwLock<HashMap<String, RunnerReg>>,
    default_agents: RwLock<HashMap<RoomId, proto::AgentId>>,
    download_dir: PathBuf,
}

impl RoomRegistry {
    /// `user_token` is the local MCP token user sessions must present. Downloads go to
    /// `~/AgentRoom/받은 파일/` unless [`Self::with_download_dir`] says otherwise.
    pub fn new(user_token: impl Into<String>) -> RoomRegistry {
        RoomRegistry {
            user_token: user_token.into(),
            rooms: RwLock::default(),
            runners: RwLock::default(),
            default_agents: RwLock::default(),
            download_dir: default_download_dir(),
        }
    }

    pub fn with_download_dir(mut self, dir: impl Into<PathBuf>) -> RoomRegistry {
        self.download_dir = dir.into();
        self
    }

    pub fn download_dir(&self) -> &Path {
        &self.download_dir
    }

    /// Adds (or replaces, by room id) a joined room under its display name.
    pub fn add_room(&self, name: impl Into<String>, client: RoomClient) {
        let mut rooms = self.rooms.write().unwrap();
        rooms.retain(|r| r.client.room_id() != client.room_id());
        rooms.push(RoomEntry { name: name.into(), client });
    }

    pub fn remove_room(&self, room_id: &RoomId) {
        self.rooms.write().unwrap().retain(|r| r.client.room_id() != room_id);
    }

    /// `(room id, name)` of every joined room, in the order they were added.
    pub fn list_rooms(&self) -> Vec<(RoomId, String)> {
        self.rooms.read().unwrap().iter().map(|r| (r.client.room_id().clone(), r.name.clone())).collect()
    }

    /// Finds a room by id first, then by name.
    pub fn room(&self, name_or_id: &str) -> Option<(String, RoomClient)> {
        let rooms = self.rooms.read().unwrap();
        rooms
            .iter()
            .find(|r| r.client.room_id().as_str() == name_or_id)
            .or_else(|| rooms.iter().find(|r| r.name == name_or_id))
            .map(|r| (r.name.clone(), r.client.clone()))
    }

    /// The agent `send_request` uses as requester in this room. Without one, the member's first
    /// registered agent is used.
    pub fn set_default_agent(&self, room_id: RoomId, agent: proto::AgentId) {
        self.default_agents.write().unwrap().insert(room_id, agent);
    }

    pub fn default_agent(&self, room_id: &RoomId) -> Option<proto::AgentId> {
        self.default_agents.read().unwrap().get(room_id).cloned()
    }

    /// Starts a runner session for one AI run on `task_id` and returns its secret. The AI's MCP
    /// config must send `X-Agent-Session: runner:<task_id>:<secret>` (see [`runner_session_header`]).
    pub fn register_runner_session(&self, task_id: &TaskId) -> String {
        self.register_runner_session_as(task_id, RunnerSide::Auto)
    }

    pub fn register_runner_session_as(&self, task_id: &TaskId, side: RunnerSide) -> String {
        let secret = random_hex();
        self.runners.write().unwrap().insert(secret.clone(), RunnerReg { task_id: task_id.clone(), side });
        secret
    }

    /// Ends a runner session; its header is refused with 401 from now on.
    pub fn unregister_runner_session(&self, secret: &str) {
        self.runners.write().unwrap().remove(secret);
    }

    /// Checks the request headers. `None` means 401.
    pub fn authenticate(&self, authorization: Option<&str>, agent_session: Option<&str>) -> Option<Session> {
        if let Some(s) = agent_session {
            let (task, secret) = s.strip_prefix("runner:")?.rsplit_once(':')?;
            let runners = self.runners.read().unwrap();
            let reg = runners.get(secret)?;
            return (reg.task_id.as_str() == task).then(|| Session::Runner { task_id: reg.task_id.clone(), side: reg.side });
        }
        let token = authorization?.strip_prefix("Bearer ")?;
        constant_time_eq(token.as_bytes(), self.user_token.as_bytes()).then_some(Session::User)
    }
}

/// Value of the `X-Agent-Session` header for a runner session.
pub fn runner_session_header(task_id: &TaskId, secret: &str) -> String {
    format!("runner:{task_id}:{secret}")
}

/// `~/AgentRoom/받은 파일`.
pub fn default_download_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    home.join("AgentRoom").join("받은 파일")
}

/// Reads `<home>/mcp-token`, creating it (random, mode 0600) if missing. `home` is the Agent
/// Room home (`member::agent_room_home`).
pub fn load_or_create_mcp_token(home: &Path) -> std::io::Result<String> {
    let path = home.join("mcp-token");
    match std::fs::read_to_string(&path) {
        Ok(s) if !s.trim().is_empty() => return Ok(s.trim().to_string()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::fs::create_dir_all(home)?;
    let token = random_hex();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    opts.open(&path)?.write_all(token.as_bytes())?;
    Ok(token)
}

fn random_hex() -> String {
    let mut b = [0u8; 32];
    rand::fill(&mut b[..]);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A running local MCP server.
pub struct McpHandle {
    pub addr: SocketAddr,
    cancel: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl McpHandle {
    /// `http://127.0.0.1:<port>/mcp`.
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    /// Stops accepting requests, ends open sessions and waits for the server to stop.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(t) = self.task.take() {
            let _ = t.await;
        }
    }
}

impl Drop for McpHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

async fn auth(
    axum::extract::State(reg): axum::extract::State<Arc<RoomRegistry>>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let session = {
        let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok());
        reg.authenticate(header("authorization"), header("x-agent-session"))
    };
    match session {
        Some(session) => {
            req.extensions_mut().insert(session);
            next.run(req).await
        }
        None => {
            use axum::response::IntoResponse;
            (http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({"error": "unauthorized"}))).into_response()
        }
    }
}

/// Serves the MCP endpoint on `127.0.0.1:<port>` (0 = any free port).
pub async fn serve_mcp(rooms: Arc<RoomRegistry>, port: u16) -> anyhow::Result<McpHandle> {
    let cancel = CancellationToken::new();
    let mut config = StreamableHttpServerConfig::default();
    config.cancellation_token = cancel.child_token();
    let factory_rooms = rooms.clone();
    let service = StreamableHttpService::new(move || Ok(McpServer::new(factory_rooms.clone())), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(axum::middleware::from_fn_with_state(rooms, auth));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let stop = cancel.clone();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).with_graceful_shutdown(async move { stop.cancelled().await }).await;
    });
    Ok(McpHandle { addr, cancel, task: Some(task) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_token_is_created_once_with_private_mode() {
        let home = tempfile::tempdir().unwrap();
        let t1 = load_or_create_mcp_token(home.path()).unwrap();
        assert_eq!(t1.len(), 64);
        assert_eq!(load_or_create_mcp_token(home.path()).unwrap(), t1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(home.path().join("mcp-token")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn authenticate_sessions() {
        let reg = RoomRegistry::new("tok");
        assert_eq!(reg.authenticate(Some("Bearer tok"), None), Some(Session::User));
        assert_eq!(reg.authenticate(Some("Bearer nope"), None), None);
        assert_eq!(reg.authenticate(Some("tok"), None), None);
        assert_eq!(reg.authenticate(None, None), None);
        let t = TaskId("T1".into());
        let s = reg.register_runner_session_as(&t, RunnerSide::Requester);
        let hdr = runner_session_header(&t, &s);
        assert_eq!(reg.authenticate(None, Some(&hdr)), Some(Session::Runner { task_id: t.clone(), side: RunnerSide::Requester }));
        // A runner header never falls back to the user token.
        assert_eq!(reg.authenticate(Some("Bearer tok"), Some("runner:T1:bad")), None);
        assert_eq!(reg.authenticate(None, Some(&format!("runner:T2:{s}"))), None);
        reg.unregister_runner_session(&s);
        assert_eq!(reg.authenticate(None, Some(&hdr)), None);
    }
}
