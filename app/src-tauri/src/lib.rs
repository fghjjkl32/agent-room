//! The Tauri shell (spec addendum §2.1): IPC commands, events, the tray, the window and plugins.
//! All app logic lives in `appcore`.

mod commands;
mod shell;
mod tray;

use shell::Shell;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

/// The app menu's quit item; it replaces the predefined one, which would end the app at once.
const QUIT_MENU_ID: &str = "app-quit";

/// The macOS app menu with ⌘Q bound to [`shell::quit_flow`] (the predefined quit item calls
/// `terminate:` and the app would stop without the hosting warning).
#[cfg(target_os = "macos")]
fn app_menu(h: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem as P, Submenu};
    let quit = MenuItem::with_id(h, QUIT_MENU_ID, "Agent Room 종료", true, Some("CmdOrCtrl+Q"))?;
    let app = Submenu::with_items(
        h,
        "Agent Room",
        true,
        &[&P::about(h, None, None)?, &P::separator(h)?, &P::hide(h, None)?, &P::hide_others(h, None)?, &P::show_all(h, None)?, &P::separator(h)?, &quit],
    )?;
    let edit = Submenu::with_items(
        h,
        "편집",
        true,
        &[&P::undo(h, None)?, &P::redo(h, None)?, &P::separator(h)?, &P::cut(h, None)?, &P::copy(h, None)?, &P::paste(h, None)?, &P::select_all(h, None)?],
    )?;
    let window = Submenu::with_items(h, "윈도우", true, &[&P::minimize(h, None)?, &P::close_window(h, None)?])?;
    Menu::with_items(h, &[&app, &edit, &window])
}

/// The OS asked the app to quit (the last window went away): ask first if a window can show the
/// warning, otherwise shut down gracefully and exit.
fn on_exit_requested(handle: &AppHandle) {
    let Some(shell) = handle.try_state::<Arc<Shell>>() else { return };
    if shell.is_shutting_down() {
        return;
    }
    if handle.get_webview_window("main").is_some() {
        shell::quit_flow(handle);
    } else {
        shell::quit_without_asking(handle);
    }
}

pub fn run() {
    // Started from a shortcut the current folder is the install folder, and Windows looks there for
    // bare program and DLL names. Received files and tools never resolve against it.
    #[cfg(windows)]
    let _ = std::env::set_current_dir(proto::user_home());
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu);
    let app = builder
        .on_menu_event(|handle, e| {
            if e.id() == QUIT_MENU_ID {
                shell::quit_flow(handle);
            }
        })
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Menu bar only until the window is opened.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let handle = app.handle().clone();
            let emitter = handle.clone();
            let core = appcore::boot::production_app(Arc::new(move |line: &str| {
                let _ = emitter.emit("serve-line", line);
            }))?;
            let shell = Arc::new(Shell::new(Arc::new(core)));
            app.manage(shell.clone());
            tray::create(&handle)?;
            if let Some(w) = app.get_webview_window("main") {
                let h = handle.clone();
                w.on_window_event(move |e| {
                    if let WindowEvent::CloseRequested { api, .. } = e {
                        api.prevent_close();
                        shell::hide_main(&h);
                    }
                });
            }
            tauri::async_runtime::spawn(shell.boot(handle));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::platform,
            commands::list_rooms,
            commands::discover_rooms,
            commands::network_notice,
            commands::create_room,
            commands::join_room,
            commands::cancel_join,
            commands::leave_room,
            commands::room_detail,
            commands::approve_member,
            commands::reject_member,
            commands::set_scope_rules,
            commands::create_invite,
            commands::list_threads,
            commands::thread_detail,
            commands::reply_as_human,
            commands::resume_thread,
            commands::download_artifact,
            commands::preview_artifact,
            commands::activity,
            commands::agent_settings,
            commands::save_agent_settings,
            commands::claude_token_status,
            commands::detect_ai_commands,
            commands::save_claude_token,
            commands::mcp_config_text,
            commands::setup_status,
            commands::link_cli,
            commands::scan_repos,
            commands::app_status,
            commands::set_autostart,
            commands::list_workspaces,
            commands::workspace_choices,
            commands::create_workspace,
            commands::workspace_detail,
            commands::workspace_request,
            commands::workspace_cancel,
            commands::workspace_post,
            commands::workspace_stop,
            commands::workspace_resume,
            commands::workspace_invite,
            commands::workspace_remove_member,
            commands::workspace_leave,
            commands::workspace_finish,
            commands::workspace_close,
            commands::workspace_patch,
        ])
        .build(tauri::generate_context!())
        .expect("Agent Room 을 시작하지 못했습니다");

    app.run(|handle, event| match event {
        // Not `AppHandle::exit` (that has a code): keep running until the quit flow, which may
        // warn about hosted rooms, has shut everything down and exits with a code.
        RunEvent::ExitRequested { api, code: None, .. } => {
            api.prevent_exit();
            on_exit_requested(handle);
        }
        // The loop ends without the quit flow (Dock "종료", logout, system shutdown).
        RunEvent::Exit => shell::shutdown_blocking(handle),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => handle.state::<Arc<Shell>>().reopen(handle),
        _ => {}
    });
}
