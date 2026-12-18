//! Shared workspaces (spec appendix §7.2): the view every participant sees, the create dialog's
//! choices and the operations, all through this PC's member connection.

use crate::rooms::mine;
use crate::settings::load_settings;
use crate::{
    steps, wire_name, App, AppError, PatchText, WorkspaceChoices, WorkspaceDetail,
    WorkspaceSummaryDto, WorkspaceView, WorkspaceViewer, WsCapabilityChoice, WsChangesDto,
    WsCommitDto, WsFileDto, WsItemDto, WsMemberChoice, WsMemberDto, WsMessageDto, DEPARTED_NAME,
    HOST_AUTHOR,
};
use member::RoomClient;
use proto::{
    AgentId, ArtifactId, MemberId, MessageId, NewWorkspace, RoomId, TaskId, WorkspaceChanges,
    WorkspaceId, WorkspaceItem, WorkspaceMember, WorkspaceMessage, WorkspacePost,
    WorkspaceSnapshot, WorkspaceSummary, WsMsgKind,
};
use std::path::Path;
use std::time::Duration;

/// Largest patch text `workspace_patch` returns; longer patches are cut on a character boundary.
pub const PATCH_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Shown when this PC has no code capability registered in the room to make a workspace on.
pub const NO_CODE_CAPABILITY: &str = "코드 작업을 등록해야 만들 수 있습니다.";
const BAD_ARTIFACT_ID: &str = "결과물 id 가 올바르지 않습니다.";
/// How often a patch download's size is checked against [`PATCH_MAX_BYTES`].
const PATCH_POLL: Duration = Duration::from_millis(5);

fn member_dto(m: &WorkspaceMember) -> WsMemberDto {
    WsMemberDto {
        member_id: m.member_id.to_string(),
        name: m.name.clone(),
        role: wire_name(&m.role),
        online: m.online,
    }
}

/// The name of a present member, [`DEPARTED_NAME`] for one who left (R10).
fn member_name(snap: &WorkspaceSnapshot, id: &MemberId) -> String {
    std::iter::once(&snap.owner)
        .chain(&snap.members)
        .find(|m| &m.member_id == id)
        .map(|m| m.name.clone())
        .unwrap_or_else(|| DEPARTED_NAME.to_string())
}

fn item_dto(snap: &WorkspaceSnapshot, i: &WorkspaceItem) -> WsItemDto {
    WsItemDto {
        id: i.id.to_string(),
        requester_name: member_name(snap, &i.requested_by),
        requester_id: i.requested_by.to_string(),
        body: i.body.clone(),
        state: wire_name(&i.state),
        created_at: i.created_at,
        started_at: i.started_at,
        ended_at: i.ended_at,
        result: i.result.clone(),
    }
}

/// A person's message carries their name; the AI's (question, result, failure) `"<agent> (AI)"`;
/// the host's [`HOST_AUTHOR`].
fn author_name(snap: &WorkspaceSnapshot, m: &WorkspaceMessage) -> String {
    match (&m.by_member, m.kind) {
        (Some(id), _) => member_name(snap, id),
        (None, WsMsgKind::Question | WsMsgKind::Result | WsMsgKind::Failure) => {
            format!("{} (AI)", snap.agent_name)
        }
        (None, _) => HOST_AUTHOR.to_string(),
    }
}

fn message_dto(snap: &WorkspaceSnapshot, m: &WorkspaceMessage) -> WsMessageDto {
    WsMessageDto {
        id: m.id.to_string(),
        kind: wire_name(&m.kind),
        author_name: author_name(snap, m),
        author_id: m.by_member.as_ref().map(|b| b.to_string()),
        item_id: m.item_id.as_ref().map(|i| i.to_string()),
        reply_to: m.reply_to.as_ref().map(|r| r.to_string()),
        body: m.body.clone(),
        answered: m.answered,
        at: m.at,
    }
}

fn changes_dto(c: &WorkspaceChanges) -> WsChangesDto {
    WsChangesDto {
        files: c
            .files
            .iter()
            .map(|f| WsFileDto {
                path: f.path.clone(),
                status: f.status.clone(),
                added: f.added,
                removed: f.removed,
            })
            .collect(),
        files_omitted: c.files_omitted,
        total_added: c.total_added,
        total_removed: c.total_removed,
        commits: c
            .commits
            .iter()
            .map(|x| WsCommitDto {
                sha: x.sha.clone(),
                subject: x.subject.clone(),
            })
            .collect(),
        // Written by the owner's runner: only a well-formed id is passed on.
        patch_artifact_id: c
            .patch_artifact_id
            .as_ref()
            .map(|a| a.to_string())
            .filter(|a| proto::is_safe_id(a)),
        patch_truncated: c.patch_truncated,
        patch_error: c.patch_error.clone(),
        after_item: c.after_item.to_string(),
        at: c.at,
    }
}

/// The last AI question nobody answered yet.
pub fn open_question(snap: &WorkspaceSnapshot) -> Option<&WorkspaceMessage> {
    snap.conversation.iter().rfind(|m| is_open_question(snap, m))
}

/// An AI question nobody answered whose item still runs. The host closes an item's questions
/// when it ends; one left open by an older host is closed here too (nobody can answer it).
pub fn is_open_question(snap: &WorkspaceSnapshot, m: &WorkspaceMessage) -> bool {
    m.kind == WsMsgKind::Question
        && !m.answered
        && m.item_id.as_ref().is_none_or(|item| snap.current.as_ref().is_some_and(|c| &c.id == item))
}

/// The screen model of a snapshot. Pure: the same snapshot always gives the same view, whoever
/// looks at it.
pub fn workspace_view(snap: &WorkspaceSnapshot) -> WorkspaceView {
    let items = |list: &[WorkspaceItem]| list.iter().map(|i| item_dto(snap, i)).collect::<Vec<_>>();
    WorkspaceView {
        id: snap.id.to_string(),
        seq: snap.seq,
        title: snap.title.clone(),
        phase: wire_name(&snap.phase),
        state: wire_name(&snap.state),
        owner: member_dto(&snap.owner),
        members: snap.members.iter().map(member_dto).collect(),
        agent_name: snap.agent_name.clone(),
        capability: snap.capability.clone(),
        repo: snap.repo.clone(),
        folder_name: snap.folder_name.clone(),
        branch: snap.branch.clone(),
        current: snap.current.as_ref().map(|i| item_dto(snap, i)),
        paused: snap.paused,
        queue: items(&snap.queue),
        history: items(&snap.history),
        steps: steps(&snap.worklog).0,
        steps_truncated: snap.worklog_truncated,
        conversation: snap
            .conversation
            .iter()
            .map(|m| message_dto(snap, m))
            .collect(),
        conversation_truncated: snap.conversation_truncated,
        changes: snap.changes.as_ref().map(changes_dto),
        pr_url: snap.pr_url.clone(),
        end_note: snap.end_note.clone(),
        open_question_id: open_question(snap).map(|m| m.id.to_string()),
    }
}

pub fn summary_dto(s: &WorkspaceSummary) -> WorkspaceSummaryDto {
    WorkspaceSummaryDto {
        id: s.id.to_string(),
        title: s.title.clone(),
        owner_name: s.owner_name.clone(),
        phase: wire_name(&s.phase),
        seq: s.seq,
        member_count: s.member_count,
        queue_len: s.queue_len,
        created_at: s.created_at,
    }
}

/// The last part of a folder path as written in `runner.toml` (`~/work/shop/` → `shop`).
fn folder_name(workdir: &str) -> String {
    Path::new(workdir.trim_end_matches('/'))
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Keeps the first `max` bytes, cut back to the start of a UTF-8 character; invalid bytes
/// become U+FFFD.
pub fn patch_text(bytes: &[u8], max: usize) -> PatchText {
    if bytes.len() <= max {
        return PatchText {
            text: String::from_utf8_lossy(bytes).into_owned(),
            truncated: false,
        };
    }
    let mut end = max;
    // A continuation byte (0b10xx_xxxx) at the cut means the cut splits a character.
    while end > 0 && bytes[end] & 0xC0 == 0x80 && max - end < 3 {
        end -= 1;
    }
    PatchText {
        text: String::from_utf8_lossy(&bytes[..end]).into_owned(),
        truncated: true,
    }
}

/// Downloads an artifact into a scratch file and reads at most `max` + 1 bytes of it back: the
/// download is dropped (closing the connection) as soon as the file grows past `max`.
async fn read_capped(client: &RoomClient, id: &ArtifactId, max: u64) -> Result<Vec<u8>, AppError> {
    use tokio::io::AsyncReadExt;
    let dir = crate::queries::TempDir::new("agent-room-patch")?;
    let path = dir.0.join("changes.patch");
    let too_big = async {
        loop {
            tokio::time::sleep(PATCH_POLL).await;
            if tokio::fs::metadata(&path)
                .await
                .is_ok_and(|m| m.len() > max)
            {
                return;
            }
        }
    };
    tokio::select! {
        r = client.download_artifact(id, &path) => { r?; }
        () = too_big => {}
    }
    let read_err = |e: std::io::Error| AppError::msg(format!("변경 내용을 읽지 못했습니다: {e}"));
    let file = tokio::fs::File::open(&path).await.map_err(read_err)?;
    let mut out = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut out)
        .await
        .map_err(read_err)?;
    Ok(out)
}

impl App {
    /// The workspaces this PC's member takes part in, newest first.
    pub async fn list_workspaces(
        &self,
        room: &RoomId,
    ) -> Result<Vec<WorkspaceSummaryDto>, AppError> {
        let client = self.client(room).await?;
        Ok(client.workspaces().await?.iter().map(summary_dto).collect())
    }

    /// The create dialog: the code capabilities of `runner.toml` that this PC's member registered
    /// in the room, and the approved members other than this PC's.
    pub async fn workspace_choices(&self, room: &RoomId) -> Result<WorkspaceChoices, AppError> {
        let client = self.client(room).await?;
        let agents = client.agents().await?;
        let my = mine(&agents, client.member_id());
        let (settings, _) = load_settings(&self.home, &crate::boot::user_home())?;
        let mut capabilities = Vec::new();
        for a in agents.iter().filter(|a| my.contains(&a.id)) {
            let Some(local) = settings.agents.iter().find(|l| l.name == a.name) else {
                continue;
            };
            for c in a.capabilities.iter().filter(|c| c.kind == "code") {
                if let Some(lc) = local
                    .capabilities
                    .iter()
                    .find(|lc| lc.name == c.name && lc.kind == "code")
                {
                    capabilities.push(WsCapabilityChoice {
                        agent_id: a.id.to_string(),
                        agent_name: a.name.clone(),
                        capability: c.name.clone(),
                        folder_name: folder_name(&lc.workdir),
                    });
                }
            }
        }
        let me = client.member_id().to_string();
        let members = self
            .room_detail(room)
            .await?
            .members
            .into_iter()
            .filter(|m| m.status == "approved" && m.id != me)
            .map(|m| WsMemberChoice {
                member_id: m.id,
                name: m.name,
            })
            .collect();
        Ok(WorkspaceChoices {
            capabilities,
            members,
        })
    }

    /// Opens a shared workspace on one of [`App::workspace_choices`]'s capabilities; returns its id.
    pub async fn create_workspace(
        &self,
        room: &RoomId,
        agent_id: &AgentId,
        capability: &str,
        title: &str,
        member_ids: &[MemberId],
    ) -> Result<String, AppError> {
        let choices = self.workspace_choices(room).await?;
        if !choices
            .capabilities
            .iter()
            .any(|c| c.agent_id == agent_id.as_str() && c.capability == capability)
        {
            return Err(AppError::msg(NO_CODE_CAPABILITY));
        }
        let client = self.client(room).await?;
        let req = NewWorkspace {
            agent_id: agent_id.clone(),
            capability: capability.to_string(),
            title: title.trim().to_string(),
            members: member_ids.to_vec(),
        };
        Ok(client.create_workspace(&req).await?.id.to_string())
    }

    /// The workspace screen: the shared view plus who is looking.
    pub async fn workspace_detail(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
    ) -> Result<WorkspaceDetail, AppError> {
        let client = self.client(room).await?;
        let snap = client.workspace(ws).await?;
        let me = client.member_id();
        Ok(WorkspaceDetail {
            view: workspace_view(&snap),
            viewer: WorkspaceViewer {
                member_id: me.to_string(),
                is_owner: &snap.owner.member_id == me,
            },
        })
    }

    pub async fn workspace_request(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        body: &str,
    ) -> Result<(), AppError> {
        self.client(room).await?.workspace_request(ws, body).await?;
        Ok(())
    }

    pub async fn workspace_cancel(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        item: &TaskId,
    ) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_cancel(ws, item).await?)
    }

    /// A conversation message; with `reply_to` it answers that AI question.
    pub async fn workspace_post(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        body: &str,
        reply_to: Option<&MessageId>,
    ) -> Result<(), AppError> {
        let post = WorkspacePost {
            body: body.to_string(),
            reply_to: reply_to.cloned(),
        };
        self.client(room).await?.workspace_post(ws, &post).await?;
        Ok(())
    }

    pub async fn workspace_resume(&self, room: &RoomId, ws: &WorkspaceId) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_resume(ws).await?)
    }

    pub async fn workspace_stop(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        item: &TaskId,
    ) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_stop(ws, item).await?)
    }

    pub async fn workspace_invite(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        member_ids: &[MemberId],
    ) -> Result<(), AppError> {
        Ok(self
            .client(room)
            .await?
            .workspace_invite(ws, member_ids)
            .await?)
    }

    pub async fn workspace_remove_member(
        &self,
        room: &RoomId,
        ws: &WorkspaceId,
        member: &MemberId,
    ) -> Result<(), AppError> {
        Ok(self
            .client(room)
            .await?
            .workspace_remove(ws, member)
            .await?)
    }

    pub async fn workspace_leave(&self, room: &RoomId, ws: &WorkspaceId) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_leave(ws).await?)
    }

    pub async fn workspace_finish(&self, room: &RoomId, ws: &WorkspaceId) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_finish(ws).await?)
    }

    pub async fn workspace_close(&self, room: &RoomId, ws: &WorkspaceId) -> Result<(), AppError> {
        Ok(self.client(room).await?.workspace_close(ws).await?)
    }

    /// The cumulative patch artifact as text, read into memory (never saved in the download
    /// folder) and cut at [`PATCH_MAX_BYTES`].
    pub async fn workspace_patch(
        &self,
        room: &RoomId,
        artifact_id: &str,
    ) -> Result<PatchText, AppError> {
        if !proto::is_safe_id(artifact_id) {
            return Err(AppError::msg(BAD_ARTIFACT_ID));
        }
        let client = self.client(room).await?;
        let bytes = read_capped(
            &client,
            &ArtifactId(artifact_id.to_string()),
            PATCH_MAX_BYTES,
        )
        .await?;
        Ok(patch_text(&bytes, PATCH_MAX_BYTES as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_text_cuts_on_char_boundary() {
        let s = "가나다".as_bytes(); // 3 bytes each
        assert_eq!(
            patch_text(s, 9),
            PatchText {
                text: "가나다".into(),
                truncated: false
            }
        );
        assert_eq!(
            patch_text(s, 8),
            PatchText {
                text: "가나".into(),
                truncated: true
            }
        );
        assert_eq!(
            patch_text(s, 6),
            PatchText {
                text: "가나".into(),
                truncated: true
            }
        );
        assert_eq!(
            patch_text(s, 4),
            PatchText {
                text: "가".into(),
                truncated: true
            }
        );
        assert_eq!(
            patch_text(b"abc", 2),
            PatchText {
                text: "ab".into(),
                truncated: true
            }
        );
    }

    #[test]
    fn folder_name_is_last_part() {
        assert_eq!(folder_name("~/work/shop/"), "shop");
        assert_eq!(folder_name("/Users/me/web"), "web");
    }
}
