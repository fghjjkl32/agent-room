//! Rooms this PC runs (spec addendum §2.2, R4, R17). Each room lives in `<home>/hosted/<dir>/`;
//! `<home>/hosted.json` lists them with the port each last used so the app can reopen them all
//! after a restart.

use crate::AppError;
use host::HostHandle;
use member::IfaceAddr;
use proto::{Autonomy, Invite, MemberId, RoomId, ScopeRule};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Index file name inside the agent-room home.
pub const HOSTED_INDEX: &str = "hosted.json";
/// Folder under the agent-room home that holds one data folder per hosted room.
pub const HOSTED_DIR: &str = "hosted";

const NOT_HOST: &str = "이 PC 가 방장인 방이 아닙니다.";
/// How many ports above the first one to try before giving up.
const PORT_TRIES: u16 = 200;
/// How many times starting a room is retried on another port after a bind failure.
const START_TRIES: u32 = 5;

/// Network settings for hosting.
#[derive(Clone, Debug)]
pub struct NetCfg {
    /// Bind to `127.0.0.1` instead of the LAN address (tests).
    pub allow_loopback: bool,
    /// Advertise rooms on the local network.
    pub mdns: bool,
    /// First port to try for a new room (7420); `0` = any free port (tests).
    pub first_port: u16,
    /// Interfaces to pick the LAN address from; `None` = this machine's.
    pub ifaces: Option<Vec<IfaceAddr>>,
}

impl Default for NetCfg {
    fn default() -> Self {
        NetCfg { allow_loopback: false, mdns: true, first_port: cli::DEFAULT_HOST_PORT, ifaces: None }
    }
}

/// One line of `hosted.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HostedEntry {
    pub dir: String,
    pub port: u16,
    pub name: String,
    pub room_max: String,
}

/// The lowest port from `start` up that is neither the local MCP port nor in `used`.
pub fn next_port(start: u16, used: &[u16]) -> u16 {
    let mut p = start;
    while p == cli::DEFAULT_MCP_PORT || used.contains(&p) {
        p = p.saturating_add(1);
    }
    p
}

fn bindable(ip: IpAddr, port: u16) -> bool {
    std::net::TcpListener::bind((ip, port)).is_ok()
}

pub(crate) fn autonomy_text(a: Autonomy) -> &'static str {
    match a {
        Autonomy::A => "A",
        Autonomy::B => "B",
        Autonomy::C => "C",
    }
}

struct Open {
    dir: String,
    handle: HostHandle,
}

/// The hosted rooms of this PC and their running hosts.
pub struct HostedRooms {
    home: PathBuf,
    net: NetCfg,
    open: Mutex<HashMap<RoomId, Open>>,
    /// Data folders being reopened right now, so two reopens never open the same `host.db`.
    opening: Mutex<HashSet<String>>,
    /// Serialises reads and writes of `hosted.json`.
    index_lock: Mutex<()>,
}

impl HostedRooms {
    pub fn new(home: PathBuf, net: NetCfg) -> Self {
        HostedRooms { home, net, open: Mutex::new(HashMap::new()), opening: Mutex::new(HashSet::new()), index_lock: Mutex::new(()) }
    }

    fn index_path(&self) -> PathBuf {
        self.home.join(HOSTED_INDEX)
    }

    /// The entries in `hosted.json`; a missing file is an empty list.
    pub fn entries(&self) -> Result<Vec<HostedEntry>, AppError> {
        let _g = self.index_lock.lock().unwrap();
        read_index(&self.index_path())
    }

    fn update_index(&self, f: impl FnOnce(&mut Vec<HostedEntry>)) -> Result<(), AppError> {
        let _g = self.index_lock.lock().unwrap();
        let path = self.index_path();
        let mut entries = read_index(&path)?;
        f(&mut entries);
        write_index(&self.home, &path, &entries)
    }

    fn bind_ip(&self) -> Result<IpAddr, AppError> {
        let ifaces = self.net.ifaces.clone().unwrap_or_else(member::local_ifaces);
        Ok(cli::host_bind_ip(self.net.allow_loopback, &ifaces)?)
    }

    /// `preferred` when it can be bound, otherwise the next free port from `first_port` that no
    /// other hosted room uses (R17). `0` lets the OS choose.
    fn pick_port(&self, ip: IpAddr, preferred: Option<u16>, used: &[u16]) -> Result<u16, AppError> {
        if let Some(p) = preferred.filter(|p| *p != 0 && bindable(ip, *p)) {
            return Ok(p);
        }
        if self.net.first_port == 0 {
            return Ok(0);
        }
        let mut tried: Vec<u16> = used.to_vec();
        tried.extend(preferred);
        for _ in 0..PORT_TRIES {
            let p = next_port(self.net.first_port, &tried);
            if bindable(ip, p) {
                return Ok(p);
            }
            tried.push(p);
        }
        Err(AppError::msg(format!("방에 쓸 빈 포트를 찾지 못했습니다 ({}번부터 {PORT_TRIES}개를 확인했습니다).", self.net.first_port)))
    }

    /// Picks a port and starts the room on it; when the bind fails anyway (the port was taken
    /// between the check and the bind) the next free port is tried, a few times.
    #[allow(clippy::too_many_arguments)]
    async fn start_on_free_port(&self, data_dir: &Path, ip: IpAddr, preferred: Option<u16>, used: &[u16], name: &str, room_max: Autonomy, rules: &[ScopeRule]) -> Result<HostHandle, AppError> {
        let mut used = used.to_vec();
        let mut preferred = preferred;
        let mut attempt = 0;
        loop {
            let port = self.pick_port(ip, preferred, &used)?;
            match cli::start_room(data_dir.to_path_buf(), ip, port, name.to_string(), room_max, rules.to_vec(), self.net.mdns).await {
                Ok(h) => return Ok(h),
                Err(e) => {
                    attempt += 1;
                    if port == 0 || attempt >= START_TRIES {
                        return Err(e.into());
                    }
                    used.push(port);
                    preferred = None;
                }
            }
        }
    }

    fn other_ports(&self, except_dir: Option<&str>) -> Result<Vec<u16>, AppError> {
        Ok(self.entries()?.into_iter().filter(|e| Some(e.dir.as_str()) != except_dir).map(|e| e.port).collect())
    }

    /// Opens a new room on this PC, records it in `hosted.json` and returns a first invite.
    pub async fn create(&self, name: &str, room_max: Autonomy, rules: &[String]) -> Result<(RoomId, Invite), AppError> {
        let rules = parse_rules(rules)?;
        let ip = self.bind_ip()?;
        let dir = format!("room-{}", RoomId::new());
        let data_dir = self.home.join(HOSTED_DIR).join(&dir);
        let handle = match self.start_on_free_port(&data_dir, ip, None, &self.other_ports(None)?, name, room_max, &rules).await {
            Ok(h) => h,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&data_dir);
                return Err(e);
            }
        };
        let entry = HostedEntry { dir: dir.clone(), port: handle.addr.port(), name: handle.room_name().to_string(), room_max: autonomy_text(room_max).into() };
        if let Err(e) = self.update_index(|v| v.push(entry)) {
            handle.shutdown().await;
            let _ = std::fs::remove_dir_all(&data_dir);
            return Err(e);
        }
        let id = handle.room_id().clone();
        let invite = handle.create_invite();
        self.open.lock().unwrap().insert(id.clone(), Open { dir, handle });
        Ok((id, invite))
    }

    /// Reopens every room in `hosted.json` that is not open yet: on its stored port when free,
    /// otherwise on the next free one (the index is rewritten). Returns each room's name with
    /// its id or the error.
    pub async fn reopen_all(&self) -> Vec<(String, Result<RoomId, AppError>)> {
        let entries = match self.entries() {
            Ok(e) => e,
            Err(e) => return vec![(String::new(), Err(e))],
        };
        let mut out = Vec::new();
        for entry in entries {
            // Check and reserve under one lock so a concurrent call skips this room.
            {
                let open = self.open.lock().unwrap();
                let mut opening = self.opening.lock().unwrap();
                if open.values().any(|o| o.dir == entry.dir) || !opening.insert(entry.dir.clone()) {
                    continue;
                }
            }
            let res = self.reopen(&entry).await;
            self.opening.lock().unwrap().remove(&entry.dir);
            out.push((entry.name.clone(), res));
        }
        out
    }

    async fn reopen(&self, entry: &HostedEntry) -> Result<RoomId, AppError> {
        let data_dir = self.home.join(HOSTED_DIR).join(&entry.dir);
        if !data_dir.join("host.db").exists() {
            return Err(AppError::msg(format!("방 '{}' 의 저장 폴더가 없습니다: {}", entry.name, data_dir.display())));
        }
        let room_max = cli::parse_autonomy(&entry.room_max)?;
        let ip = self.bind_ip()?;
        let used = self.other_ports(Some(&entry.dir))?;
        let handle = self.start_on_free_port(&data_dir, ip, Some(entry.port), &used, &entry.name, room_max, &[]).await?;
        let bound = handle.addr.port();
        let id = handle.room_id().clone();
        if bound != entry.port {
            let dir = entry.dir.clone();
            if let Err(e) = self.update_index(|v| v.iter_mut().filter(|e| e.dir == dir).for_each(|e| e.port = bound)) {
                handle.shutdown().await;
                return Err(e);
            }
            // This PC's own member entry for the room must follow the room to its new address.
            if let Ok(saved) = member::load_saved_rooms(&self.home) {
                for mut r in saved.into_iter().filter(|r| r.room_id == id) {
                    r.addr = handle.addr.ip();
                    r.port = bound;
                    let _ = member::save_room(&self.home, &r);
                }
            }
        }
        self.open.lock().unwrap().insert(id.clone(), Open { dir: entry.dir.clone(), handle });
        Ok(id)
    }

    /// How many hosted rooms are running.
    pub fn count(&self) -> usize {
        self.open.lock().unwrap().len()
    }

    /// Ids of the running hosted rooms.
    pub fn room_ids(&self) -> Vec<RoomId> {
        self.open.lock().unwrap().keys().cloned().collect()
    }

    pub fn is_host(&self, room: &RoomId) -> bool {
        self.open.lock().unwrap().contains_key(room)
    }

    /// Runs `f` on the running host of `room`; errors when this PC does not host it.
    pub fn with<R>(&self, room: &RoomId, f: impl FnOnce(&HostHandle) -> R) -> Result<R, AppError> {
        let open = self.open.lock().unwrap();
        let o = open.get(room).ok_or_else(|| AppError::msg(NOT_HOST))?;
        Ok(f(&o.handle))
    }

    pub fn approve(&self, room: &RoomId, member: &MemberId) -> Result<(), AppError> {
        Ok(self.with(room, |h| h.approve(member))??)
    }

    pub fn reject(&self, room: &RoomId, member: &MemberId) -> Result<(), AppError> {
        Ok(self.with(room, |h| h.reject(member))??)
    }

    /// A new single-use invite code for `room`.
    pub fn create_invite(&self, room: &RoomId) -> Result<String, AppError> {
        self.with(room, |h| h.create_invite().encode())
    }

    /// Replaces the room's work-scope rules; an unreadable rule is an error and changes nothing.
    /// Returns the rules now in effect.
    pub fn set_scope(&self, room: &RoomId, rules: &[String]) -> Result<Vec<String>, AppError> {
        let parsed = parse_rules(rules)?;
        self.with(room, |h| -> Result<Vec<String>, AppError> {
            h.set_scope_rules(parsed)?;
            Ok(h.scope_rules()?.iter().map(|r| cli::rule_text(r).to_string()).collect())
        })?
    }

    /// Stops every running hosted room (they stay in `hosted.json`).
    pub async fn shutdown_all(&self) {
        let open: Vec<Open> = self.open.lock().unwrap().drain().map(|(_, o)| o).collect();
        for o in open {
            o.handle.shutdown().await;
        }
    }
}

fn parse_rules(rules: &[String]) -> Result<Vec<ScopeRule>, AppError> {
    rules.iter().filter(|r| !r.trim().is_empty()).map(|r| cli::parse_rule(r.trim()).map_err(AppError::from)).collect()
}

fn read_index(path: &Path) -> Result<Vec<HostedEntry>, AppError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| AppError::msg(format!("{HOSTED_INDEX} 을 읽지 못했습니다: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(AppError::msg(format!("{HOSTED_INDEX} 을 읽지 못했습니다: {e}"))),
    }
}

fn write_index(home: &Path, path: &Path, entries: &[HostedEntry]) -> Result<(), AppError> {
    let fail = |e: &dyn std::fmt::Display| AppError::msg(format!("{HOSTED_INDEX} 을 저장하지 못했습니다: {e}"));
    std::fs::create_dir_all(home).map_err(|e| fail(&e))?;
    let tmp = home.join(format!("{HOSTED_INDEX}.tmp"));
    let bytes = serde_json::to_vec_pretty(entries).map_err(|e| fail(&e))?;
    std::fs::write(&tmp, bytes).map_err(|e| fail(&e))?;
    std::fs::rename(&tmp, path).map_err(|e| fail(&e))
}
