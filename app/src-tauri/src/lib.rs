//! The Tauri shell (spec addendum §2.1): plugins and the window. All app logic lives in `appcore`.

use tauri_plugin_autostart::MacosLauncher;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_dialog::init())
        .run(tauri::generate_context!())
        .expect("Agent Room 을 시작하지 못했습니다");
}
