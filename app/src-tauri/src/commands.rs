//! One IPC command per row of spec addendum §3, each a thin call into `appcore`. Room tokens and
//! the MCP bearer token never pass through here (only `mcp_config_text` contains the latter, as
//! the CLI's `mcp-config` does); the Claude token is write-only.

use crate::shell::Shell;
use appcore::{
    AgentSettings, AppError, AppStatus, ArtifactPreview, CreatedRoom, DetectedCommand, DiscoveredRoomDto, JoinTicket, MemberId, MessageDto, RoomDetail, RoomId, RoomSummary, SaveResult,
    PatchText, TaskId, TaskRow, ThreadDetail, WorkspaceChoices, WorkspaceDetail, WorkspaceId, WorkspaceSummaryDto,
};
use proto::{AgentId, MessageId};
use appcore::queries::ActivityReport;
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;

type Res<T> = Result<T, AppError>;
type Sh<'a> = State<'a, Arc<Shell>>;

/// The OS the app runs on, so the UI can show OS-specific commands and texts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformInfo {
    /// `std::env::consts::OS`: `"macos"`, `"windows"` or `"linux"`.
    os: String,
}

#[tauri::command]
pub async fn platform() -> Res<PlatformInfo> {
    Ok(PlatformInfo { os: std::env::consts::OS.to_string() })
}

#[derive(Serialize)]
pub struct TokenStatus {
    saved: bool,
}

fn room(id: String) -> RoomId {
    RoomId(id)
}

fn ws(id: String) -> WorkspaceId {
    WorkspaceId(id)
}

fn members(ids: Vec<String>) -> Vec<MemberId> {
    ids.into_iter().map(MemberId).collect()
}

#[tauri::command]
pub async fn list_rooms(sh: Sh<'_>) -> Res<Vec<RoomSummary>> {
    Ok(sh.app.list_rooms().await)
}

#[tauri::command]
pub async fn discover_rooms(sh: Sh<'_>) -> Res<Vec<DiscoveredRoomDto>> {
    Ok(sh.app.discover_rooms().await)
}

#[tauri::command]
pub async fn network_notice(hint: String) -> Res<String> {
    appcore::ops::network_notice_text(&hint).map(str::to_string)
}

#[tauri::command]
pub async fn create_room(app: AppHandle, sh: Sh<'_>, name: String, max_autonomy: String, scope_rules: Vec<String>) -> Res<CreatedRoom> {
    let created = sh.app.create_room(&name, &max_autonomy, &scope_rules).await?;
    sh.inner().clone().memberships_changed(app);
    Ok(created)
}

#[tauri::command]
pub async fn join_room(app: AppHandle, sh: Sh<'_>, invite: String, member_name: String) -> Res<JoinTicket> {
    let sink = sh.inner().clone().join_sink(app);
    sh.app.join_room(&invite, &member_name, sink).await
}

#[tauri::command]
pub async fn cancel_join(sh: Sh<'_>, join_id: String) -> Res<()> {
    sh.app.joins.cancel(&join_id).await;
    Ok(())
}

#[tauri::command]
pub async fn leave_room(app: AppHandle, sh: Sh<'_>, room_id: String) -> Res<()> {
    sh.app.leave_room(&room(room_id)).await?;
    sh.inner().clone().memberships_changed(app);
    Ok(())
}

#[tauri::command]
pub async fn room_detail(sh: Sh<'_>, room_id: String) -> Res<RoomDetail> {
    sh.app.room_detail(&room(room_id)).await
}

#[tauri::command]
pub async fn approve_member(app: AppHandle, sh: Sh<'_>, room_id: String, member_id: String) -> Res<()> {
    sh.app.hosted.approve(&room(room_id), &MemberId(member_id))?;
    sh.inner().clone().rooms_changed(app);
    Ok(())
}

#[tauri::command]
pub async fn reject_member(app: AppHandle, sh: Sh<'_>, room_id: String, member_id: String) -> Res<()> {
    sh.app.hosted.reject(&room(room_id), &MemberId(member_id))?;
    sh.inner().clone().rooms_changed(app);
    Ok(())
}

#[tauri::command]
pub async fn set_scope_rules(sh: Sh<'_>, room_id: String, rules: Vec<String>) -> Res<Vec<String>> {
    sh.app.hosted.set_scope(&room(room_id), &rules)
}

#[tauri::command]
pub async fn create_invite(sh: Sh<'_>, room_id: String) -> Res<String> {
    sh.app.hosted.create_invite(&room(room_id))
}

/// Runs an `appcore` query whose future the compiler cannot prove `Send` for every lifetime
/// (it fans out over borrowed tasks) on a blocking thread of the same runtime.
async fn off_thread<T: Send + 'static, F: std::future::Future<Output = T>>(app: Arc<appcore::App>, f: impl FnOnce(Arc<appcore::App>) -> F + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(f(app))).await.map_err(|e| AppError::msg(format!("작업을 끝내지 못했습니다: {e}")))
}

#[tauri::command]
pub async fn list_threads(sh: Sh<'_>, room_id: String, limit: Option<u32>) -> Res<Vec<TaskRow>> {
    off_thread(sh.app.clone(), move |app| async move { app.list_threads(&room(room_id), limit).await }).await?
}

#[tauri::command]
pub async fn thread_detail(sh: Sh<'_>, room_id: String, task_id: String) -> Res<ThreadDetail> {
    sh.app.thread_detail(&room(room_id), &TaskId(task_id)).await
}

#[tauri::command]
pub async fn reply_as_human(sh: Sh<'_>, room_id: String, task_id: String, body: String) -> Res<MessageDto> {
    sh.app.reply_as_human(&room(room_id), &TaskId(task_id), &body).await
}

#[tauri::command]
pub async fn resume_thread(sh: Sh<'_>, room_id: String, task_id: String) -> Res<()> {
    sh.app.resume_thread(&room(room_id), &TaskId(task_id))
}

#[tauri::command]
pub async fn download_artifact(sh: Sh<'_>, room_id: String, artifact_id: String) -> Res<String> {
    Ok(sh.app.download_artifact(&room(room_id), &artifact_id).await?.display().to_string())
}

#[tauri::command]
pub async fn preview_artifact(sh: Sh<'_>, room_id: String, artifact_id: String) -> Res<ArtifactPreview> {
    sh.app.preview_artifact(&room(room_id), &artifact_id).await
}

#[tauri::command]
pub async fn activity(sh: Sh<'_>, limit: Option<u32>) -> Res<ActivityReport> {
    off_thread(sh.app.clone(), move |app| async move { app.activity_report(limit).await }).await
}

#[tauri::command]
pub async fn agent_settings(sh: Sh<'_>) -> Res<AgentSettings> {
    Ok(appcore::settings::load_settings(&sh.app.home, &appcore::boot::user_home())?.0)
}

#[tauri::command]
pub async fn save_agent_settings(app: AppHandle, sh: Sh<'_>, settings: AgentSettings) -> Res<SaveResult> {
    let res = appcore::settings::save_settings(&sh.app.home, &appcore::boot::user_home(), &settings)?;
    // The runner reads runner.toml when `serve` starts.
    sh.inner().clone().memberships_changed(app);
    Ok(res)
}

/// Where `claude` / `codex` resolve for runs (runs `sh`, so off the async threads).
#[tauri::command]
pub async fn detect_ai_commands() -> Res<Vec<DetectedCommand>> {
    tauri::async_runtime::spawn_blocking(appcore::settings::detect_ai_commands).await.map_err(|e| AppError::msg(format!("AI 명령을 찾지 못했습니다: {e}")))
}

#[tauri::command]
pub async fn claude_token_status(sh: Sh<'_>) -> Res<TokenStatus> {
    Ok(TokenStatus { saved: appcore::settings::claude_token_saved(&sh.app.home) })
}

#[tauri::command]
pub async fn save_claude_token(sh: Sh<'_>, token: String) -> Res<()> {
    appcore::settings::save_claude_token(&sh.app.home, &token)
}

/// Runs blocking setup work (`sh`, `claude`) off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| AppError::msg(format!("설정 작업을 마치지 못했습니다: {e}")))?
}

/// The 처음 설정 card: token saved, MCP registered in Claude Code, CLI linked. No token values.
#[tauri::command]
pub async fn setup_status(sh: Sh<'_>) -> Res<appcore::setup::SetupStatus> {
    let home = sh.app.home.clone();
    blocking(move || appcore::setup::setup_status(&home, &appcore::boot::user_home(), std::env::current_exe().ok().as_deref())).await
}

/// Links `~/.local/bin/agent-room` to the CLI inside the app (Windows: puts its folder on the user
/// `PATH`).
#[tauri::command]
pub async fn link_cli() -> Res<String> {
    let exe = std::env::current_exe().ok();
    let bundled = appcore::setup::bundled_cli(exe.as_deref()).ok_or_else(|| AppError::msg("이 앱에는 명령줄 도구가 들어 있지 않습니다 (개발용 빌드). `cargo build --release -p cli` 로 만든 agent-room 을 쓰세요."))?;
    Ok(appcore::setup::link_cli(&appcore::boot::user_home(), &bundled)?.display().to_string())
}

/// Git repositories in this PC's development folders, for the rule helper.
#[tauri::command]
pub async fn scan_repos() -> Res<appcore::repos::RepoScan> {
    blocking(|| Ok(appcore::repos::scan_repos(&appcore::boot::user_home()))).await
}

#[tauri::command]
pub async fn mcp_config_text(sh: Sh<'_>) -> Res<String> {
    appcore::settings::mcp_text(&sh.app.home)
}

#[tauri::command]
pub async fn app_status(app: AppHandle, sh: Sh<'_>) -> Res<AppStatus> {
    Ok(AppStatus {
        hosted_count: sh.app.hosted.count() as u32,
        serve_running: sh.app.serve.running(),
        serve_lines: sh.app.serve.recent_lines(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
    })
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, enabled: bool) -> Res<()> {
    crate::shell::set_autostart(&app, enabled)?;
    crate::tray::refresh(app);
    Ok(())
}

// Shared workspaces (spec §7.3): each command is one `appcore::App` call.

#[tauri::command]
pub async fn list_workspaces(sh: Sh<'_>, room_id: String) -> Res<Vec<WorkspaceSummaryDto>> {
    sh.app.list_workspaces(&room(room_id)).await
}

#[tauri::command]
pub async fn workspace_choices(sh: Sh<'_>, room_id: String) -> Res<WorkspaceChoices> {
    sh.app.workspace_choices(&room(room_id)).await
}

#[tauri::command]
pub async fn create_workspace(sh: Sh<'_>, room_id: String, agent_id: String, capability: String, title: String, member_ids: Vec<String>) -> Res<String> {
    sh.app.create_workspace(&room(room_id), &AgentId(agent_id), &capability, &title, &members(member_ids)).await
}

#[tauri::command]
pub async fn workspace_detail(sh: Sh<'_>, room_id: String, workspace_id: String) -> Res<WorkspaceDetail> {
    sh.app.workspace_detail(&room(room_id), &ws(workspace_id)).await
}

#[tauri::command]
pub async fn workspace_request(sh: Sh<'_>, room_id: String, workspace_id: String, body: String) -> Res<()> {
    sh.app.workspace_request(&room(room_id), &ws(workspace_id), &body).await
}

#[tauri::command]
pub async fn workspace_cancel(sh: Sh<'_>, room_id: String, workspace_id: String, item_id: String) -> Res<()> {
    sh.app.workspace_cancel(&room(room_id), &ws(workspace_id), &TaskId(item_id)).await
}

#[tauri::command]
pub async fn workspace_post(sh: Sh<'_>, room_id: String, workspace_id: String, body: String, reply_to: Option<String>) -> Res<()> {
    sh.app.workspace_post(&room(room_id), &ws(workspace_id), &body, reply_to.map(MessageId).as_ref()).await
}

#[tauri::command]
pub async fn workspace_resume(sh: Sh<'_>, room_id: String, workspace_id: String) -> Res<()> {
    sh.app.workspace_resume(&room(room_id), &ws(workspace_id)).await
}

#[tauri::command]
pub async fn workspace_stop(sh: Sh<'_>, room_id: String, workspace_id: String, item_id: String) -> Res<()> {
    sh.app.workspace_stop(&room(room_id), &ws(workspace_id), &TaskId(item_id)).await
}

#[tauri::command]
pub async fn workspace_invite(sh: Sh<'_>, room_id: String, workspace_id: String, member_ids: Vec<String>) -> Res<()> {
    sh.app.workspace_invite(&room(room_id), &ws(workspace_id), &members(member_ids)).await
}

#[tauri::command]
pub async fn workspace_remove_member(sh: Sh<'_>, room_id: String, workspace_id: String, member_id: String) -> Res<()> {
    sh.app.workspace_remove_member(&room(room_id), &ws(workspace_id), &MemberId(member_id)).await
}

#[tauri::command]
pub async fn workspace_leave(sh: Sh<'_>, room_id: String, workspace_id: String) -> Res<()> {
    sh.app.workspace_leave(&room(room_id), &ws(workspace_id)).await
}

#[tauri::command]
pub async fn workspace_finish(sh: Sh<'_>, room_id: String, workspace_id: String) -> Res<()> {
    sh.app.workspace_finish(&room(room_id), &ws(workspace_id)).await
}

#[tauri::command]
pub async fn workspace_close(sh: Sh<'_>, room_id: String, workspace_id: String) -> Res<()> {
    sh.app.workspace_close(&room(room_id), &ws(workspace_id)).await
}

#[tauri::command]
pub async fn workspace_patch(sh: Sh<'_>, room_id: String, artifact_id: String) -> Res<PatchText> {
    sh.app.workspace_patch(&room(room_id), &artifact_id).await
}
