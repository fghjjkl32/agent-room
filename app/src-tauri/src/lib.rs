//! The Tauri shell (spec addendum §2.1): IPC commands, events, the tray, the window and plugins.
//! All app logic lives in `appcore`.

mod commands;
mod shell;
mod tray;

use shell::Shell;
use std::sync::Arc;
use tauri::{Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

pub fn run() {
    let app = tauri::Builder::default()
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
            commands::save_claude_token,
            commands::mcp_config_text,
            commands::app_status,
            commands::set_autostart,
        ])
        .build(tauri::generate_context!())
        .expect("Agent Room 을 시작하지 못했습니다");

    app.run(|handle, event| match event {
        // Closing the last window keeps the app in the menu bar; only "완전히 종료" exits.
        RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => handle.state::<Arc<Shell>>().reopen(handle),
        _ => {}
    });
}
