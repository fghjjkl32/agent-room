pub mod api;
pub mod artifacts;
pub mod mdns;
pub mod queue;
pub mod store;
pub mod threads;
pub mod tls;
mod workspaces;

use anyhow::{Context, Result};
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use proto::{AgentInfo, AgentStatus, Autonomy, Event, Invite, MemberId, RoomId, ScopeRule};
pub use queue::{LEASE_MS, SWEEP_INTERVAL};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
pub use store::RoomOpened;
use store::Store;
use tokio::sync::broadcast;

/// Invites stay valid for a day.
const INVITE_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// Source of "now" (unix milliseconds); injected so tests can move time.
pub trait Clock: std::fmt::Debug + Send + Sync {
    fn now_ms(&self) -> i64;
}

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        now_ms()
    }
}

/// A clock that only moves when told to.
#[derive(Debug)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(start_ms: i64) -> Self {
        Self(AtomicI64::new(start_ms))
    }

    pub fn starting_now() -> Self {
        Self::new(now_ms())
    }

    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Who an event is for. `Members` events only reach the named members' sockets.
#[derive(Debug, Clone)]
pub enum Audience {
    All,
    Members(Vec<MemberId>),
}

#[derive(Debug, Clone)]
pub(crate) struct Envelope {
    pub(crate) audience: Audience,
    pub(crate) event: Event,
}

/// Receiver of every event on the bus (owner view; ignores audiences).
pub struct Subscription(broadcast::Receiver<Envelope>);

impl Subscription {
    pub async fn recv(&mut self) -> Result<Event, broadcast::error::RecvError> {
        self.0.recv().await.map(|e| e.event)
    }
}

/// Keepalive of member event sockets.
#[derive(Debug, Clone, Copy)]
pub struct WsTiming {
    /// The host pings every member socket this often (members answer with a pong).
    pub ping_every: std::time::Duration,
    /// No frame from the member for this long → the socket is dead (members ping every 20 s and
    /// answer our pings), so it is closed and the member stops counting as online.
    pub idle_timeout: std::time::Duration,
    /// Longest wait for one frame to be sent; a member that stopped reading is dropped.
    pub send_timeout: std::time::Duration,
}

impl Default for WsTiming {
    fn default() -> Self {
        use std::time::Duration;
        Self { ping_every: Duration::from_secs(20), idle_timeout: Duration::from_secs(60), send_timeout: Duration::from_secs(10) }
    }
}

#[derive(Debug, Clone)]
pub struct HostConfig {
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub room_name: String,
    pub room_max: Autonomy,
    pub thread_cap: u32,
    /// Largest accepted artifact upload, in bytes.
    pub artifact_max_bytes: u64,
    pub clock: Arc<dyn Clock>,
    /// Announce the room over mDNS. Off by default so tests never touch the network; the CLI
    /// turns it on for real use.
    pub advertise_mdns: bool,
    /// Address put in invites and mDNS records. `None` = the bound address. Set it when binding
    /// to `0.0.0.0` so invites carry a concrete, reachable LAN IP (R15).
    pub advertise_addr: Option<IpAddr>,
    /// Keepalive of member event sockets.
    pub ws: WsTiming,
}

impl HostConfig {
    /// Defaults: room max `A`, thread cap 20, artifact limit 200 MB.
    pub fn new(data_dir: PathBuf, bind: SocketAddr, room_name: String) -> Self {
        Self { data_dir, bind, room_name, room_max: Autonomy::A, thread_cap: 20, artifact_max_bytes: 200 * 1024 * 1024, clock: Arc::new(SystemClock), advertise_mdns: false, advertise_addr: None, ws: WsTiming::default() }
    }
}

/// Snapshot bytes per workspace with the `seq` they were built for.
pub(crate) type WsCache = HashMap<proto::WorkspaceId, (u64, Arc<Vec<u8>>)>;

/// Shared server state. Handlers and the owner API both go through it.
pub struct HostState {
    pub(crate) store: Mutex<Store>,
    pub(crate) room_id: RoomId,
    pub(crate) room_name: String,
    pub(crate) room_max: Autonomy,
    pub(crate) thread_cap: u32,
    pub(crate) data_dir: PathBuf,
    pub(crate) artifact_max_bytes: u64,
    pub(crate) events: broadcast::Sender<Envelope>,
    pub(crate) clock: Arc<dyn Clock>,
    /// Freshly issued tokens, held in memory until the member's next poll collects them.
    pub(crate) undelivered: Mutex<HashMap<MemberId, String>>,
    /// Open `/v1/events` sockets per member; a member is online while this is above zero.
    pub(crate) connections: Mutex<HashMap<MemberId, usize>>,
    /// Serialized snapshot of each shared workspace, keyed by the `seq` it was built for. Only
    /// touched while holding `store`, so one `seq` always maps to one byte string.
    pub(crate) ws_cache: Mutex<WsCache>,
    /// Flipped to `true` on shutdown so open `/v1/events` sockets close.
    pub(crate) closing: tokio::sync::watch::Sender<bool>,
    pub(crate) ws: WsTiming,
    /// Address handed out in invites.
    addr: SocketAddr,
    fingerprint: [u8; 32],
}

impl HostState {
    pub(crate) fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Puts an event on the bus; having no subscribers is fine.
    pub(crate) fn publish(&self, audience: Audience, event: Event) {
        let _ = self.events.send(Envelope { audience, event });
    }

    /// All agents with presence: `Busy` while holding a claim, else `Online` while the member's
    /// WebSocket is connected, else `Offline`.
    pub(crate) fn agents_with_status(&self) -> Result<Vec<AgentInfo>> {
        let mut agents = self.store.lock().unwrap().agents()?;
        let connections = self.connections.lock().unwrap();
        let store = self.store.lock().unwrap();
        for a in &mut agents {
            a.status = if store.agent_has_claim(&a.id)? {
                AgentStatus::Busy
            } else if connections.get(&a.member_id).is_some_and(|n| *n > 0) {
                AgentStatus::Online
            } else {
                AgentStatus::Offline
            };
        }
        Ok(agents)
    }
}

/// A member as the owner sees it (desktop app member list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSummary {
    pub id: MemberId,
    pub name: String,
    /// `"pending"` or `"approved"`.
    pub status: String,
    /// True while the member has an open `/v1/events` connection.
    pub online: bool,
}

pub struct HostHandle {
    pub addr: SocketAddr,
    pub fingerprint: [u8; 32],
    /// Whether the room was created now or reopened from the data folder.
    pub opened: RoomOpened,
    state: Arc<HostState>,
    control: Handle<SocketAddr>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    sweeper: tokio::task::JoinHandle<()>,
    /// Kept alive while the host runs; dropping withdraws the mDNS record.
    _mdns: Option<mdns::Advertiser>,
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 random bytes, base64url.
pub(crate) fn random_secret() -> String {
    let mut b = [0u8; 32];
    rand::fill(&mut b[..]);
    URL_SAFE_NO_PAD.encode(b)
}

pub async fn start_host(cfg: HostConfig) -> Result<HostHandle> {
    std::fs::create_dir_all(cfg.data_dir.join("artifacts"))?;
    let (tls_cfg, fingerprint) = tls::load_or_create_cert(&cfg.data_dir)?;
    let mut store = Store::open(&cfg.data_dir.join("host.db"))?;
    let (room, opened) = store.ensure_room(&cfg.room_name, cfg.room_max, cfg.thread_cap, cfg.clock.now_ms())?;

    let listener = std::net::TcpListener::bind(cfg.bind).with_context(|| format!("bind {}", cfg.bind))?;
    listener.set_nonblocking(true)?;
    let bound = listener.local_addr()?;
    let addr = SocketAddr::new(cfg.advertise_addr.unwrap_or(bound.ip()), bound.port());

    let (events, _) = broadcast::channel(256);
    let state = Arc::new(HostState {
        store: Mutex::new(store),
        room_id: room.id,
        room_name: room.name,
        room_max: room.room_max,
        thread_cap: room.thread_cap,
        data_dir: cfg.data_dir.clone(),
        artifact_max_bytes: cfg.artifact_max_bytes,
        events,
        clock: cfg.clock.clone(),
        undelivered: Mutex::new(HashMap::new()),
        connections: Mutex::new(HashMap::new()),
        ws_cache: Mutex::new(HashMap::new()),
        closing: tokio::sync::watch::Sender::new(false),
        ws: cfg.ws,
        addr,
        fingerprint,
    });

    // Claims left over from a previous run are requeued before anyone can see them as held.
    queue::sweep(&state)?;
    // Presence is not stored: the snapshot of an open workspace now differs from the one cached
    // for the same `seq` before the restart, so every open workspace gets a new `seq`.
    state.store.lock().unwrap().bump_open_workspaces()?;

    let control = Handle::new();
    let server = axum_server::from_tcp_rustls(listener, RustlsConfig::from_config(Arc::new(tls_cfg)))?
        .handle(control.clone());
    let app = api::router(state.clone());
    let task = tokio::spawn(async move { server.serve(app.into_make_service()).await });
    control.listening().await.context("server failed to start listening")?;

    let sweeper = tokio::spawn(queue::sweeper(state.clone()));

    // Discovery is a convenience: failing to advertise must not stop the room.
    let advertiser = if cfg.advertise_mdns {
        mdns::Advertiser::start(&state.room_name, state.room_id.as_str(), addr).map_err(|e| eprintln!("mDNS advertise failed: {e}")).ok()
    } else {
        None
    };

    Ok(HostHandle { addr: bound, fingerprint, opened, state, control, task, sweeper, _mdns: advertiser })
}

impl HostHandle {
    /// Subscribes to the host's event bus.
    pub fn subscribe(&self) -> Subscription {
        Subscription(self.state.events.subscribe())
    }

    /// Creates a single-use invite pointing at the advertised address (default: the bound one).
    pub fn create_invite(&self) -> Invite {
        let secret = random_secret();
        let now = self.state.now();
        self.state
            .store
            .lock()
            .unwrap()
            .insert_invite(&self.state.room_id, &sha256_hex(&secret), now, now + INVITE_TTL_MS)
            .expect("insert invite");
        Invite {
            addr: self.state.addr.ip(),
            port: self.state.addr.port(),
            secret,
            fingerprint: self.state.fingerprint,
            room_name: self.state.room_name.clone(),
        }
    }

    /// Approves a pending member and issues their bearer token (delivered on their next poll).
    pub fn approve(&self, member: &MemberId) -> Result<()> {
        let token = random_secret();
        self.state.store.lock().unwrap().approve_member(member, &sha256_hex(&token), self.state.now())?;
        self.state.undelivered.lock().unwrap().insert(member.clone(), token);
        Ok(())
    }

    /// The room's name (the stored one when the room was reopened).
    pub fn room_name(&self) -> &str {
        &self.state.room_name
    }

    /// The room's id (the stored one when the room was reopened).
    pub fn room_id(&self) -> &RoomId {
        &self.state.room_id
    }

    /// Pending and approved members in join order, with whether each is connected now.
    pub fn members(&self) -> Result<Vec<MemberSummary>> {
        let rows = self.state.store.lock().unwrap().members()?;
        let connections = self.state.connections.lock().unwrap();
        Ok(rows
            .into_iter()
            .map(|(id, name, status)| {
                let online = connections.get(&id).is_some_and(|n| *n > 0);
                MemberSummary { id, name, status, online }
            })
            .collect())
    }

    /// The room's maximum autonomy as in effect now.
    pub fn room_max(&self) -> Autonomy {
        self.state.room_max
    }

    /// Join requests the owner has not decided yet: (id, name), oldest first. Used to catch up
    /// after the event bus dropped `MemberPending` events.
    pub fn pending_members(&self) -> Result<Vec<(MemberId, String)>> {
        self.state.store.lock().unwrap().pending_members()
    }

    /// [`HostHandle::pending_members`] as a function that outlives this borrow (for listener tasks).
    pub fn pending_lister(&self) -> impl Fn() -> Result<Vec<(MemberId, String)>> + Send + Sync + 'static {
        let state = self.state.clone();
        move || state.store.lock().unwrap().pending_members()
    }

    pub fn reject(&self, member: &MemberId) -> Result<()> {
        self.state.store.lock().unwrap().reject_member(member, self.state.now())
    }

    /// Room-wide scope rules (spec §12.5).
    pub fn scope_rules(&self) -> Result<Vec<ScopeRule>> {
        self.state.store.lock().unwrap().scope_rules()
    }

    /// Replaces the room scope rules, re-filters registered capabilities and tells members to refresh.
    pub fn set_scope_rules(&self, rules: Vec<ScopeRule>) -> Result<()> {
        self.state.store.lock().unwrap().set_scope_rules(&rules, self.state.now())?;
        self.state.publish(Audience::All, Event::ScopeChanged);
        Ok(())
    }

    /// Runs one lease sweep now; returns how many tasks were requeued.
    pub fn sweep_now(&self) -> Result<usize> {
        queue::sweep(&self.state)
    }

    /// Lets a thread that hit the message cap continue: resets the counter window and puts the
    /// task back in the state it had before pausing. Errors if the task is not paused.
    pub fn resume_thread(&self, task_id: &proto::TaskId) -> Result<()> {
        threads::resume(&self.state, task_id)
    }

    /// Stops the server and waits for it to finish.
    pub async fn shutdown(self) {
        // Close member event sockets; otherwise they outlive the server.
        self.state.closing.send_replace(true);
        self.sweeper.abort();
        let _ = self.sweeper.await;
        self.control.shutdown();
        let _ = self.task.await;
    }
}
