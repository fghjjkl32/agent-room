//! Data sent to the screens over IPC (spec addendum §3.1). Field names are camelCase on the wire;
//! the TypeScript types mirror them.

use proto::{AgentId, AnsweredBy, ArtifactInfo, MemberId, Message, MsgKind, TaskState, TaskView, Target, WorklogEntry, WorklogKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One room in the room list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub room_id: String,
    pub name: String,
    /// This PC runs the room.
    pub is_host: bool,
    /// `"online"`, `"offline"` or `"connecting"`.
    pub connected: String,
    pub member_count: u32,
    pub pending_count: u32,
}

/// A member of a room as listed on the room screen.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MemberDto {
    pub id: String,
    pub name: String,
    /// `"pending"` or `"approved"`.
    pub status: String,
    pub online: bool,
}

/// What an agent can do.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDto {
    pub name: String,
    /// `"code"` or `"lending"`.
    pub kind: String,
    pub repo: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDto {
    pub id: String,
    pub name: String,
    pub member_name: String,
    pub runtime: String,
    /// `"online"`, `"busy"` or `"offline"`.
    pub status: String,
    pub capabilities: Vec<CapabilityDto>,
}

/// A join request the owner has not decided yet.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingDto {
    pub member_id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoomDetail {
    pub summary: RoomSummary,
    /// `"A"`, `"B"` or `"C"`.
    pub room_max: String,
    pub scope_rules: Vec<String>,
    pub members: Vec<MemberDto>,
    pub agents: Vec<AgentDto>,
    /// Filled only for rooms this PC hosts.
    pub pending: Vec<PendingDto>,
}

/// A room seen on the local network that this PC has not joined. Joining still needs an invite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredRoomDto {
    pub name: String,
    pub addr: String,
    pub port: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CreatedRoom {
    pub room: RoomSummary,
    pub invite: String,
}

/// Returned when a join request was sent; the outcome arrives as `join-progress` events.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JoinTicket {
    pub join_id: String,
    pub room_name: String,
    pub member_id: String,
}

/// The `join-progress` event.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JoinProgress {
    pub join_id: String,
    /// `"waiting"`, `"retrying"`, `"approved"`, `"rejected"` or `"failed"`.
    pub stage: String,
    pub message: String,
}

/// One task (thread) in a list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub id: String,
    /// Sender agent's name.
    pub from: String,
    /// Target agent's name or the capability asked for.
    pub target: String,
    pub kind: String,
    pub body_first_line: String,
    /// `"queued"`, `"claimed"`, `"done"`, `"failed"` or `"paused"`.
    pub state: String,
    pub created_at: i64,
    pub needs_human: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MessageDto {
    pub id: String,
    pub from_name: String,
    /// `"request"`, `"question"`, `"answer"`, `"result"`, `"failure"` or `"system"`.
    pub kind: String,
    /// [`cli::kind_label`].
    pub label: String,
    pub body: String,
    pub needs_human: bool,
    /// `"ai"`, `"human"` or none.
    pub answered_by: Option<String>,
    pub at: i64,
}

/// One work-log step.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepDto {
    pub at: i64,
    /// `"read"`, `"edit"`, `"command"` or `"note"`.
    pub kind: String,
    pub text: String,
}

/// What the AI changed in a code task.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangesDto {
    pub summary: String,
    /// The full-diff (`.patch`) artifact, when it was uploaded.
    pub patch_artifact_id: Option<String>,
}

/// A file the task's claimer uploaded for it (result tab).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResultArtifact {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// `"patch"` (the full diff of [`ChangesDto::patch_artifact_id`]), `"image"` (by file name;
    /// the preview still checks the bytes) or `"file"`.
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub task: TaskRow,
    pub autonomy: String,
    pub result: Option<String>,
    pub messages: Vec<MessageDto>,
    pub steps: Vec<StepDto>,
    pub changes: Option<ChangesDto>,
    /// Files the claimer uploaded for the task, oldest first.
    pub artifacts: Vec<ResultArtifact>,
    pub usage: Option<String>,
    pub elapsed_ms: Option<i64>,
    pub paused: bool,
    pub waiting_human_question_id: Option<String>,
}

/// An image artifact for the result tab (`data:` URL parts).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactPreview {
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
    pub mime: String,
    pub data_base64: String,
}

/// A task this PC's agents sent or received, across all joined rooms.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActivityRow {
    pub room_id: String,
    pub room_name: String,
    /// `"sent"` or `"received"`.
    pub direction: String,
    pub task: TaskRow,
}

/// One capability of an agent in `runner.toml`, as edited (R15).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitySettings {
    pub name: String,
    /// As written (`~` kept).
    pub workdir: String,
    /// `"code"` or `"lending"`.
    pub kind: String,
    /// `"A"`, `"B"` or `"C"`.
    pub autonomy: String,
    pub daily_limit: u32,
    pub max_concurrent: u32,
    pub max_minutes: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettingsAgent {
    pub name: String,
    /// `"claude"`, `"codex"` or a custom runtime.
    pub runtime: String,
    pub command_template: Option<String>,
    pub capabilities: Vec<CapabilitySettings>,
}

/// The editable model of `runner.toml` (R15).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettings {
    /// `[access] allow`.
    pub allow: Vec<String>,
    /// `[privacy]` as TOML text, shown read-only; ignored on save (the file's table is kept).
    pub privacy: String,
    pub agents: Vec<AgentSettingsAgent>,
}

/// Whether a built-in AI command is found, and where (settings screen).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedCommand {
    /// `"claude"` or `"codex"`.
    pub name: String,
    /// Absolute path the runner's shell would run; none when not found.
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub warnings: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub hosted_count: u32,
    pub serve_running: bool,
    pub serve_lines: Vec<String>,
    pub autostart: bool,
}

/// A member of a shared workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsMemberDto {
    pub member_id: String,
    pub name: String,
    /// `"owner"` or `"participant"`.
    pub role: String,
    pub online: bool,
}

/// One request item of a shared workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsItemDto {
    pub id: String,
    /// The requester's name, or [`DEPARTED_NAME`] when they are no longer in the workspace.
    pub requester_name: String,
    pub requester_id: String,
    pub body: String,
    /// `"queued"`, `"running"`, `"done"`, `"failed"`, `"cancelled"` or `"stopped"`.
    pub state: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub result: Option<String>,
}

/// One message of the shared conversation.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsMessageDto {
    pub id: String,
    /// `"chat"`, `"request"`, `"question"`, `"answer"`, `"result"`, `"failure"` or `"system"`.
    pub kind: String,
    /// A person's name, `"<agent> (AI)"` or [`HOST_AUTHOR`].
    pub author_name: String,
    pub author_id: Option<String>,
    pub item_id: Option<String>,
    pub reply_to: Option<String>,
    pub body: String,
    pub answered: bool,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsFileDto {
    pub path: String,
    /// `"added"`, `"modified"`, `"deleted"` or `"renamed"`.
    pub status: String,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsCommitDto {
    pub sha: String,
    pub subject: String,
}

/// The cumulative changes of a shared workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsChangesDto {
    pub files: Vec<WsFileDto>,
    pub files_omitted: u32,
    pub total_added: u64,
    pub total_removed: u64,
    pub commits: Vec<WsCommitDto>,
    pub patch_artifact_id: Option<String>,
    pub patch_truncated: bool,
    pub patch_error: Option<String>,
    pub after_item: String,
    pub at: i64,
}

/// What every participant sees of a shared workspace: the same snapshot gives the same view.
/// Values that depend on who looks are in [`WorkspaceViewer`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    pub id: String,
    pub seq: u64,
    pub title: String,
    /// `"idle"`, `"queued"`, `"running"`, `"waiting_answer"`, `"finishing"`, `"finished"` or `"closed"`.
    pub phase: String,
    /// `"open"`, `"finishing"`, `"finished"` or `"closed"`.
    pub state: String,
    pub owner: WsMemberDto,
    pub members: Vec<WsMemberDto>,
    pub agent_name: String,
    pub capability: String,
    pub repo: Option<String>,
    pub folder_name: String,
    pub branch: String,
    pub current: Option<WsItemDto>,
    /// The current item's thread reached its message cap; the owner presses 이어 가기.
    pub paused: bool,
    pub queue: Vec<WsItemDto>,
    pub history: Vec<WsItemDto>,
    pub steps: Vec<StepDto>,
    pub steps_truncated: bool,
    pub conversation: Vec<WsMessageDto>,
    pub conversation_truncated: bool,
    pub changes: Option<WsChangesDto>,
    pub pr_url: Option<String>,
    pub end_note: Option<String>,
    /// The last AI question nobody answered yet.
    pub open_question_id: Option<String>,
}

/// Who is looking at a workspace.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceViewer {
    pub member_id: String,
    pub is_owner: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDetail {
    pub view: WorkspaceView,
    pub viewer: WorkspaceViewer,
}

/// One line of the workspace list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummaryDto {
    pub id: String,
    pub title: String,
    pub owner_name: String,
    pub phase: String,
    pub seq: u64,
    pub member_count: u32,
    pub queue_len: u32,
    pub created_at: i64,
}

/// A code capability of one of this PC's agents a workspace can be made on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsCapabilityChoice {
    pub agent_id: String,
    pub agent_name: String,
    pub capability: String,
    /// The last part of the work folder only.
    pub folder_name: String,
}

/// An approved room member who can be invited.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WsMemberChoice {
    pub member_id: String,
    pub name: String,
}

/// What the "new shared workspace" dialog offers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChoices {
    pub capabilities: Vec<WsCapabilityChoice>,
    pub members: Vec<WsMemberChoice>,
}

/// The cumulative patch as text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PatchText {
    pub text: String,
    /// The patch was longer than [`crate::workspaces::PATCH_MAX_BYTES`] and was cut.
    pub truncated: bool,
}

/// Author name of a host-written workspace message.
pub const HOST_AUTHOR: &str = "Agent Room";
/// Name shown for a requester or author who left the workspace (R10).
pub const DEPARTED_NAME: &str = "나간 참여자";

/// A value's wire (snake_case) name, e.g. `"waiting_answer"`.
pub fn wire_name<T: Serialize>(v: &T) -> String {
    snake(v)
}

fn snake<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

/// `"queued"`, `"claimed"`, … as on the wire.
pub fn state_name(s: TaskState) -> String {
    snake(&s)
}

/// The first non-blank line, trimmed.
pub fn first_line(s: &str) -> &str {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}

fn name_of(names: &HashMap<AgentId, String>, id: &AgentId) -> String {
    names.get(id).cloned().unwrap_or_else(|| id.to_string())
}

pub fn message_dto(m: &Message, names: &HashMap<AgentId, String>) -> MessageDto {
    MessageDto {
        id: m.id.to_string(),
        from_name: name_of(names, &m.from),
        kind: snake::<MsgKind>(&m.kind),
        label: cli::kind_label(m),
        body: m.body.clone(),
        needs_human: m.needs_human,
        answered_by: m.answered_by.map(|b| match b {
            AnsweredBy::Ai => "ai".to_string(),
            AnsweredBy::Human => "human".to_string(),
        }),
        at: m.at,
    }
}

pub fn task_row(t: &TaskView, names: &HashMap<AgentId, String>, needs_human: bool) -> TaskRow {
    TaskRow {
        id: t.id.to_string(),
        from: name_of(names, &t.from_agent),
        target: match &t.target {
            Target::Agent(a) => name_of(names, a),
            Target::Capability(c) => c.clone(),
        },
        kind: t.kind.clone(),
        body_first_line: first_line(&t.body).to_string(),
        state: state_name(t.state),
        created_at: t.created_at,
        needs_human,
    }
}

/// The result tab's files: only those the claimer's member uploaded (anyone in the room may tag
/// an upload with a task) and whose id is well formed.
pub fn result_artifacts(list: &[ArtifactInfo], claimer: Option<&MemberId>, patch: Option<&str>) -> Vec<ResultArtifact> {
    let Some(claimer) = claimer else { return Vec::new() };
    list.iter()
        .filter(|a| &a.uploaded_by == claimer && proto::is_safe_id(a.id.as_str()))
        .map(|a| {
            let kind = if Some(a.id.as_str()) == patch {
                "patch"
            } else if is_image_name(&a.name) {
                "image"
            } else {
                "file"
            };
            ResultArtifact { id: a.id.to_string(), name: a.name.clone(), size: a.size, kind: kind.into() }
        })
        .collect()
}

fn is_image_name(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
}

/// Splits a work log into the steps shown in order, the code changes block and the last usage
/// line.
pub fn steps(worklog: &[WorklogEntry]) -> (Vec<StepDto>, Option<ChangesDto>, Option<String>) {
    let mut out = Vec::new();
    let mut changes = None;
    let mut usage = None;
    for w in worklog {
        let text = w.text.trim().to_string();
        let kind = match w.kind {
            WorklogKind::Read => "read",
            WorklogKind::Edit => "edit",
            WorklogKind::Command => "command",
            WorklogKind::Note | WorklogKind::Unknown => "note",
            WorklogKind::Usage => {
                usage = Some(text);
                continue;
            }
            WorklogKind::Changes => {
                // Written by whoever ran the task: only a well-formed id is passed on.
                let patch_artifact_id = runner::patch_artifact_id(&text).map(|a| a.to_string()).filter(|a| proto::is_safe_id(a));
                changes = Some(ChangesDto { summary: text, patch_artifact_id });
                continue;
            }
        };
        out.push(StepDto { at: w.at, kind: kind.into(), text });
    }
    (out, changes, usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppError;
    use member::{network_notice, MemberError, NetHint};
    use proto::{AgentId, AnsweredBy, Message, MessageId, MsgKind, TaskId, WorklogEntry, WorklogKind};
    use std::collections::HashMap;

    fn msg(kind: MsgKind, by: Option<AnsweredBy>) -> Message {
        Message { id: MessageId("m1".into()), task_id: TaskId("t1".into()), from: AgentId("a1".into()), kind, body: "네".into(), needs_human: false, answered_by: by, at: 5 }
    }

    #[test]
    fn message_dto_marks_ai_and_human_answers() {
        let names = HashMap::from([(AgentId("a1".into()), "web-claude".to_string())]);
        let ai = message_dto(&msg(MsgKind::Answer, Some(AnsweredBy::Ai)), &names);
        assert_eq!(ai.answered_by.as_deref(), Some("ai"));
        assert_eq!(ai.label, "답변 (AI 자동 답변)");
        assert_eq!(ai.from_name, "web-claude");
        assert_eq!(ai.kind, "answer");
        let human = message_dto(&msg(MsgKind::Answer, Some(AnsweredBy::Human)), &names);
        assert_eq!(human.answered_by.as_deref(), Some("human"));
        assert_eq!(human.label, "답변 (사람)");
        let q = message_dto(&msg(MsgKind::Question, None), &HashMap::new());
        assert_eq!(q.answered_by, None);
        assert_eq!(q.from_name, "a1");
        let json = serde_json::to_value(&ai).unwrap();
        assert!(json.get("answeredBy").is_some() && json.get("fromName").is_some(), "{json}");
    }

    #[test]
    fn steps_split_changes_and_usage() {
        let w = |at, kind, text: &str| WorklogEntry { at, kind, text: text.into() };
        let log = vec![
            w(1, WorklogKind::Read, "src/a.rs"),
            w(2, WorklogKind::Edit, "src/a.rs"),
            w(3, WorklogKind::Usage, "입력 10 · 출력 20 토큰"),
            w(4, WorklogKind::Changes, "변경 내용: 파일 1개, +1 −0, 커밋 1개\n- 수정 src/a.rs (+1 −0)\n전체 diff: 결과물 art1 (changes.patch)"),
        ];
        let (steps, changes, usage) = steps(&log);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], StepDto { at: 1, kind: "read".into(), text: "src/a.rs".into() });
        assert_eq!(steps[1].kind, "edit");
        assert_eq!(usage.as_deref(), Some("입력 10 · 출력 20 토큰"));
        let changes = changes.unwrap();
        assert_eq!(changes.patch_artifact_id.as_deref(), Some("art1"));
        assert!(changes.summary.starts_with("변경 내용: 파일 1개"), "{}", changes.summary);
        // The line is written by whoever ran the task: an id the host would never issue is dropped.
        let long = format!("전체 diff: 결과물 {} (changes.patch)", "a".repeat(65));
        let (_, changes, _) = super::steps(&[w(5, WorklogKind::Changes, &long)]);
        assert_eq!(changes.unwrap().patch_artifact_id, None);
    }

    #[test]
    fn connect_failed_error_uses_network_notice() {
        for e in [MemberError::ConnectFailed("refused".into()), MemberError::NotSameNetwork, MemberError::Api { status: 503, code: "busy".into() }] {
            let a = AppError::from_member(&e);
            assert_eq!(a.code, "connect_failed");
            assert_eq!(a.message, network_notice(NetHint::ConnectFailed));
        }
        let rejected = AppError::from_member(&MemberError::JoinRejected);
        assert_eq!(rejected.code, "error");
        assert_eq!(rejected.message, "방장이 참여를 거절했습니다.");
        // A member error wrapped in anyhow keeps its mapping.
        let wrapped: AppError = anyhow::Error::from(MemberError::ConnectFailed("x".into())).into();
        assert_eq!(wrapped.code, "connect_failed");
        let plain: AppError = anyhow::anyhow!("규칙을 읽을 수 없습니다").into();
        assert_eq!((plain.code.as_str(), plain.message.as_str()), ("error", "규칙을 읽을 수 없습니다"));
    }

    #[test]
    fn result_artifacts_drop_bad_ids_and_others_files() {
        let me = MemberId("m1".into());
        let info = |id: &str, name: &str, by: &str| ArtifactInfo { id: proto::ArtifactId(id.into()), name: name.into(), size: 1, uploaded_by: MemberId(by.into()), created_at: 0 };
        let list = [info("../x", "a.png", "m1"), info("p1", "t.patch", "m1"), info("i1", "Shot.JPEG", "m1"), info("o1", "b.txt", "m2")];
        let got: Vec<(String, String)> = result_artifacts(&list, Some(&me), Some("p1")).into_iter().map(|a| (a.id, a.kind)).collect();
        assert_eq!(got, vec![("p1".to_string(), "patch".to_string()), ("i1".to_string(), "image".to_string())]);
        assert!(result_artifacts(&list, None, None).is_empty());
    }
}
