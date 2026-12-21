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
    /// `download_dir`: where this run's `download_artifact` saves (`<run workdir>/agent-room-in`);
    /// `None` → the registry's download folder.
    Runner { task_id: TaskId, side: RunnerSide, download_dir: Option<PathBuf> },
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
    download_dir: Option<PathBuf>,
}

/// The rooms this PC has joined plus the local MCP credentials. Shared by the MCP server and the
/// runner (which registers a secret per AI run).
pub struct RoomRegistry {
    user_token: String,
    rooms: RwLock<Vec<RoomEntry>>,
    runners: RwLock<HashMap<String, RunnerReg>>,
    default_agents: RwLock<HashMap<RoomId, proto::AgentId>>,
    download_dir: PathBuf,
    agent_room_home: PathBuf,
    user_home: PathBuf,
    access_rules: Vec<proto::ScopeRule>,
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
            agent_room_home: member::agent_room_home(None),
            user_home: user_home_dir(),
            access_rules: vec![],
        }
    }

    /// Agent Room home; `send_request` never uploads files from inside it. Default:
    /// `member::agent_room_home(None)`.
    pub fn with_agent_room_home(mut self, dir: impl Into<PathBuf>) -> RoomRegistry {
        self.agent_room_home = dir.into();
        self
    }

    /// The user's home (`~`): attachments under it may not sit in a hidden folder. Default `$HOME`.
    pub fn with_user_home(mut self, dir: impl Into<PathBuf>) -> RoomRegistry {
        self.user_home = dir.into();
        self
    }

    /// Member `[access] allow` rules. When any folder rule is present, attachments must be inside
    /// one of those folders (repo rules are ignored here).
    pub fn with_access_rules(mut self, rules: Vec<proto::ScopeRule>) -> RoomRegistry {
        self.access_rules = rules;
        self
    }

    /// Checks a local file named in `send_request` attachments (see [`check_attachment`]).
    pub fn check_attachment(&self, path: &str) -> Result<PathBuf, String> {
        check_attachment(path, &self.agent_room_home, &self.user_home, &self.access_rules)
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
        self.register_runner_session_in(task_id, side, None)
    }

    /// Like [`Self::register_runner_session_as`], with this run's download folder: its
    /// `download_artifact` saves there (the run's `<workdir>/agent-room-in`, so the AI can read
    /// what it downloaded without leaving its workdir). The caller creates the folder.
    pub fn register_runner_session_in(&self, task_id: &TaskId, side: RunnerSide, download_dir: Option<PathBuf>) -> String {
        let secret = random_hex();
        self.runners.write().unwrap().insert(secret.clone(), RunnerReg { task_id: task_id.clone(), side, download_dir });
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
            return (reg.task_id.as_str() == task).then(|| Session::Runner { task_id: reg.task_id.clone(), side: reg.side, download_dir: reg.download_dir.clone() });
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
    user_home_dir().join("AgentRoom").join("받은 파일")
}

fn user_home_dir() -> PathBuf {
    proto::user_home()
}

fn canonical_or_same(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Validates a local file a user session wants to upload with `send_request` and returns its
/// canonical path. `path` must start with `/` or `~/` (on Windows also `C:\`, `\\server` or `~\`).
/// Refused (Korean error):
/// - a symlink (checked on the given path), or anything that is not a regular file;
/// - anything inside the Agent Room home (`agent_room_home`, canonicalized);
/// - anything below `user_home` with a hidden component (`.ssh`, `.aws`, `.config`, ...);
/// - when `folders` holds folder rules (repo rules are ignored): anything outside all of them;
/// - when it holds none: personal folders, files directly in the home folder, `/Users/Shared` and
///   `/Volumes`; on Windows also cloud sync folders (`OneDrive - …`, Dropbox, ...), other drives
///   than the profile's and `C:\Users\Public`;
/// - on Windows, a network path (`\\server\share`) unless a folder rule names that network folder.
pub fn check_attachment(path: &str, agent_room_home: &Path, user_home: &Path, folders: &[proto::ScopeRule]) -> Result<PathBuf, String> {
    let given = if path == "~" {
        user_home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/").or(if cfg!(windows) { path.strip_prefix("~\\") } else { None }) {
        user_home.join(rest)
    } else if path.starts_with('/') || (cfg!(windows) && Path::new(path).is_absolute()) {
        PathBuf::from(path)
    } else if cfg!(windows) {
        return Err(format!("첨부 파일 '{path}' 는 C:\\ 나 ~/ 로 시작하는 절대 경로여야 합니다."));
    } else {
        return Err(format!("첨부 파일 '{path}' 는 / 나 ~/ 로 시작하는 절대 경로여야 합니다."));
    };
    let not_file = || format!("첨부 파일 '{path}' 을 찾을 수 없거나 일반 파일이 아닙니다.");
    let meta = std::fs::symlink_metadata(&given).map_err(|_| not_file())?;
    if meta.file_type().is_symlink() {
        return Err(format!("첨부 파일 '{path}' 은 심볼릭 링크라서 보낼 수 없습니다. 실제 파일 경로를 적어 주세요."));
    }
    let canonical = given.canonicalize().map_err(|_| not_file())?;
    if !std::fs::metadata(&canonical).map(|m| m.is_file()).unwrap_or(false) {
        return Err(not_file());
    }
    let refused = || format!("첨부 파일 '{path}' 은 보낼 수 없는 위치에 있습니다 (Agent Room 저장 폴더, 홈의 숨김 폴더, 내 작업 범위 밖).");
    if canonical.starts_with(canonical_or_same(agent_room_home)) || canonical.starts_with(agent_room_home) {
        return Err(refused());
    }
    let home = canonical_or_same(user_home);
    // The first folder below the home, if the file is in the home.
    let top = canonical.strip_prefix(&home).ok().map(|rest| {
        // Windows keeps app data (browsers, messengers, mail) in `~/AppData`, not in dot folders.
        let hidden = rest.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        let top = rest.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        (hidden, top)
    });
    if let Some((hidden, top)) = &top {
        if *hidden || (cfg!(windows) && top.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("AppData"))) {
            return Err(refused());
        }
    }
    let folders: Vec<PathBuf> = folders
        .iter()
        .filter_map(|r| match r {
            proto::ScopeRule::Folder(f) => Some(match f.strip_prefix('~') {
                Some(rest) => user_home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(f),
            }),
            proto::ScopeRule::Repo(_) => None,
        })
        .collect();
    #[cfg(windows)]
    if is_network_path(&canonical) && !folders.iter().map(|d| canonical_or_same(d)).any(|d| is_network_path(&d) && canonical.starts_with(&d)) {
        return Err(format!("첨부 파일 '{path}' 은 네트워크 폴더에 있어 보낼 수 없습니다. 보내려면 runner.toml 의 [access] allow 에 그 네트워크 폴더를 적어 주세요."));
    }
    if !folders.is_empty() && !folders.iter().any(|dir| canonical.starts_with(canonical_or_same(dir))) {
        return Err(refused());
    }
    // Without `[access]` folders nobody chose what may leave: personal folders, loose files in the
    // home folder itself (keys, screenshots), shared folders and external disks stay on the PC.
    let loose_in_home = canonical.parent() == Some(home.as_path());
    let shared = ["/Users/Shared", "/Volumes"].iter().any(|d| canonical.starts_with(d));
    let personal = top.as_ref().and_then(|(_, t)| t.as_deref()).is_some_and(|t| {
        // On Windows the macOS names count too (a `Library` folder copied from a Mac).
        proto::PERSONAL_FOLDERS.contains(&t) || (cfg!(windows) && is_windows_personal_folder(t))
    });
    if folders.is_empty() && (loose_in_home || shared || personal || windows_off_profile(&canonical, &home)) {
        return Err(format!(
            "첨부 파일 '{path}' 은 개인 폴더(데스크톱, 문서, 다운로드, 사진, 동영상, 음악, Library, OneDrive 같은 동기화 폴더, 홈 폴더 바로 아래, 공유 폴더, 외장 디스크, 다른 드라이브)에 있어 보낼 수 없습니다. 프로젝트 폴더로 옮기거나 runner.toml 의 [access] allow 에 그 폴더를 적어 주세요."
        ));
    }
    Ok(canonical)
}

/// Whether a folder directly in a Windows profile holds personal or synced files: the library
/// folders and the cloud sync folders (`OneDrive`, `OneDrive - Contoso`, Dropbox, ...). Any case.
fn is_windows_personal_folder(name: &str) -> bool {
    const NAMES: [&str; 16] = [
        "desktop", "documents", "downloads", "pictures", "music", "videos", "favorites", "contacts", "links", "saved games", "searches", "3d objects", "dropbox",
        "google drive", "icloud drive", "iclouddrive",
    ];
    let n = name.to_lowercase();
    n.starts_with("onedrive") || NAMES.contains(&n.as_str())
}

/// Windows only: a path with no drive letter (`\\server\share`, `\\?\UNC\…`, `\\.\device`).
#[cfg(windows)]
fn is_network_path(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    !matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

/// Windows only: not on the profile's drive (USB sticks, mapped and network drives), or in the
/// shared `C:\Users\Public`. `home` is canonical.
fn windows_off_profile(canonical: &Path, home: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let drive = |p: &Path| match p.components().next() {
            Some(Component::Prefix(x)) => match x.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        };
        let public = home.parent().map(|users| users.join("Public"));
        drive(canonical).is_none() || drive(canonical) != drive(home) || public.is_some_and(|p| canonical.starts_with(p))
    }
    #[cfg(not(windows))]
    {
        let _ = (canonical, home);
        false
    }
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
    fn windows_personal_folder_names() {
        for yes in ["OneDrive", "onedrive", "OneDrive - Contoso", "OneDrive - 회사", "Videos", "Saved Games", "3D Objects", "Dropbox", "Google Drive", "iCloudDrive", "iCloud Drive", "Desktop", "documents", "Favorites", "Contacts", "Links", "Searches"] {
            assert!(is_windows_personal_folder(yes), "{yes}");
        }
        for no in ["dev", "source", "repos", "projects", "AgentRoom", "Drive", "MyDocuments2"] {
            assert!(!is_windows_personal_folder(no), "{no}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_network_and_other_drives() {
        let home = Path::new(r"\\?\C:\Users\kim");
        assert!(is_network_path(Path::new(r"\\?\UNC\server\share\a.txt")));
        assert!(is_network_path(Path::new(r"\\server\share\a.txt")));
        assert!(is_network_path(Path::new(r"\\.\COM1")));
        assert!(!is_network_path(Path::new(r"\\?\C:\dev\a.txt")));
        assert!(!is_network_path(Path::new(r"D:\a.txt")));
        assert!(windows_off_profile(Path::new(r"\\?\D:\work\a.txt"), home));
        assert!(windows_off_profile(Path::new(r"\\?\C:\Users\Public\a.txt"), home));
        assert!(windows_off_profile(Path::new(r"\\?\UNC\server\share\a.txt"), home));
        assert!(!windows_off_profile(Path::new(r"\\?\c:\dev\a.txt"), home));
        assert!(!windows_off_profile(Path::new(r"\\?\C:\Users\kim\dev\a.txt"), home));
    }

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

    /// `home/` (user home) holding `ar/` (agent-room home), `.ssh/id`, `docs/a.txt`, `work/b.txt`,
    /// a symlink `docs/link -> .ssh/id`, and `outside/c.txt` next to home.
    #[cfg(unix)]
    fn attach_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let home = root.join("home");
        let ar = home.join("ar");
        for d in [ar.clone(), home.join(".ssh"), home.join("docs"), home.join("work"), root.join("outside")] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in [ar.join("mcp-token"), home.join(".ssh/id"), home.join("docs/a.txt"), home.join("work/b.txt"), root.join("outside/c.txt")] {
            std::fs::write(f, "x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(home.join(".ssh/id"), home.join("docs/link")).unwrap();
        (t, home, ar)
    }

    // Absolute paths here start with `/`.
    #[cfg(unix)]
    #[test]
    fn attachment_accepts_plain_files() {
        let (_t, home, ar) = attach_fixture();
        let p = home.join("docs/a.txt");
        assert_eq!(check_attachment(p.to_str().unwrap(), &ar, &home, &[]).unwrap(), p);
        assert_eq!(check_attachment("~/docs/a.txt", &ar, &home, &[]).unwrap(), p);
        let rules = [proto::ScopeRule::Folder("~/docs".into()), proto::ScopeRule::Repo("github.com/o/*".into())];
        assert_eq!(check_attachment("~/docs/a.txt", &ar, &home, &rules).unwrap(), p);
    }

    // Absolute paths here start with `/`.
    #[cfg(unix)]
    #[test]
    fn attachment_refusals() {
        let (_t, home, ar) = attach_fixture();
        let s = |p: &Path| p.to_str().unwrap().to_string();
        // Inside the agent-room home.
        assert!(check_attachment(&s(&ar.join("mcp-token")), &ar, &home, &[]).is_err());
        // Hidden folder under the user home (also through `..`).
        assert!(check_attachment("~/.ssh/id", &ar, &home, &[]).is_err());
        assert!(check_attachment(&format!("{}/docs/../.ssh/id", home.display()), &ar, &home, &[]).is_err());
        // A symlink, even to an allowed place.
        #[cfg(unix)]
        assert!(check_attachment("~/docs/link", &ar, &home, &[]).unwrap_err().contains("심볼릭"));
        // Directories and missing files.
        assert!(check_attachment("~/docs", &ar, &home, &[]).is_err());
        assert!(check_attachment("~/docs/none.txt", &ar, &home, &[]).is_err());
        assert!(check_attachment("~", &ar, &home, &[]).is_err());
        // Outside every [access] folder rule.
        let rules = [proto::ScopeRule::Folder("~/docs".into())];
        assert!(check_attachment("~/work/b.txt", &ar, &home, &rules).is_err());
        let outside = home.parent().unwrap().join("outside/c.txt");
        assert!(check_attachment(&s(&outside), &ar, &home, &rules).is_err());
        // Without folder rules a file outside the home is fine.
        assert!(check_attachment(&s(&outside), &ar, &home, &[]).is_ok());
        // Only repo rules: no folder limit.
        assert!(check_attachment("~/work/b.txt", &ar, &home, &[proto::ScopeRule::Repo("github.com/o/r".into())]).is_ok());
        // Not a path at all.
        assert!(check_attachment("~other/x", &ar, &home, &[]).is_err());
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
        assert_eq!(reg.authenticate(None, Some(&hdr)), Some(Session::Runner { task_id: t.clone(), side: RunnerSide::Requester, download_dir: None }));
        let s2 = reg.register_runner_session_in(&t, RunnerSide::Claimer, Some("/w/agent-room-in".into()));
        assert_eq!(
            reg.authenticate(None, Some(&runner_session_header(&t, &s2))),
            Some(Session::Runner { task_id: t.clone(), side: RunnerSide::Claimer, download_dir: Some("/w/agent-room-in".into()) })
        );
        // A runner header never falls back to the user token.
        assert_eq!(reg.authenticate(Some("Bearer tok"), Some("runner:T1:bad")), None);
        assert_eq!(reg.authenticate(None, Some(&format!("runner:T2:{s}"))), None);
        reg.unregister_runner_session(&s);
        assert_eq!(reg.authenticate(None, Some(&hdr)), None);
    }
}
