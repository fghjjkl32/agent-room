//! The menu bar icon (the tray on Windows) and its menu (spec addendum §7): open, one line per room, autostart, quit.

use crate::shell::{emit_navigate, quit_flow, set_autostart, show_main, Shell};
use appcore::RoomSummary;
use std::sync::Arc;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_autostart::ManagerExt;

const TRAY_ID: &str = "main";
const ROOM_PREFIX: &str = "room:";

fn build_menu(handle: &AppHandle, rooms: &[RoomSummary], autostart: bool) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(handle)?;
    menu.append(&MenuItem::with_id(handle, "open", "Agent Room 열기", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(handle)?)?;
    if !rooms.is_empty() {
        for r in rooms {
            menu.append(&MenuItem::with_id(handle, format!("{ROOM_PREFIX}{}", r.room_id), appcore::tray_room_label(r), true, None::<&str>)?)?;
        }
        menu.append(&PredefinedMenuItem::separator(handle)?)?;
    }
    menu.append(&CheckMenuItem::with_id(handle, "autostart", "로그인 시 자동 실행", true, autostart, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(handle, "quit", "완전히 종료", true, None::<&str>)?)?;
    Ok(menu)
}

fn autostart_enabled(handle: &AppHandle) -> bool {
    handle.autolaunch().is_enabled().unwrap_or(false)
}

fn on_menu_event(handle: &AppHandle, ev: MenuEvent) {
    match ev.id().as_ref() {
        "open" => handle.state::<Arc<Shell>>().reopen(handle),
        "autostart" => {
            let _ = set_autostart(handle, !autostart_enabled(handle));
            refresh(handle.clone());
        }
        "quit" => quit_flow(handle),
        id => {
            if let Some(room) = id.strip_prefix(ROOM_PREFIX) {
                // The chosen room wins over an older notification's screen.
                handle.state::<Arc<Shell>>().take_notice_route();
                show_main(handle);
                emit_navigate(handle, format!("room/{room}"));
            }
        }
    }
}

/// Creates the tray icon with a menu without rooms; [`refresh`] fills them in.
pub fn create(handle: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(handle, &[], autostart_enabled(handle))?;
    // macOS: a click opens the menu. Windows: a left click opens the window, the right click the menu.
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("Agent Room")
        .menu(&menu)
        .show_menu_on_left_click(!cfg!(windows))
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, e| {
            if cfg!(windows) && matches!(e, TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }) {
                let handle = tray.app_handle();
                handle.state::<Arc<Shell>>().reopen(handle);
            }
        })
        .build(handle)?;
    Ok(())
}

/// Rebuilds the menu with the current rooms and autostart state.
pub fn refresh(handle: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let shell = handle.state::<Arc<Shell>>().inner().clone();
        let rooms = shell.app.list_rooms().await;
        let autostart = autostart_enabled(&handle);
        if let (Some(tray), Ok(menu)) = (handle.tray_by_id(TRAY_ID), build_menu(&handle, &rooms, autostart)) {
            let _ = tray.set_menu(Some(menu));
        }
    });
}
