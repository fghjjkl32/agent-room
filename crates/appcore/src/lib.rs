//! Everything the desktop app does, without Tauri (spec addendum §2.1): hosted rooms, joining,
//! the `serve` supervisor, queries, agent settings and notification decisions. The Tauri shell
//! only maps IPC commands and events onto this crate.

pub mod dto;
pub mod error;
pub mod hosted;
pub mod join;
pub mod notify;
pub mod queries;
pub mod rooms;
pub mod serve_sup;
pub mod settings;

pub use dto::*;
pub use error::AppError;

use hosted::{HostedRooms, NetCfg};
use join::Joins;
use member::{RoomClient, TokenStore};
use proto::RoomId;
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
            human_needed: cfg.human_needed.map(|rx| Arc::new(tokio::sync::Mutex::new(rx))),
        }
    }
}
