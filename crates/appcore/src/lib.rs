//! Everything the desktop app does, without Tauri (spec addendum §2.1): hosted rooms, joining,
//! the `serve` supervisor, queries, agent settings and notification decisions. The Tauri shell
//! only maps IPC commands and events onto this crate.

pub mod boot;
pub mod dto;
pub mod error;
pub mod hosted;
pub mod join;
pub mod notify;
pub mod ops;
pub mod queries;
pub mod repos;
pub mod rooms;
pub mod serve_sup;
pub mod settings;
pub mod setup;
pub mod workspaces;

pub use dto::*;
pub use error::AppError;
pub use proto::{MemberId, RoomId, TaskId, WorkspaceId};
pub use workspaces::workspace_view;

use hosted::{HostedRooms, NetCfg};
use join::Joins;
use member::{RoomClient, TokenStore};
use serve_sup::ServeSupervisor;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the app is built from (production: the CLI's home, `cli::token_store`, LAN hosting and
/// `~/AgentRoom/받은 파일/`).
pub struct AppConfig {
    pub home: PathBuf,
    pub tokens: Arc<dyn TokenStore>,
    pub net: NetCfg,
    /// Where downloaded artifacts are saved.
    pub download_dir: PathBuf,
    /// The receiving end of the `human_needed` sender the `serve` options carry.
    pub human_needed: Option<tokio::sync::mpsc::UnboundedReceiver<runner::HumanNeeded>>,
}

/// The app's state: hosted rooms, joins in progress, the `serve` supervisor and one member
/// connection per joined room for the screens' queries (R16).
pub struct App {
    pub home: PathBuf,
    pub tokens: Arc<dyn TokenStore>,
    pub hosted: HostedRooms,
    pub joins: Joins,
    pub serve: ServeSupervisor,
    pub download_dir: PathBuf,
    clients: Mutex<HashMap<RoomId, RoomClient>>,
    /// Shared by successive event bridges so a notice is never shown twice.
    decider: Arc<Mutex<notify::Decider>>,
    /// The last snapshot of each shared workspace, for working out its notices.
    ws_last: notify::WsLast,
    human_needed: Option<notify::HumanRx>,
}

impl App {
    pub fn new(cfg: AppConfig, serve: ServeSupervisor) -> App {
        let allow_loopback = cfg.net.allow_loopback;
        App {
            hosted: HostedRooms::new(cfg.home.clone(), cfg.net),
            joins: Joins::new(cfg.home.clone(), cfg.tokens.clone(), allow_loopback),
            home: cfg.home,
            tokens: cfg.tokens,
            serve,
            download_dir: cfg.download_dir,
            clients: Mutex::new(HashMap::new()),
            decider: Arc::default(),
            ws_last: Arc::default(),
            human_needed: cfg.human_needed.map(|rx| Arc::new(tokio::sync::Mutex::new(rx))),
        }
    }
}

/// The warning shown before quitting while this PC hosts rooms (spec addendum §7); none when it
/// hosts no room.
pub fn quit_warning(hosted: usize) -> Option<String> {
    (hosted > 0).then(|| format!("이 PC가 방장인 방 {hosted}개가 멈춥니다. 종료할까요?"))
}

/// One room line of the tray menu: its name and connection state.
pub fn tray_room_label(room: &RoomSummary) -> String {
    let state = match room.connected.as_str() {
        "online" => "연결됨",
        "connecting" => "연결 중",
        _ => "연결 끊김",
    };
    format!("{} · {state}", room.name)
}

#[cfg(test)]
mod shell_text_tests {
    use super::*;

    #[test]
    fn quit_warning_text() {
        assert_eq!(quit_warning(0), None);
        assert_eq!(quit_warning(2).as_deref(), Some("이 PC가 방장인 방 2개가 멈춥니다. 종료할까요?"));
    }

    #[test]
    fn tray_room_label_shows_state() {
        let mut r = RoomSummary { room_id: "r1".into(), name: "웹팀".into(), is_host: false, connected: "online".into(), member_count: 2, pending_count: 0 };
        assert_eq!(tray_room_label(&r), "웹팀 · 연결됨");
        r.connected = "offline".into();
        assert_eq!(tray_room_label(&r), "웹팀 · 연결 끊김");
        r.connected = "connecting".into();
        assert_eq!(tray_room_label(&r), "웹팀 · 연결 중");
    }
}
