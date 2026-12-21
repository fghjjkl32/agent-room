//! The shell's state and its OS side: the event bridge mapped to IPC events and notifications,
//! showing and hiding the window, quitting and autostart (spec addendum §4, §6, §7).

use appcore::notify::{Bridge, Notice, UiEvent};
use appcore::{App, AppError, JoinProgress};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::async_runtime::Mutex as AsyncMutex;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;

pub struct Shell {
    pub app: Arc<App>,
    bridge: AsyncMutex<Option<Bridge>>,
    /// Where the last notification points; opened when the app is brought back from the tray.
    last_notice_route: Mutex<Option<String>>,
    /// Set once the graceful shutdown has started, so it runs only once.
    shutting_down: AtomicBool,
}

/// How often the Claude run token file is checked.
const TOKEN_POLL: Duration = Duration::from_secs(2);

/// How long the graceful shutdown may take before the app exits anyway.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct MemberPendingPayload {
    room_id: String,
    member_id: String,
    name: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ThreadUpdatedPayload {
    room_id: String,
    task_id: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct WorkspaceUpdatedPayload {
    room_id: String,
    workspace_id: String,
    seq: u64,
}

#[derive(Serialize, Clone)]
struct NavigatePayload {
    route: String,
}

pub fn emit_navigate(app: &AppHandle, route: String) {
    let _ = app.emit("navigate", NavigatePayload { route });
}

/// The screen a notice points at: a workspace's screen wins over a thread's (the workspace's
/// items are threads too, but their screen is the workspace).
fn notice_route(n: &Notice) -> String {
    match (&n.room, &n.workspace, &n.task) {
        (Some(r), Some(w), _) => format!("workspace/{}/{}", r.0, w.0),
        (Some(r), None, Some(t)) => format!("thread/{}/{}", r.0, t.0),
        (Some(r), None, None) => format!("room/{}", r.0),
        _ => "rooms".into(),
    }
}

impl Shell {
    pub fn new(app: Arc<App>) -> Self {
        Shell { app, bridge: AsyncMutex::new(None), last_notice_route: Mutex::new(None), shutting_down: AtomicBool::new(false) }
    }

    /// Opens the hosted rooms, starts `serve` and the event bridge.
    pub async fn boot(self: Arc<Self>, handle: AppHandle) {
        let note = self.app.serve.line_sink();
        for (name, res) in self.app.hosted.reopen_all().await {
            if let Err(e) = res {
                note(&format!("'{name}' 방을 다시 열지 못했습니다: {}", e.message));
            }
        }
        // Quit while the rooms were reopening: `serve` must not start after shutdown stopped it.
        if self.is_shutting_down() {
            return;
        }
        if let Err(e) = self.app.serve.start().await {
            note(&format!("러너를 시작하지 못했습니다: {}", e.message));
        }
        self.respawn_bridge(&handle).await;
        tauri::async_runtime::spawn(self.clone().watch_claude_token(handle.clone()));
        self.rooms_changed(handle);
    }

    /// The Claude run token can be saved from outside the app (`agent-room claude-login`, or
    /// Claude Code following the copied setup prompt). `serve` decides at start whether Claude
    /// capabilities are registered, so a change restarts it, and the screens are told
    /// (`setup-changed`) so 처음 설정 shows 저장됨 without a restart of the app.
    async fn watch_claude_token(self: Arc<Self>, handle: AppHandle) {
        let mut saved = appcore::settings::claude_token_saved(&self.app.home);
        loop {
            tokio::time::sleep(TOKEN_POLL).await;
            if self.is_shutting_down() {
                return;
            }
            let now = appcore::settings::claude_token_saved(&self.app.home);
            if now != saved {
                saved = now;
                let _ = handle.emit("setup-changed", ());
                self.clone().memberships_changed(handle.clone());
            }
        }
    }

    async fn respawn_bridge(self: &Arc<Self>, handle: &AppHandle) {
        let mut slot = self.bridge.lock().await;
        // Stop the old listeners first so no event is handled twice.
        slot.take();
        let (h1, h2, me) = (handle.clone(), handle.clone(), self.clone());
        let on_notice = Arc::new(move |n: Notice| me.notify(&h1, n));
        let me = self.clone();
        let on_ui = Arc::new(move |e: UiEvent| me.ui_event(&h2, e));
        *slot = Some(self.app.spawn_bridge(on_notice, on_ui).await);
    }

    fn notify(&self, handle: &AppHandle, n: Notice) {
        let _ = handle.notification().builder().title(&n.title).body(&n.body).show();
        let route = notice_route(&n);
        *self.last_notice_route.lock().unwrap() = Some(route.clone());
        // The open window is left alone; a hidden one shows the notice's screen when reopened.
        let visible = handle.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false);
        if !visible {
            emit_navigate(handle, route);
        }
    }

    fn ui_event(self: &Arc<Self>, handle: &AppHandle, e: UiEvent) {
        match e {
            UiEvent::RoomsChanged => self.clone().rooms_changed(handle.clone()),
            UiEvent::MemberPending { room, member_id, name } => {
                let _ = handle.emit("member-pending", MemberPendingPayload { room_id: room.0, member_id: member_id.0, name });
            }
            UiEvent::ThreadUpdated { room, task } => {
                let _ = handle.emit("thread-updated", ThreadUpdatedPayload { room_id: room.0, task_id: task.0 });
            }
            UiEvent::WorkspaceUpdated { room, workspace, seq } => {
                let _ = handle.emit("workspace-updated", WorkspaceUpdatedPayload { room_id: room.0, workspace_id: workspace.0, seq });
            }
        }
    }

    /// Tells the screens and rebuilds the tray menu.
    pub fn rooms_changed(self: Arc<Self>, handle: AppHandle) {
        let _ = handle.emit("rooms-changed", ());
        crate::tray::refresh(handle);
    }

    /// After a join, leave, new room or settings change: restart `serve` (R6) and the bridge so
    /// the rooms are picked up.
    pub fn memberships_changed(self: Arc<Self>, handle: AppHandle) {
        tauri::async_runtime::spawn(async move {
            // A restart after shutdown would leave `serve` running past quit.
            if self.is_shutting_down() {
                return;
            }
            if let Err(e) = self.app.serve.restart().await {
                (self.app.serve.line_sink())(&format!("러너를 다시 시작하지 못했습니다: {}", e.message));
            }
            self.respawn_bridge(&handle).await;
            self.rooms_changed(handle);
        });
    }

    /// Forwards join progress to the screens; an approved join restarts `serve`.
    pub fn join_sink(self: Arc<Self>, handle: AppHandle) -> appcore::join::ProgressSink {
        Arc::new(move |p: JoinProgress| {
            let approved = p.stage == "approved";
            let _ = handle.emit("join-progress", p);
            if approved {
                self.clone().memberships_changed(handle.clone());
            }
        })
    }

    /// Brings the window back from the tray, on the last notification's screen if there was one.
    pub fn reopen(&self, handle: &AppHandle) {
        show_main(handle);
        if let Some(route) = self.take_notice_route() {
            emit_navigate(handle, route);
        }
    }

    /// The last notification's screen, cleared so it cannot redirect a later window opening.
    pub fn take_notice_route(&self) -> Option<String> {
        self.last_notice_route.lock().unwrap().take()
    }

    /// Whether the graceful shutdown has started.
    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    /// Stops the bridge, `serve` and every hosted room, giving up after [`SHUTDOWN_WAIT`].
    /// Only the first call does anything.
    pub async fn shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let work = async {
            self.bridge.lock().await.take();
            self.app.serve.stop().await;
            self.app.hosted.shutdown_all().await;
        };
        if tokio::time::timeout(SHUTDOWN_WAIT, work).await.is_err() {
            (self.app.serve.line_sink())("종료 정리가 5초 안에 끝나지 않아 그대로 종료합니다.");
        }
    }
}

#[cfg(target_os = "macos")]
fn set_dock_visible(handle: &AppHandle, visible: bool) {
    let policy = if visible { tauri::ActivationPolicy::Regular } else { tauri::ActivationPolicy::Accessory };
    let _ = handle.set_activation_policy(policy);
}

#[cfg(not(target_os = "macos"))]
fn set_dock_visible(_handle: &AppHandle, _visible: bool) {}

pub fn show_main(handle: &AppHandle) {
    set_dock_visible(handle, true);
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The close button only hides the window; rooms and `serve` keep running.
pub fn hide_main(handle: &AppHandle) {
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.hide();
    }
    set_dock_visible(handle, false);
}

pub fn set_autostart(handle: &AppHandle, enabled: bool) -> Result<(), AppError> {
    let al = handle.autolaunch();
    let res = if enabled { al.enable() } else { al.disable() };
    res.map_err(|e| AppError::msg(format!("로그인 시 자동 실행을 바꾸지 못했습니다: {e}")))
}

/// "완전히 종료": warns when this PC hosts rooms, then stops `serve` and every hosted room.
pub fn quit_flow(handle: &AppHandle) {
    let shell = handle.state::<Arc<Shell>>().inner().clone();
    let h = handle.clone();
    match appcore::quit_warning(shell.app.hosted.count()) {
        None => quit_now(h, shell),
        Some(text) => {
            show_main(handle);
            handle
                .dialog()
                .message(text)
                .title("Agent Room")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom("종료".into(), "취소".into()))
                .show(move |ok| {
                    if ok {
                        quit_now(h, shell);
                    }
                });
        }
    }
}

fn quit_now(handle: AppHandle, shell: Arc<Shell>) {
    tauri::async_runtime::spawn(async move {
        shell.shutdown().await;
        handle.exit(0);
    });
}

/// The OS asked the app to quit with no window to ask in (the last window is gone): shut down
/// gracefully without a dialog, then exit.
pub fn quit_without_asking(handle: &AppHandle) {
    let shell = handle.state::<Arc<Shell>>().inner().clone();
    quit_now(handle.clone(), shell);
}

/// The event loop is ending without [`quit_now`] (Dock "종료", logout, system shutdown):
/// finish the graceful shutdown here, on the main thread, within [`SHUTDOWN_WAIT`].
pub fn shutdown_blocking(handle: &AppHandle) {
    let Some(shell) = handle.try_state::<Arc<Shell>>().map(|s| s.inner().clone()) else { return };
    if !shell.is_shutting_down() {
        tauri::async_runtime::block_on(shell.shutdown());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appcore::{RoomId, TaskId, WorkspaceId};

    fn notice(task: Option<&str>, workspace: Option<&str>) -> Notice {
        Notice {
            kind: "workspace_done",
            title: String::new(),
            body: String::new(),
            room: Some(RoomId("r1".into())),
            task: task.map(|t| TaskId(t.into())),
            workspace: workspace.map(|w| WorkspaceId(w.into())),
        }
    }

    #[test]
    fn workspace_notice_opens_the_workspace_screen() {
        assert_eq!(notice_route(&notice(Some("t1"), Some("w1"))), "workspace/r1/w1");
        assert_eq!(notice_route(&notice(None, Some("w1"))), "workspace/r1/w1");
        assert_eq!(notice_route(&notice(Some("t1"), None)), "thread/r1/t1");
        assert_eq!(notice_route(&notice(None, None)), "room/r1");
    }

    #[test]
    fn workspace_updated_payload_is_camel_case() {
        let json = serde_json::to_value(WorkspaceUpdatedPayload { room_id: "r".into(), workspace_id: "w".into(), seq: 7 }).unwrap();
        assert_eq!(json, serde_json::json!({ "roomId": "r", "workspaceId": "w", "seq": 7 }));
    }
}
