//! Shared wire types for Agent Room. Wire JSON uses snake_case; timestamps are unix ms.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoError {
    BadPrefix,
    BadEncoding,
    BadJson,
}

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ProtoError::BadPrefix => "invite code must start with ar1_",
            ProtoError::BadEncoding => "invite code is not valid base64url",
            ProtoError::BadJson => "invite code payload is not valid",
        })
    }
}

impl std::error::Error for ProtoError {}

macro_rules! id_type {
    ($($name:ident),*) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Fresh ULID-backed id.
            pub fn new() -> Self {
                Self(ulid::Ulid::new().to_string())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self(s)
            }
        }
    )*};
}

id_type!(RoomId, MemberId, AgentId, TaskId, MessageId, ArtifactId, WorkspaceId);

/// The user's home folder (`~`): `HOME`, else `USERPROFILE` (Windows), else `/` (which `serve`
/// refuses). A value that is not an absolute path is skipped (Git Bash may pass `/c/Users/x`).
pub fn user_home() -> PathBuf {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

/// [`user_home`] for the given `HOME` and `USERPROFILE` values.
pub fn home_from(home: Option<std::ffi::OsString>, userprofile: Option<std::ffi::OsString>) -> PathBuf {
    [home, userprofile].into_iter().flatten().map(PathBuf::from).find(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from("/"))
}

/// Whether an id is safe to use in file paths and git branch names: 1–64 characters of
/// `[0-9A-Za-z_-]`. Host ids are ULIDs; anything else from the wire is refused by clients.
pub fn is_safe_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Autonomy level: A = open PR, B = merge, C = deploy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Autonomy {
    A,
    B,
    C,
}

/// min(owner repo setting, host room max, requester ask); no ask means no extra limit.
pub fn effective_autonomy(owner: Autonomy, room_max: Autonomy, requested: Option<Autonomy>) -> Autonomy {
    let base = owner.min(room_max);
    requested.map_or(base, |r| base.min(r))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Agent(AgentId),
    Capability(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Claimed,
    Done,
    Failed,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MsgKind {
    Request,
    Question,
    Answer,
    Result,
    Failure,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Online,
    Busy,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    /// The requesting agent; must belong to the caller's member.
    pub from_agent: AgentId,
    pub target: Target,
    pub kind: String,
    pub body: String,
    pub autonomy: Option<Autonomy>,
    pub attachments: Vec<ArtifactId>,
}

/// A task as the host reports it (`GET /v1/tasks/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskView {
    pub id: TaskId,
    pub room_id: RoomId,
    pub from_agent: AgentId,
    pub target: Target,
    pub kind: String,
    pub body: String,
    pub autonomy: Autonomy,
    pub attachments: Vec<ArtifactId>,
    pub state: TaskState,
    pub claimed_by: Option<AgentId>,
    /// Final text given when the task finished (`Done` or `Failed`).
    pub result: Option<String>,
    /// Unix milliseconds.
    pub created_at: i64,
    /// Set when this task is an item of a shared workspace. Absent in JSON from older hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
}

/// A file uploaded for a task (`GET /v1/tasks/{id}/artifacts`), oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactInfo {
    pub id: ArtifactId,
    /// Sanitized display name the uploader gave.
    pub name: String,
    pub size: u64,
    pub uploaded_by: MemberId,
    /// Unix milliseconds.
    pub created_at: i64,
}

/// Body of `POST /v1/tasks/{id}/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimRequest {
    pub agent_id: AgentId,
}

/// Response of `POST /v1/tasks/{id}/claim`. `lease_id` fences later heartbeat/finish calls: a
/// stale lease (the task was requeued and claimed again) gets `409 {"error":"stale_lease"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimResponse {
    pub task_id: TaskId,
    pub lease_id: String,
    pub lease_ms: i64,
}

/// Body of `POST /v1/tasks/{id}/heartbeat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeartbeatRequest {
    pub lease_id: String,
}

/// Body of `POST /v1/tasks/{id}/finish`; `state` must be `Done` or `Failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishRequest {
    pub state: TaskState,
    pub body: String,
    pub lease_id: String,
}

/// Who wrote an answer: the requester's AI runner or a human.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnsweredBy {
    Ai,
    Human,
}

/// Body of `POST /v1/tasks/{id}/messages`. `from` must be one of the caller's agents and be the
/// task's requester or its claimer. `kind` may not be `system`, `result` or `failure` (host-owned).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMessage {
    pub from: AgentId,
    pub kind: MsgKind,
    pub body: String,
    #[serde(default)]
    pub needs_human: bool,
    #[serde(default)]
    pub answered_by: Option<AnsweredBy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorklogKind {
    Read,
    Edit,
    Command,
    Note,
    Usage,
    /// What the claimer's AI changed in a code task: files with line counts, commits and the id
    /// of the full-diff artifact (spec §12.4.1). Serialized as `"changes"`.
    Changes,
    /// A kind added by a newer version that this build does not know (read side only; it
    /// serializes as `"unknown"`).
    #[serde(other)]
    Unknown,
}

/// One line of what the claimer's AI did (spec §12.4). `POST /v1/tasks/{id}/worklog` takes a JSON
/// array of these; `GET` returns them all in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorklogEntry {
    /// Unix milliseconds.
    pub at: i64,
    pub kind: WorklogKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub task_id: TaskId,
    pub from: AgentId,
    pub kind: MsgKind,
    pub body: String,
    pub needs_human: bool,
    #[serde(default)]
    pub answered_by: Option<AnsweredBy>,
    /// Unix milliseconds.
    pub at: i64,
}

/// One thing an agent can do ("할 줄 아는 일"), tied to a working folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityInfo {
    pub name: String,
    /// "code" or "lending".
    pub kind: String,
    /// Canonical absolute path on the member's PC.
    pub workdir: String,
    /// Normalized remote (`host/owner/repo`) of the workdir, if it has one.
    pub repo: Option<String>,
    /// The member's home directory, so the host can expand `~` in room rules.
    pub home: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub id: AgentId,
    pub member_id: MemberId,
    /// Name the member joined with (shown to tell same-named agents apart). Empty from older hosts.
    #[serde(default)]
    pub member_name: String,
    pub name: String,
    pub runtime: String,
    pub capabilities: Vec<CapabilityInfo>,
    pub status: AgentStatus,
}

/// Body element of `PUT /v1/agents`: an agent as the member describes it (no id, no status).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRegistration {
    pub name: String,
    pub runtime: String,
    pub capabilities: Vec<CapabilityInfo>,
}

/// A capability the host refused to register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedCapability {
    /// Agent name.
    pub agent: String,
    pub capability: String,
    /// Short code, e.g. `out_of_room_scope`.
    pub reason: String,
}

/// Response of `PUT /v1/agents`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RegisterAgentsResponse {
    pub rejected: Vec<RejectedCapability>,
}

/// A work-scope rule (spec §12.5): a repository pattern or a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeRule {
    /// `host/owner/repo`; `*` stands for exactly one path segment.
    Repo(String),
    /// An absolute path or `~/...`; covers the folder and everything below it.
    Folder(String),
}

impl ScopeRule {
    /// Folder if it starts with `/` or `~`; repo if it looks like `host.tld/owner/...`; otherwise `None`.
    pub fn parse(s: &str) -> Option<ScopeRule> {
        let s = s.trim();
        if s.starts_with('/') || s == "~" || s.starts_with("~/") || is_drive_path(s) {
            return Some(ScopeRule::Folder(s.to_string()));
        }
        let mut segs = s.split('/');
        let host = segs.next()?;
        let rest: Vec<&str> = segs.collect();
        if host.contains('.') && !host.contains('*') && !rest.is_empty() && rest.iter().all(|p| !p.is_empty()) {
            return Some(ScopeRule::Repo(s.to_string()));
        }
        None
    }
}

/// Home folders (relative to `~`) that hold the PC owner's personal files and app data (spec
/// §12.6): personal documents and media, and `Library` (messengers, mail, browsers, keychain,
/// photos, contacts, calendars, iCloud Drive). Nothing in them leaves the PC through a request.
pub const PERSONAL_FOLDERS: [&str; 7] = ["Desktop", "Documents", "Downloads", "Pictures", "Movies", "Music", "Library"];

/// Turns an https/ssh git remote into `host/owner/repo` (no `.git`, no credentials).
pub fn normalize_remote(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        // Drop an explicit port.
        (host.split(':').next()?, path)
    } else {
        // scp-like: git@host:owner/repo.git
        let (authority, path) = url.split_once(':')?;
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() || path.split('/').any(str::is_empty) {
        return None;
    }
    Some(format!("{host}/{path}"))
}

/// A Windows drive path (`C:\\dev`, `C:/dev`). Only ever matches on Windows: elsewhere it is not an
/// absolute path, so [`scope_allows`] never lets it cover anything.
fn is_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// Lexical component list of an absolute path; `None` if relative or containing `..`. A path that
/// starts at a root (`/work`) counts as absolute on Windows too: a Windows host checks the macOS
/// members' working folders against the room's rules.
fn abs_components(p: &Path) -> Option<Vec<Component<'_>>> {
    if !(p.is_absolute() || p.has_root()) {
        return None;
    }
    let comps: Vec<_> = p.components().filter(|c| !matches!(c, Component::CurDir)).collect();
    if comps.iter().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    Some(comps)
}

fn expand_home(rule: &str, home: &Path) -> PathBuf {
    if rule == "~" {
        home.to_path_buf()
    } else if let Some(rest) = rule.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(rule)
    }
}

fn repo_matches(pattern: &str, repo: &str) -> bool {
    let norm = normalize_remote(repo).unwrap_or_else(|| repo.trim().trim_matches('/').to_string());
    let (p, r): (Vec<_>, Vec<_>) = (pattern.split('/').collect(), norm.split('/').collect());
    p.len() == r.len() && p.iter().zip(&r).all(|(a, b)| *a == "*" || a.eq_ignore_ascii_case(b))
}

/// Whether a capability's working folder / remote passes a rule list. Purely lexical: no filesystem
/// access, so `workdir` must already be canonical. An empty list allows everything.
pub fn scope_allows(rules: &[ScopeRule], workdir: &Path, repo: Option<&str>, home: &Path) -> bool {
    if rules.is_empty() {
        return true;
    }
    rules.iter().any(|rule| match rule {
        ScopeRule::Repo(pattern) => repo.is_some_and(|r| repo_matches(pattern, r)),
        ScopeRule::Folder(f) => {
            let folder = expand_home(f, home);
            match (abs_components(workdir), abs_components(&folder)) {
                (Some(w), Some(f)) => w.len() >= f.len() && w[..f.len()] == f[..],
                _ => false,
            }
        }
    })
}

/// Events pushed to members over the WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    TaskAvailable { task_id: TaskId },
    NewMessage(Message),
    TaskStateChanged { task_id: TaskId, state: TaskState },
    MemberPending { member_id: MemberId, name: String },
    ThreadPaused { task_id: TaskId },
    /// Room scope rules changed; members should refresh their registered capabilities.
    ScopeChanged,
    /// A shared workspace changed. Sent to its participants only.
    WorkspaceChanged { workspace_id: WorkspaceId, seq: u64 },
}

/// `POST /v1/workspaces`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewWorkspace {
    pub agent_id: AgentId,
    pub capability: String,
    pub title: String,
    pub members: Vec<MemberId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceState {
    Open,
    Finishing,
    Finished,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspacePhase {
    Idle,
    Queued,
    Running,
    WaitingAnswer,
    Finishing,
    Finished,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole {
    Owner,
    Participant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMember {
    pub member_id: MemberId,
    pub name: String,
    pub role: WorkspaceRole,
    pub online: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceItem {
    pub id: TaskId,
    pub requested_by: MemberId,
    pub body: String,
    pub state: ItemState,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// Result sentence of a finished item (Done, Failed), secrets redacted.
    pub result: Option<String>,
    /// The commit after this item finished (Done only).
    pub commit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WsMsgKind {
    Chat,
    Request,
    Question,
    Answer,
    Result,
    Failure,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMessage {
    pub id: MessageId,
    pub kind: WsMsgKind,
    pub by_member: Option<MemberId>,
    pub item_id: Option<TaskId>,
    pub reply_to: Option<MessageId>,
    pub body: String,
    /// Meaningful for `question` only.
    pub answered: bool,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileChange {
    /// Value that went through `changes::escape_path`.
    pub path: String,
    /// added | modified | deleted | renamed
    pub status: String,
    /// `None` for binary files.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCommit {
    pub sha: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChanges {
    pub head: String,
    /// Up to 50.
    pub files: Vec<WorkspaceFileChange>,
    pub files_omitted: u32,
    pub total_added: u64,
    pub total_removed: u64,
    /// Up to 20.
    pub commits: Vec<WorkspaceCommit>,
    pub patch_artifact_id: Option<ArtifactId>,
    pub patch_truncated: bool,
    /// Why the upload failed.
    pub patch_error: Option<String>,
    /// The item after which this report was made.
    pub after_item: TaskId,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub id: WorkspaceId,
    pub room_id: RoomId,
    pub seq: u64,
    pub title: String,
    pub state: WorkspaceState,
    pub phase: WorkspacePhase,
    pub owner: WorkspaceMember,
    pub agent_id: AgentId,
    pub agent_name: String,
    pub capability: String,
    pub repo: Option<String>,
    pub folder_name: String,
    pub branch: String,
    pub base_commit: Option<String>,
    /// Owner included, remaining participants only, in join order.
    pub members: Vec<WorkspaceMember>,
    pub current: Option<WorkspaceItem>,
    /// The current item's thread reached its message cap and waits for the workspace owner's
    /// `POST /v1/workspaces/{id}/resume` (absent from older hosts: `false`).
    #[serde(default)]
    pub paused: bool,
    pub queue: Vec<WorkspaceItem>,
    /// Last 50, oldest first.
    pub history: Vec<WorkspaceItem>,
    /// The current item's log, or the last finished item's when there is none.
    pub worklog: Vec<WorklogEntry>,
    pub worklog_item: Option<TaskId>,
    pub worklog_truncated: bool,
    /// Last 300.
    pub conversation: Vec<WorkspaceMessage>,
    pub conversation_truncated: bool,
    pub changes: Option<WorkspaceChanges>,
    pub pr_url: Option<String>,
    pub end_note: Option<String>,
    pub created_at: i64,
    pub ended_at: Option<i64>,
}

/// One line of `GET /v1/workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    pub id: WorkspaceId,
    pub title: String,
    pub owner_name: String,
    pub phase: WorkspacePhase,
    pub seq: u64,
    pub member_count: u32,
    pub queue_len: u32,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRequest {
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePost {
    pub body: String,
    #[serde(default)]
    pub reply_to: Option<MessageId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceStop {
    pub item_id: TaskId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInvite {
    pub members: Vec<MemberId>,
}

/// `PUT /v1/workspaces/{id}/changes`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChangesReport {
    pub changes: WorkspaceChanges,
}

/// `POST /v1/workspaces/{id}/base`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBase {
    pub base_commit: String,
}

/// `POST /v1/workspaces/{id}/finished`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFinished {
    pub pr_url: Option<String>,
    pub error: Option<String>,
}

mod hex32 {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(64);
        for b in v {
            out.push_str(&format!("{b:02x}"));
        }
        s.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        if s.len() != 64 || !s.is_ascii() {
            return Err(D::Error::custom("fingerprint must be 64 hex chars"));
        }
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(D::Error::custom)?;
        }
        Ok(out)
    }
}

const INVITE_PREFIX: &str = "ar1_";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub addr: IpAddr,
    pub port: u16,
    pub secret: String,
    /// SHA-256 of the host certificate; serialized as lowercase hex.
    #[serde(with = "hex32")]
    pub fingerprint: [u8; 32],
    pub room_name: String,
}

impl Invite {
    /// `ar1_` + base64url (no padding) of the JSON form.
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("invite serializes");
        format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(s: &str) -> Result<Invite, ProtoError> {
        let rest = s.trim().strip_prefix(INVITE_PREFIX).ok_or(ProtoError::BadPrefix)?;
        let bytes = URL_SAFE_NO_PAD.decode(rest).map_err(|_| ProtoError::BadEncoding)?;
        serde_json::from_slice(&bytes).map_err(|_| ProtoError::BadJson)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    #[test]
    fn home_falls_back_to_userprofile() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        let abs = std::env::temp_dir();
        assert_eq!(home_from(Some(abs.clone().into()), os("relative")), abs);
        assert_eq!(home_from(None, Some(abs.clone().into())), abs);
        assert_eq!(home_from(os("relative/home"), Some(abs.clone().into())), abs);
        assert_eq!(home_from(None, None), PathBuf::from("/"));
        assert_eq!(home_from(os(""), os("")), PathBuf::from("/"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_home_is_the_profile_folder() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(home_from(None, os(r"C:\Users\kim")), PathBuf::from(r"C:\Users\kim"));
        assert_eq!(home_from(os("/c/Users/kim"), os(r"C:\Users\kim")), PathBuf::from(r"C:\Users\kim"));
    }

    #[test]
    fn worklog_kind_unknown_to_this_build_still_deserializes() {
        let e: WorklogEntry = serde_json::from_str(r#"{"at":1,"kind":"screenshot","text":"x"}"#).unwrap();
        assert_eq!(e.kind, WorklogKind::Unknown);
        let e: WorklogEntry = serde_json::from_str(r#"{"at":1,"kind":"changes","text":"x"}"#).unwrap();
        assert_eq!(e.kind, WorklogKind::Changes);
        assert_eq!(serde_json::to_value(WorklogKind::Changes).unwrap(), "changes");
    }

    fn sample() -> Invite {
        Invite {
            addr: "192.168.0.7".parse::<IpAddr>().unwrap(),
            port: 7878,
            secret: "s3cret".into(),
            fingerprint: [0xab; 32],
            room_name: "개발팀".into(),
        }
    }

    #[test]
    fn invite_roundtrip() {
        let inv = sample();
        let s = inv.encode();
        assert!(s.starts_with("ar1_"));
        assert_eq!(Invite::decode(&s).unwrap(), inv);
    }

    #[test]
    fn invite_rejects_garbage() {
        assert_eq!(Invite::decode("ar1_!!!"), Err(ProtoError::BadEncoding));
        assert_eq!(Invite::decode("xyz"), Err(ProtoError::BadPrefix));
    }

    // `/x` has a root on every OS: a Windows host checks macOS members' folders the same way.
    #[test]
    fn scope_rule_parse_and_match() {
        let home = Path::new("/Users/me");
        assert_eq!(ScopeRule::parse("github.com/exampleco/*"), Some(ScopeRule::Repo("github.com/exampleco/*".into())));
        assert_eq!(ScopeRule::parse("bitbucket.org/a/b"), Some(ScopeRule::Repo("bitbucket.org/a/b".into())));
        assert_eq!(ScopeRule::parse("~/dev"), Some(ScopeRule::Folder("~/dev".into())));
        assert_eq!(ScopeRule::parse("/a/b"), Some(ScopeRule::Folder("/a/b".into())));
        assert_eq!(ScopeRule::parse("hello"), None);
        assert_eq!(ScopeRule::parse("a/b"), None);
        assert_eq!(ScopeRule::parse(r"C:\dev"), Some(ScopeRule::Folder(r"C:\dev".into())));
        assert_eq!(ScopeRule::parse("d:/work"), Some(ScopeRule::Folder("d:/work".into())));
        assert_eq!(ScopeRule::parse("C:dev"), None);
        let drive = [ScopeRule::Folder(r"C:\dev".into())];
        // A drive rule covers a drive path on Windows only; elsewhere it is a relative path.
        assert_eq!(scope_allows(&drive, Path::new(r"C:\dev\web"), None, home), cfg!(windows));
        assert!(!scope_allows(&drive, Path::new("/dev/web"), None, home));

        assert_eq!(normalize_remote("https://github.com/exampleco/web.git").as_deref(), Some("github.com/exampleco/web"));
        assert_eq!(normalize_remote("git@github.com:exampleco/web.git").as_deref(), Some("github.com/exampleco/web"));
        assert_eq!(normalize_remote("ssh://git@bitbucket.org:22/a/b").as_deref(), Some("bitbucket.org/a/b"));
        assert_eq!(normalize_remote("https://user:pw@github.com/o/r/").as_deref(), Some("github.com/o/r"));
        assert_eq!(normalize_remote("nonsense"), None);

        // Empty list allows everything.
        assert!(scope_allows(&[], Path::new("/x"), None, home));
        // Repo glob: `*` is exactly one segment, case-insensitive.
        let repo = [ScopeRule::Repo("github.com/exampleco/*".into())];
        assert!(scope_allows(&repo, Path::new("/x"), Some("github.com/Exampleco/web"), home));
        assert!(scope_allows(&repo, Path::new("/x"), Some("git@github.com:exampleco/web.git"), home));
        assert!(!scope_allows(&repo, Path::new("/x"), Some("github.com/exampleco/web/extra"), home));
        assert!(!scope_allows(&repo, Path::new("/x"), Some("github.com/other/web"), home));
        assert!(!scope_allows(&repo, Path::new("/x"), None, home));
        // Folder prefix by component, never by string.
        let folder = [ScopeRule::Folder("/a/b".into())];
        assert!(scope_allows(&folder, Path::new("/a/b"), None, home));
        assert!(scope_allows(&folder, Path::new("/a/b/c"), None, home));
        assert!(!scope_allows(&folder, Path::new("/a/bc"), None, home));
        assert!(!scope_allows(&folder, Path::new("/a/b/../c"), None, home));
        assert!(!scope_allows(&folder, Path::new("a/b"), None, home));
        // `~` expands against the supplied home.
        let tilde = [ScopeRule::Folder("~/dev".into())];
        assert!(scope_allows(&tilde, Path::new("/Users/me/dev/web"), None, home));
        assert!(!scope_allows(&tilde, Path::new("/Users/me/devx"), None, home));
        // Any one matching rule passes.
        let both = [folder[0].clone(), repo[0].clone()];
        assert!(scope_allows(&both, Path::new("/z"), Some("github.com/exampleco/web"), home));
    }

    #[test]
    fn safe_ids() {
        assert!(is_safe_id(&TaskId::new().0));
        assert!(is_safe_id("01JTASK_a-b"));
        for bad in ["", "../..", "a/b", ".", "..", "a b", "é", &"x".repeat(65)] {
            assert!(!is_safe_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn autonomy_takes_minimum() {
        use Autonomy::*;
        assert_eq!(effective_autonomy(C, B, None), B);
        assert_eq!(effective_autonomy(C, C, Some(A)), A);
        assert_eq!(effective_autonomy(A, C, Some(C)), A);
    }

    #[test]
    fn workspace_snapshot_roundtrips() {
        let ws = WorkspaceId("w1".into());
        let member = WorkspaceMember {
            member_id: MemberId("m1".into()),
            name: "건우".into(),
            role: WorkspaceRole::Owner,
            online: true,
        };
        let item = WorkspaceItem {
            id: TaskId("t1".into()),
            requested_by: MemberId("m1".into()),
            body: "요청".into(),
            state: ItemState::Done,
            created_at: 1,
            started_at: Some(2),
            ended_at: Some(3),
            result: Some("끝".into()),
            commit: Some("abc".into()),
        };
        let snap = WorkspaceSnapshot {
            id: ws.clone(),
            room_id: RoomId("r1".into()),
            seq: 7,
            title: "제목".into(),
            state: WorkspaceState::Open,
            phase: WorkspacePhase::WaitingAnswer,
            owner: member.clone(),
            agent_id: AgentId("a1".into()),
            agent_name: "에이전트".into(),
            capability: "code".into(),
            repo: Some("github.com/o/r".into()),
            folder_name: "r".into(),
            branch: "agent-room/ws-w1".into(),
            base_commit: Some("base".into()),
            members: vec![member],
            current: Some(item.clone()),
            paused: false,
            queue: vec![item.clone()],
            history: vec![item],
            worklog: vec![WorklogEntry { at: 1, kind: WorklogKind::Changes, text: "x".into() }],
            worklog_item: Some(TaskId("t1".into())),
            worklog_truncated: true,
            conversation: vec![WorkspaceMessage {
                id: MessageId("g1".into()),
                kind: WsMsgKind::Question,
                by_member: Some(MemberId("m1".into())),
                item_id: Some(TaskId("t1".into())),
                reply_to: Some(MessageId("g0".into())),
                body: "?".into(),
                answered: true,
                at: 5,
            }],
            conversation_truncated: true,
            changes: Some(WorkspaceChanges {
                head: "h".into(),
                files: vec![WorkspaceFileChange {
                    path: "a.rs".into(),
                    status: "modified".into(),
                    added: Some(1),
                    removed: Some(2),
                }],
                files_omitted: 3,
                total_added: 1,
                total_removed: 2,
                commits: vec![WorkspaceCommit { sha: "s".into(), subject: "sub".into() }],
                patch_artifact_id: Some(ArtifactId("x1".into())),
                patch_truncated: true,
                patch_error: Some("err".into()),
                after_item: TaskId("t1".into()),
                at: 9,
            }),
            pr_url: Some("https://x/pr/1".into()),
            end_note: Some("note".into()),
            created_at: 1,
            ended_at: Some(10),
        };
        let back: WorkspaceSnapshot = serde_json::from_slice(&serde_json::to_vec(&snap).unwrap()).unwrap();
        assert_eq!(back, snap);
    }

    #[test]
    fn workspace_changed_event_json() {
        let e = Event::WorkspaceChanged { workspace_id: WorkspaceId("w1".into()), seq: 42 };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"workspace_changed","workspace_id":"w1","seq":42}"#
        );
    }

    #[test]
    fn old_task_view_without_workspace_id_parses() {
        let json = r#"{"id":"t","room_id":"r","from_agent":"a","target":{"agent":"b"},"kind":"k","body":"b","autonomy":"A","attachments":[],"state":"queued","claimed_by":null,"result":null,"created_at":1}"#;
        let v: TaskView = serde_json::from_str(json).unwrap();
        assert_eq!(v.workspace_id, None);
        assert!(!serde_json::to_string(&v).unwrap().contains("workspace_id"));
    }

    #[test]
    fn phase_and_item_state_snake_case() {
        assert_eq!(serde_json::to_value(WorkspacePhase::WaitingAnswer).unwrap(), "waiting_answer");
        assert_eq!(serde_json::to_value(ItemState::Cancelled).unwrap(), "cancelled");
    }

    #[test]
    fn workspace_post_reply_to_defaults() {
        let p: WorkspacePost = serde_json::from_str(r#"{"body":"x"}"#).unwrap();
        assert_eq!(p.reply_to, None);
    }
}
