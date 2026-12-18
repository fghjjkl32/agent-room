//! Threads, the human reply, resuming, artifacts and the activity log (spec addendum §3, §5).
//! Everything goes through this PC's member connection (R16).

use crate::rooms::{mine, names, saved_rooms};
use crate::{message_dto, steps, task_row, ActivityRow, App, AppError, ArtifactPreview, MessageDto, TaskRow, ThreadDetail};
use base64::Engine;
use member::RoomClient;
use proto::{AgentId, AnsweredBy, ArtifactId, Message, MsgKind, PostMessage, RoomId, TaskId, TaskState, TaskView};
use std::collections::HashMap;
use std::path::PathBuf;

/// Default page size of thread and activity lists.
pub const DEFAULT_LIMIT: u32 = 50;
/// Largest artifact shown as a preview.
pub const PREVIEW_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Most tasks read per room for the activity log.
const ACTIVITY_SCAN: u32 = 500;

pub const NOT_MY_TASK: &str = "이 PC 의 에이전트가 보낸 작업에만 답할 수 있습니다.";
pub const PREVIEW_ONLY_IMAGES: &str = "미리보기는 10MB 이하 이미지에만 됩니다.";
const NOT_PAUSED: &str = "대화 상한에 닿아 멈춘 작업만 이어갈 수 있습니다.";
const BAD_ARTIFACT_ID: &str = "결과물 id 가 올바르지 않습니다.";
const EMPTY_REPLY: &str = "답장 내용을 적어 주세요.";

/// The question a person should answer: the last question with no answer after it, or whose
/// last answer was an AI answer flagged `needs_human`.
pub fn waiting_question(messages: &[Message]) -> Option<&Message> {
    let i = messages.iter().rposition(|m| m.kind == MsgKind::Question)?;
    match messages[i + 1..].iter().rfind(|m| m.kind == MsgKind::Answer) {
        None => Some(&messages[i]),
        Some(a) if a.needs_human && a.answered_by != Some(AnsweredBy::Human) => Some(&messages[i]),
        Some(_) => None,
    }
}

fn is_open(t: &TaskView) -> bool {
    matches!(t.state, TaskState::Queued | TaskState::Claimed | TaskState::Paused)
}

/// Whether each open task waits for a person; finished tasks never do.
async fn rows(client: &RoomClient, tasks: &[TaskView], names: &HashMap<AgentId, String>) -> Vec<TaskRow> {
    futures_util::future::join_all(tasks.iter().map(|t| async move {
        let waiting = is_open(t) && client.messages(&t.id, None).await.is_ok_and(|m| waiting_question(&m).is_some());
        task_row(t, names, waiting)
    }))
    .await
}

fn artifact_id(id: &str) -> Result<ArtifactId, AppError> {
    // Artifact ids also come from work logs other members wrote: never trust their shape.
    proto::is_safe_id(id).then(|| ArtifactId(id.to_string())).ok_or_else(|| AppError::msg(BAD_ARTIFACT_ID))
}

/// The image type from the file's first bytes.
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

impl App {
    /// The room's latest tasks, newest first.
    pub async fn list_threads(&self, room: &RoomId, limit: Option<u32>) -> Result<Vec<TaskRow>, AppError> {
        let client = self.client(room).await?;
        let names = names(&client.agents().await?);
        let tasks = client.list_tasks(None, Some(limit.unwrap_or(DEFAULT_LIMIT))).await?;
        Ok(rows(&client, &tasks, &names).await)
    }

    /// The thread screen: conversation, work steps, code changes and result.
    pub async fn thread_detail(&self, room: &RoomId, task: &TaskId) -> Result<ThreadDetail, AppError> {
        let client = self.client(room).await?;
        let t = client.task(task).await?;
        let messages = client.messages(task, None).await?;
        let worklog = client.worklog(task).await?;
        let names = names(&client.agents().await?);
        let waiting = waiting_question(&messages).map(|m| m.id.to_string());
        let elapsed_ms = matches!(t.state, TaskState::Done | TaskState::Failed)
            .then(|| messages.iter().rfind(|m| matches!(m.kind, MsgKind::Result | MsgKind::Failure)))
            .flatten()
            .map(|m| m.at - t.created_at);
        let (steps, changes, usage) = steps(&worklog);
        Ok(ThreadDetail {
            task: task_row(&t, &names, waiting.is_some()),
            autonomy: crate::hosted::autonomy_text(t.autonomy).into(),
            result: t.result.clone(),
            messages: messages.iter().map(|m| message_dto(m, &names)).collect(),
            steps,
            changes,
            usage,
            elapsed_ms,
            paused: t.state == TaskState::Paused,
            waiting_human_question_id: waiting,
        })
    }

    /// Answers in the thread as the person, from the agent of this PC that sent the task.
    pub async fn reply_as_human(&self, room: &RoomId, task: &TaskId, body: &str) -> Result<MessageDto, AppError> {
        let body = body.trim();
        if body.is_empty() {
            return Err(AppError::msg(EMPTY_REPLY));
        }
        let client = self.client(room).await?;
        let t = client.task(task).await?;
        let agents = client.agents().await?;
        if !mine(&agents, client.member_id()).contains(&t.from_agent) {
            return Err(AppError::msg(NOT_MY_TASK));
        }
        let msg = PostMessage { from: t.from_agent.clone(), kind: MsgKind::Answer, body: body.to_string(), needs_human: false, answered_by: Some(AnsweredBy::Human) };
        let posted = client.post_message(task, &msg).await?;
        Ok(message_dto(&posted, &names(&agents)))
    }

    /// Lets a thread that hit the message cap continue (only in rooms this PC hosts).
    pub fn resume_thread(&self, room: &RoomId, task: &TaskId) -> Result<(), AppError> {
        self.hosted.with(room, |h| h.resume_thread(task))?.map_err(|_| AppError::msg(NOT_PAUSED))
    }

    /// Saves an artifact into the download folder; returns the saved path.
    pub async fn download_artifact(&self, room: &RoomId, id: &str) -> Result<PathBuf, AppError> {
        let id = artifact_id(id)?;
        let client = self.client(room).await?;
        Ok(client.download_artifact_into(&id, &self.download_dir).await?)
    }

    /// An image artifact of at most 10 MB, for showing inline.
    pub async fn preview_artifact(&self, room: &RoomId, id: &str) -> Result<ArtifactPreview, AppError> {
        let id = artifact_id(id)?;
        let client = self.client(room).await?;
        let dir = std::env::temp_dir().join(format!("agent-room-preview-{}", proto::MessageId::new()));
        std::fs::create_dir_all(&dir).map_err(|e| AppError::msg(format!("미리보기를 준비하지 못했습니다: {e}")))?;
        let path = dir.join("artifact");
        let res = async {
            let size = client.download_artifact(&id, &path).await?;
            if size > PREVIEW_MAX_BYTES {
                return Err(AppError::msg(PREVIEW_ONLY_IMAGES));
            }
            let bytes = std::fs::read(&path).map_err(|e| AppError::msg(format!("미리보기를 읽지 못했습니다: {e}")))?;
            let mime = image_mime(&bytes).ok_or_else(|| AppError::msg(PREVIEW_ONLY_IMAGES))?;
            Ok(ArtifactPreview { mime: mime.into(), data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes) })
        }
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    /// Tasks this PC's agents sent or took, across all joined rooms, newest first. Rooms that
    /// cannot be reached now are skipped.
    pub async fn activity(&self, limit: Option<u32>) -> Vec<ActivityRow> {
        let mut out = Vec::new();
        for saved in saved_rooms(self) {
            let Ok(found) = self.room_activity(&saved.room_id).await else { continue };
            out.extend(found.into_iter().map(|(direction, task)| ActivityRow { room_id: saved.room_id.to_string(), room_name: saved.room_name.clone(), direction: direction.into(), task }));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.task.created_at));
        out.truncate(limit.unwrap_or(DEFAULT_LIMIT) as usize);
        out
    }

    async fn room_activity(&self, room: &RoomId) -> Result<Vec<(&'static str, TaskRow)>, AppError> {
        let client = self.client(room).await?;
        let agents = client.agents().await?;
        let my = mine(&agents, client.member_id());
        let tasks: Vec<TaskView> =
            client.list_tasks(None, Some(ACTIVITY_SCAN)).await?.into_iter().filter(|t| my.contains(&t.from_agent) || t.claimed_by.as_ref().is_some_and(|c| my.contains(c))).collect();
        let rows = rows(&client, &tasks, &names(&agents)).await;
        Ok(tasks.iter().zip(rows).map(|(t, r)| (if my.contains(&t.from_agent) { "sent" } else { "received" }, r)).collect())
    }
}
