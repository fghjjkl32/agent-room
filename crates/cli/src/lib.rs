//! Library side of the `agent-room` binary: the `serve` loop (runner, auto answer, local MCP)
//! and small helpers shared by the subcommands. Kept as a library so the end-to-end test can run
//! `serve` with injected token storage, git credentials and PR API addresses (no keychain, no
//! network).

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use mcp::{load_or_create_mcp_token, serve_mcp, McpHandle, RoomRegistry};
use member::{load_saved_rooms, EventItem, EventOptions, FileTokenStore, IfaceAddr, KeychainTokenStore, RoomClient, TokenStore};
use proto::{AgentId, AnsweredBy, Event, Message, MsgKind, TaskId, TaskState, TaskView, Target, WorklogEntry, WorklogKind, WorkspaceId, WorkspacePhase, WorkspaceSnapshot, WorkspaceState};
use runner::workspace::{discard_workspace, finish_workspace, report_changes, run_workspace_item, REPORT_FAILED};
use runner::{
    handle_event, run_task, AgentCfg, AnswerCfg, AnswerTracker, ApiBases, CapabilityCfg, CapabilityKind, CredsSource, HumanNeeded, PrPostRun, RunContext,
    RunOutcome, RunnerConfig, sweep_lending_dirs,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::AbortHandle;

mod claude_token;
mod hosting;
mod join;
mod query;
pub mod setup;

pub use claude_token::{claude_token_saved, save_claude_token};
pub use hosting::{host_bind_ip, parse_autonomy, parse_rule, reopen_notice, rule_text, start_room};
pub use join::join_room;
pub use query::{connect_saved, task_log_text, tasks_text};

/// Default port of the room host.
pub const DEFAULT_HOST_PORT: u16 = 7420;
/// Default port of the local MCP server (`127.0.0.1` only).
pub const DEFAULT_MCP_PORT: u16 = 7421;

/// Where `serve` writes its human-readable lines.
pub type Output = Arc<dyn Fn(&str) + Send + Sync>;

/// Prints to stdout.
pub fn stdout_output() -> Output {
    Arc::new(|l: &str| println!("{l}"))
}

/// The user's home directory (`~`): `HOME`, else `USERPROFILE` ([`proto::user_home`]).
pub fn user_home() -> PathBuf {
    proto::user_home()
}

/// Makes the Agent Room home absolute (canonical when it exists): a relative `--home` or
/// `AGENT_ROOM_HOME` would make the runner's path deny rules for Claude match nothing.
pub fn absolute_home(home: &Path) -> std::io::Result<PathBuf> {
    // Windows `canonicalize` gives `\\?\C:\…` paths, which other programs and people misread.
    if cfg!(windows) {
        return std::path::absolute(home);
    }
    match home.canonicalize() {
        Ok(p) => Ok(p),
        Err(_) => std::path::absolute(home),
    }
}

/// Token storage for this machine: the OS keychain, or files under `<home>/tokens` (0600) when
/// `AGENT_ROOM_TOKENS=file` (machines without a usable keychain). The folder name matters: the
/// runner's Claude deny rules cover `<home>/tokens/**` (R24a).
pub fn token_store(home: &Path) -> Arc<dyn TokenStore> {
    if std::env::var("AGENT_ROOM_TOKENS").is_ok_and(|v| v == "file") {
        Arc::new(FileTokenStore::new(home.join("tokens")))
    } else {
        Arc::new(KeychainTokenStore)
    }
}

/// The address the host listens on and puts in invites: the first private (RFC 1918),
/// non-loopback IPv4 of this machine. The host binds to that one address rather than `0.0.0.0`,
/// so it is not reachable on other interfaces (VPN, docker bridges, public addresses).
pub fn pick_lan_ip(ifaces: &[IfaceAddr]) -> Option<Ipv4Addr> {
    ifaces.iter().map(|i| i.ip).find(|ip| ip.is_private() && !ip.is_loopback())
}

/// What `agent-room mcp-config` prints: the Claude Code command and the Codex config snippet,
/// both carrying the local bearer token (R22).
pub fn mcp_config_text(port: u16, token: &str) -> String {
    let url = format!("http://127.0.0.1:{port}/mcp");
    format!(
        "Claude Code에 연결하려면 이 명령을 실행하세요:\n\
         claude mcp add --transport http agent-room {url} --header \"Authorization: Bearer {token}\"\n\
         \n\
         Codex는 ~/.codex/config.toml에 아래 내용을 넣으세요:\n\
         [mcp_servers.agent-room]\n\
         url = \"{url}\"\n\
         \n\
         [mcp_servers.agent-room.http_headers]\n\
         Authorization = \"Bearer {token}\"\n\
         \n\
         이 토큰은 이 PC의 다른 프로그램이 내 이름으로 요청을 보내지 못하게 막는 비밀 값입니다. 다른 사람에게 보여 주지 마세요.\n"
    )
}

/// Feeds every join request on the host's event bus to `on`. When the bus dropped events (a slow
/// reader), the waiting requests are re-read with `list` instead, so none goes unseen; `on` may
/// therefore see a request twice. Returns when the host stops.
pub async fn watch_join_requests(
    mut events: host::Subscription,
    list: impl Fn() -> Result<Vec<(proto::MemberId, String)>>,
    mut on: impl FnMut(proto::MemberId, String),
) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match events.recv().await {
            Ok(Event::MemberPending { member_id, name }) => on(member_id, name),
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => match list() {
                Ok(waiting) => waiting.into_iter().for_each(|(m, n)| on(m, n)),
                Err(e) => println!("참여 요청 목록을 다시 읽지 못했습니다: {e:#}"),
            },
            Err(RecvError::Closed) => break,
        }
    }
}

/// Korean label for a message kind, as shown by `agent-room log` and `serve`.
pub fn kind_label(m: &Message) -> String {
    match m.kind {
        MsgKind::Request => "요청".into(),
        MsgKind::Question => "질문".into(),
        MsgKind::Answer => match m.answered_by {
            Some(AnsweredBy::Ai) => "답변 (AI 자동 답변)".into(),
            Some(AnsweredBy::Human) => "답변 (사람)".into(),
            None => "답변".into(),
        },
        MsgKind::Result => "결과".into(),
        MsgKind::Failure => "실패".into(),
        MsgKind::System => "안내".into(),
    }
}

fn worklog_label(k: WorklogKind) -> &'static str {
    match k {
        WorklogKind::Read => "읽음",
        WorklogKind::Edit => "수정",
        WorklogKind::Command => "명령",
        WorklogKind::Note => "메모",
        WorklogKind::Usage => "사용량",
        WorklogKind::Changes => "변경 내용",
        WorklogKind::Unknown => "기타",
    }
}

pub fn state_label(s: TaskState) -> &'static str {
    match s {
        TaskState::Queued => "대기 중",
        TaskState::Claimed => "작업 중",
        TaskState::Done => "완료",
        TaskState::Failed => "실패",
        TaskState::Paused => "멈춤 (대화 상한)",
    }
}

fn first_line(s: &str) -> &str {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}

/// `agent-room log`: the thread (the request first, AI vs human answers marked) and the worklog,
/// merged in time order. `names` maps agent ids to names.
pub fn format_log(task: &TaskView, thread: &[Message], worklog: &[WorklogEntry], names: &HashMap<AgentId, String>, fmt_time: &dyn Fn(i64) -> String) -> String {
    let name = |id: &AgentId| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    let target = match &task.target {
        Target::Agent(id) => name(id),
        Target::Capability(c) => c.clone(),
    };
    let mut out = format!("작업 {} · {} → {} · 상태: {}\n", task.id, name(&task.from_agent), target, state_label(task.state));
    // (time, order within the same time: messages before worklog lines, text)
    let mut lines: Vec<(i64, u8, String)> = vec![(task.created_at, 0, format!("[요청] {}: {}", name(&task.from_agent), task.body.trim()))];
    for m in thread {
        let flag = if m.needs_human { " [사람 확인 필요]" } else { "" };
        lines.push((m.at, 0, format!("[{}]{flag} {}: {}", kind_label(m), name(&m.from), m.body.trim())));
    }
    for w in worklog {
        let text = w.text.trim();
        let line = if w.kind == WorklogKind::Changes {
            // A multi-line block (files, commits, diff artifact id), shown under its own heading.
            let label = worklog_label(w.kind);
            let body = text.strip_prefix(label).map(|t| t.trim_start_matches(':').trim_start()).unwrap_or(text);
            format!("  · {label}: {}", body.replace('\n', "\n      "))
        } else {
            format!("  · 작업 기록 ({}): {text}", worklog_label(w.kind))
        };
        lines.push((w.at, 1, line));
    }
    lines.sort_by_key(|(at, o, _)| (*at, *o));
    for (at, _, text) in lines {
        out.push_str(&format!("{} {text}\n", fmt_time(at)));
    }
    out
}

/// Everything `serve` needs. [`ServeOptions::new`] gives production defaults except the parts a
/// test must inject anyway (home, token store, git credentials).
pub struct ServeOptions {
    /// Agent Room home (`~/.agent-room` or `AGENT_ROOM_HOME`): rooms.json, runner.toml, mcp-token.
    pub home: PathBuf,
    /// `~` for scope rules and tilde expansion.
    pub user_home: PathBuf,
    /// `None` → `<home>/runner.toml`.
    pub runner_config: Option<PathBuf>,
    pub tokens: Arc<dyn TokenStore>,
    /// Local MCP port (0 = any free port).
    pub mcp_port: u16,
    /// `None` → `~/AgentRoom/받은 파일/`.
    pub download_dir: Option<PathBuf>,
    /// Git host credentials for PRs (production: `KeychainCreds`).
    pub creds: Arc<dyn CredsSource>,
    pub api: ApiBases,
    pub output: Output,
    pub timing: ServeTiming,
    /// Also receives each "a person must look at this" signal (desktop app notifications), in
    /// addition to the `[사람 확인 필요]` output line.
    pub human_needed: Option<tokio::sync::mpsc::UnboundedSender<HumanNeeded>>,
}

/// How often `serve` looks again on its own, and how it retries. Production values by default.
#[derive(Debug, Clone, Copy)]
pub struct ServeTiming {
    /// Queued tasks are re-listed this often, so a task never waits forever on a missed event.
    pub rescan_every: Duration,
    /// Retry delay after a failed agent registration; doubles up to `register_retry_max`.
    pub register_retry: Duration,
    pub register_retry_max: Duration,
    /// Keepalive and reconnect timing of the room event connection.
    pub events: EventOptions,
    /// Listen to room events at all. Only tests turn this off, to prove rescans alone suffice.
    pub listen_events: bool,
}

impl Default for ServeTiming {
    fn default() -> Self {
        Self {
            rescan_every: Duration::from_secs(45),
            register_retry: Duration::from_secs(2),
            register_retry_max: Duration::from_secs(60),
            events: EventOptions::default(),
            listen_events: true,
        }
    }
}

/// Largest page the host returns for `GET /v1/tasks`.
const RESCAN_LIMIT: u32 = 500;

impl ServeOptions {
    pub fn new(home: PathBuf, tokens: Arc<dyn TokenStore>, creds: Arc<dyn CredsSource>) -> ServeOptions {
        ServeOptions {
            home,
            user_home: user_home(),
            runner_config: None,
            tokens,
            mcp_port: DEFAULT_MCP_PORT,
            download_dir: None,
            creds,
            api: ApiBases::default(),
            output: stdout_output(),
            timing: ServeTiming::default(),
            human_needed: None,
        }
    }
}

/// A running `serve`. Dropping it stops the MCP server; call [`ServeHandle::shutdown`] to also stop
/// the room loops and any runs.
pub struct ServeHandle {
    mcp: McpHandle,
    mcp_token: String,
    tasks: Arc<Mutex<Vec<AbortHandle>>>,
}

impl ServeHandle {
    pub fn mcp_url(&self) -> String {
        self.mcp.url()
    }

    /// The bearer token a user's AI client must send to the local MCP.
    pub fn mcp_token(&self) -> &str {
        &self.mcp_token
    }

    pub async fn shutdown(self) {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        self.mcp.shutdown().await;
    }
}

/// Starts the local MCP server, connects every saved room, registers this PC's agents and runs
/// the room loops (take tasks, run them, answer questions on our own requests). Returns once
/// everything is connected and registered.
pub async fn serve(opts: ServeOptions) -> Result<ServeHandle> {
    let out = opts.output.clone();
    // `~` decides what is personal (spec §12.6): without it nothing could be protected.
    // A drive or file-system root (`/`, `C:\`) is no home either.
    if !opts.user_home.is_absolute() || opts.user_home.parent().is_none() {
        if cfg!(windows) {
            bail!("HOME, USERPROFILE 환경 변수가 비어 있거나 올바르지 않아 시작하지 않습니다. 개인 정보 보호 범위를 정하려면 홈 폴더(USERPROFILE, 예: C:\\Users\\이름)가 필요합니다. USERPROFILE을 확인한 뒤 다시 실행해 주세요.");
        }
        bail!("HOME 환경 변수가 비어 있거나 올바르지 않아 시작하지 않습니다. 개인 정보 보호 범위를 정하려면 홈 폴더(HOME)가 필요합니다. HOME을 설정한 뒤 다시 실행해 주세요.");
    }
    let path = opts.runner_config.clone().unwrap_or_else(|| RunnerConfig::default_path(&opts.home));
    let (cfg, warnings) = if path.exists() {
        RunnerConfig::load(&path, &opts.user_home)?
    } else {
        out(&format!("{} 파일이 없어 이 PC는 요청을 받지 않고 보내기만 합니다.", path.display()));
        RunnerConfig::from_toml_str("", &opts.user_home)?
    };
    for w in warnings {
        out(&w);
    }
    let mut cfg = cfg;
    let sandbox_exec = runner::sandbox::available();
    // Windows always refuses here, `unsafe_no_sandbox` or not, so the warning below is macOS only.
    let refused = runner::no_sandbox(sandbox_exec.as_deref(), &cfg.privacy);
    if let Some(why) = &refused {
        // Fail closed: no capability is registered, so no request can reach an AI here.
        out(why);
        cfg.disable_all();
    } else if sandbox_exec.is_none() {
        out("[주의] [privacy] unsafe_no_sandbox 설정에 따라 운영체제 격리(sandbox-exec) 없이 AI를 실행합니다. 개인 정보는 안내문과 요청 검사로만 보호됩니다.");
    }
    // Built-in Claude never uses the owner's keychain login (spec §12.6): without a run token its
    // capabilities stay off. Nothing to log in for when this PC runs nothing.
    let no_login: Vec<String> = cfg.agent.iter().filter(|a| refused.is_none() && runner::claude_login_env(&opts.home, a).is_err()).map(|a| a.name.clone()).collect();
    for name in &no_login {
        out(&format!("'{name}': {}", runner::MISSING_CLAUDE_LOGIN));
        cfg.disable_agent(name);
    }
    // Per-task lending folders left by a run that never finished (the app was stopped).
    for cap in cfg.agent.iter().flat_map(|a| &a.capability).filter(|c| c.kind == CapabilityKind::Lending) {
        for dir in sweep_lending_dirs(&cap.workdir) {
            out(&format!("이전 빌려주기 작업 폴더를 정리했습니다: {}", dir.display()));
        }
    }

    let token = load_or_create_mcp_token(&opts.home).context("로컬 MCP 토큰을 만들지 못했습니다")?;
    let mut registry = RoomRegistry::new(token.clone()).with_agent_room_home(&opts.home).with_user_home(&opts.user_home).with_access_rules(cfg.access_rules());
    if let Some(d) = &opts.download_dir {
        registry = registry.with_download_dir(d.clone());
    }
    let registry = Arc::new(registry);
    let mcp = serve_mcp(registry.clone(), opts.mcp_port).await.context("로컬 MCP 서버를 시작하지 못했습니다")?;
    let mcp_url = mcp.url();
    out(&format!("로컬 MCP: {mcp_url}"));

    let tasks: Arc<Mutex<Vec<AbortHandle>>> = Arc::default();
    let (human_tx, mut human_rx) = tokio::sync::mpsc::unbounded_channel::<HumanNeeded>();
    {
        let out = out.clone();
        let forward = opts.human_needed.clone();
        let h = tokio::spawn(async move {
            while let Some(HumanNeeded { task_id }) = human_rx.recv().await {
                out(&format!("[사람 확인 필요] 작업 {task_id}: 상대 에이전트의 질문에 AI가 확실히 답하지 못했습니다. `agent-room log {task_id}`로 확인해 주세요."));
                if let Some(tx) = &forward {
                    let _ = tx.send(HumanNeeded { task_id });
                }
            }
        });
        tasks.lock().unwrap().push(h.abort_handle());
    }

    let rooms = load_saved_rooms(&opts.home)?;
    if rooms.is_empty() {
        out("저장된 방이 없습니다. 먼저 `agent-room join <초대 코드> --as <이름>`으로 방에 참여해 주세요.");
    }
    let cfg = Arc::new(cfg);
    for saved in rooms {
        let (client, reachable) = match RoomClient::connect_with(&saved, &*opts.tokens).await {
            Ok(c) => (c, true),
            // The host PC may be off or restarting: keep the room and keep trying in the background.
            Err(e) if e.is_transient() => match RoomClient::offline_with(&saved, &*opts.tokens) {
                Ok(c) => {
                    out(&format!("방 '{}'에 지금 연결하지 못했습니다: {e} 연결될 때까지 계속 다시 시도합니다.", saved.room_name));
                    (c, false)
                }
                Err(e) => {
                    out(&format!("방 '{}'에 연결하지 못했습니다: {e}", saved.room_name));
                    continue;
                }
            },
            Err(e) => {
                out(&format!("방 '{}'에 연결하지 못했습니다: {e}", saved.room_name));
                continue;
            }
        };
        registry.add_room(saved.room_name.clone(), client.clone());
        let answer = cfg.agent.first().map(|a| {
            let mut c = AnswerCfg::new(opts.home.clone(), registry.clone(), mcp_url.clone(), a.clone());
            c.user_home = opts.user_home.clone();
            c.notify = Some(human_tx.clone());
            c.privacy = cfg.privacy.clone();
            c.sandbox_exec = sandbox_exec.clone();
            c
        });
        let room = Arc::new(Room {
            name: saved.room_name.clone(),
            client,
            cfg: cfg.clone(),
            registry: registry.clone(),
            mcp_url: mcp_url.clone(),
            home: opts.home.clone(),
            user_home: opts.user_home.clone(),
            creds: opts.creds.clone(),
            api: opts.api.clone(),
            out: out.clone(),
            timing: opts.timing,
            answer,
            tracker: AnswerTracker::default(),
            agent_ids: Mutex::default(),
            running: Mutex::default(),
            in_flight: Mutex::default(),
            workspaces: Mutex::default(),
            registering: Mutex::default(),
            loops: Mutex::default(),
            stopped: AtomicBool::new(false),
            tasks: tasks.clone(),
        });
        let registered = if reachable {
            match room.register().await {
                Ok(()) => {
                    out(&format!("방 '{}'에 연결했습니다.", room.name));
                    true
                }
                Err(e) if e.is_transient() => {
                    room.say(&format!("에이전트를 방에 등록하지 못했습니다: {e} 등록될 때까지 계속 다시 시도합니다."));
                    false
                }
                Err(e) => {
                    room.say(&format!("에이전트를 방에 등록하지 못했습니다: {e}"));
                    continue;
                }
            }
        } else {
            false
        };
        if registered {
            // Workspaces finished or closed while this PC was off.
            let r = room.clone();
            room.spawn(Box::pin(async move { r.sweep_workspaces().await }));
        } else {
            room.clone().register_in_background();
        }
        if opts.timing.listen_events {
            let r = room.clone();
            let h = tokio::spawn(async move { r.event_loop().await });
            room.add_loop(h.abort_handle());
        }
        let r = room.clone();
        let h = tokio::spawn(async move { r.rescan_loop().await });
        room.add_loop(h.abort_handle());
    }
    Ok(ServeHandle { mcp, mcp_token: token, tasks })
}

type BoxFut = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What `serve` tracks about shared workspaces.
#[derive(Default)]
struct WsState {
    /// Heartbeat wake of the item running now, per workspace.
    wakes: HashMap<WorkspaceId, Arc<tokio::sync::Notify>>,
    /// Workspaces whose last done item's changes are not reported (the report failed, or the app
    /// stopped before it): no item is taken until they are (a reset to the host's older `head`
    /// would lose the item's commit). Holds that item.
    held: HashMap<WorkspaceId, TaskId>,
    /// Workspaces being looked at right now (one job each at a time). `true`: something changed
    /// meanwhile, so look again when done.
    busy: HashMap<WorkspaceId, bool>,
    /// Workspaces another member owns: nothing to finish or clean here (the owner never changes).
    not_mine: HashSet<WorkspaceId>,
    /// Workspaces whose capability is off here and that were already reported as such (the
    /// configuration does not change while serve runs).
    told_off: HashSet<WorkspaceId>,
    /// Workspaces whose unreported last done item cannot be reported because the worktree is gone
    /// here, already said once (the host refuses `finish` until that report arrives).
    told_lost: HashSet<WorkspaceId>,
}

/// Result text the host gives an item the owner stopped.
const OWNER_STOPPED: &str = "주인이 작업을 중단했습니다.";

/// What a task needs to run here: the agent, its capability and id, and for a shared-workspace
/// item the workspace it belongs to.
type Picked = (AgentCfg, CapabilityCfg, AgentId, Option<WorkspaceId>);

/// One connected room on this PC.
struct Room {
    name: String,
    client: RoomClient,
    cfg: Arc<RunnerConfig>,
    registry: Arc<RoomRegistry>,
    mcp_url: String,
    home: PathBuf,
    user_home: PathBuf,
    creds: Arc<dyn CredsSource>,
    api: ApiBases,
    out: Output,
    timing: ServeTiming,
    answer: Option<AnswerCfg>,
    tracker: AnswerTracker,
    /// This member's agents in the room: name → id.
    agent_ids: Mutex<HashMap<String, AgentId>>,
    /// Runs in progress per (agent, capability), for `max_concurrent`.
    running: Mutex<HashMap<(String, String), u32>>,
    /// Tasks being looked at or run here, so a repeated announcement does not start a second run.
    in_flight: Mutex<HashSet<TaskId>>,
    /// Shared workspaces this PC runs items of (spec §6.4).
    workspaces: Mutex<WsState>,
    /// A background registration retry is running (only one at a time).
    registering: Mutex<bool>,
    /// The room's own loops (events, rescans), aborted when the room stops for good.
    loops: Mutex<Vec<AbortHandle>>,
    /// Set once the room stopped for good (the host's certificate changed).
    stopped: AtomicBool,
    tasks: Arc<Mutex<Vec<AbortHandle>>>,
}

impl Room {
    fn add_loop(&self, h: AbortHandle) {
        self.tasks.lock().unwrap().push(h.clone());
        self.loops.lock().unwrap().push(h);
        // A loop started after the room stopped must not keep running.
        if self.stopped.load(Ordering::SeqCst) {
            self.abort_loops();
        }
    }

    fn abort_loops(&self) {
        for h in self.loops.lock().unwrap().drain(..) {
            h.abort();
        }
    }

    /// Handles an error that may end this room for good: a changed host certificate stops the
    /// room's loops and is announced once. Returns whether the room is (now) stopped.
    fn stop_if_fatal(&self, e: &member::MemberError) -> bool {
        if !matches!(e, member::MemberError::CertMismatch) {
            return self.stopped.load(Ordering::SeqCst);
        }
        if !self.stopped.swap(true, Ordering::SeqCst) {
            self.say(&format!(
                "{e} 이 방에서는 더 이상 요청을 받지 않습니다. 새 초대 코드로 다시 참여한 뒤 `agent-room serve`를 다시 실행해 주세요."
            ));
            self.abort_loops();
        }
        true
    }

    fn say(&self, line: &str) {
        (self.out)(&format!("[{}] {line}", self.name));
    }

    fn spawn(&self, f: BoxFut) {
        let h = tokio::spawn(f);
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|t| !t.is_finished());
        tasks.push(h.abort_handle());
    }

    /// Sends this PC's agents (enabled capabilities only) and learns their ids. Capabilities the
    /// room's scope rules refuse are reported and never run.
    async fn register(&self) -> member::Result<()> {
        let resp = self.client.register_agents(&self.cfg.registrations(&self.user_home)).await?;
        for r in resp.rejected {
            self.say(&format!("'{}'의 할 줄 아는 일 '{}': 방 작업 범위 밖이라 등록하지 않았습니다 ({}).", r.agent, r.capability, r.reason));
        }
        let me = self.client.member_id().clone();
        let mine: HashMap<String, AgentId> = self.client.agents().await?.into_iter().filter(|a| a.member_id == me).map(|a| (a.name, a.id)).collect();
        if let Some(first) = self.cfg.agent.first().and_then(|a| mine.get(&a.name)) {
            self.registry.set_default_agent(self.client.room_id().clone(), first.clone());
        }
        *self.agent_ids.lock().unwrap() = mine;
        Ok(())
    }

    /// Registers, retrying network and host (5xx) errors with backoff until it works, then looks
    /// for work that arrived meanwhile. Other errors are shown and end the retry. At most one
    /// retry loop runs per room.
    fn register_in_background(self: Arc<Self>) {
        {
            let mut busy = self.registering.lock().unwrap();
            if *busy {
                return;
            }
            *busy = true;
        }
        let me = self.clone();
        self.spawn(Box::pin(async move {
            let mut delay = me.timing.register_retry;
            loop {
                tokio::time::sleep(delay).await;
                match me.register().await {
                    Ok(()) => {
                        me.say("에이전트를 방에 등록했습니다. 이제 이 방의 요청을 받습니다.");
                        *me.registering.lock().unwrap() = false;
                        me.resync().await;
                        return;
                    }
                    Err(e) if e.is_transient() => delay = (delay * 2).min(me.timing.register_retry_max),
                    Err(e) => {
                        if !me.stop_if_fatal(&e) {
                            me.say(&format!("에이전트를 방에 등록하지 못했습니다: {e}"));
                        }
                        *me.registering.lock().unwrap() = false;
                        return;
                    }
                }
            }
        }));
    }

    /// Registers once; on a network or host error says so and keeps retrying in the background.
    async fn register_or_retry(self: &Arc<Self>) {
        match self.register().await {
            Ok(()) => {}
            Err(e) if e.is_transient() => {
                self.say(&format!("에이전트를 방에 등록하지 못했습니다: {e} 등록될 때까지 계속 다시 시도합니다."));
                self.clone().register_in_background();
            }
            Err(e) => {
                if !self.stop_if_fatal(&e) {
                    self.say(&format!("에이전트를 방에 등록하지 못했습니다: {e}"));
                }
            }
        }
    }

    async fn event_loop(self: Arc<Self>) {
        let mut events = Box::pin(self.client.event_feed(self.timing.events));
        while let Some(item) = events.next().await {
            match item {
                EventItem::Event(ev) => self.on_event(ev),
                // Reconnected: events in between may be lost, so look again.
                EventItem::Resync => {
                    let me = self.clone();
                    self.spawn(Box::pin(async move { me.resync().await }));
                }
                EventItem::Fatal(reason) => {
                    self.stop_if_fatal(&reason.error());
                    return;
                }
            }
        }
    }

    /// Every `rescan_every`: re-lists queued tasks, so a task never waits forever on a missed
    /// event or a failed attempt.
    async fn rescan_loop(self: Arc<Self>) {
        let every = self.timing.rescan_every;
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tick.tick().await;
            self.clone().rescan_queued().await;
        }
    }

    /// Starts a take for every queued task one of our capabilities fits. Tasks already being
    /// looked at are skipped by `take` (the in-flight set).
    async fn rescan_queued(self: Arc<Self>) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let queued = match self.client.list_tasks(Some(TaskState::Queued), Some(RESCAN_LIMIT)).await {
            Ok(q) => q,
            Err(e) => {
                // Network trouble is retried on the next tick; a changed certificate stops the room.
                self.stop_if_fatal(&e);
                return;
            }
        };
        for t in queued {
            let Some((agent, cap, _, _)) = self.pick_task(&t).await else { continue };
            if self.has_free_slot(&agent, &cap) && !self.in_flight.lock().unwrap().contains(&t.id) {
                self.spawn(self.clone().take_boxed(t.id));
            }
        }
        // Shared-workspace items are not in the task list: look at the workspaces with a queue.
        if let Ok(list) = self.client.workspaces().await {
            for w in list.into_iter().filter(|w| w.phase == WorkspacePhase::Queued) {
                self.spawn(self.clone().check_boxed(w.id));
            }
        }
    }

    /// Whether `cap` of `agent` runs fewer tasks than its `max_concurrent` right now.
    fn has_free_slot(&self, agent: &AgentCfg, cap: &CapabilityCfg) -> bool {
        let running = self.running.lock().unwrap();
        running.get(&(agent.name.clone(), cap.name.clone())).copied().unwrap_or(0) < cap.max_concurrent.max(1)
    }

    /// After a reconnect: queued work, and questions on our own requests that came in while the
    /// connection was down (a missed question would otherwise wait for a person forever).
    async fn resync(self: Arc<Self>) {
        self.clone().rescan_queued().await;
        self.sweep_workspaces().await;
        if self.answer.is_none() {
            return;
        }
        let mine: HashSet<AgentId> = self.agent_ids.lock().unwrap().values().cloned().collect();
        let Ok(claimed) = self.client.list_tasks(Some(TaskState::Claimed), Some(RESCAN_LIMIT)).await else { return };
        for t in claimed.into_iter().filter(|t| mine.contains(&t.from_agent)) {
            let Ok(thread) = self.client.messages(&t.id, None).await else { continue };
            if let Some(last) = thread.into_iter().last().filter(|m| m.kind == MsgKind::Question) {
                let me = self.clone();
                self.spawn(Box::pin(async move { me.answer(Event::NewMessage(last)).await }));
            }
        }
    }

    fn on_event(self: &Arc<Self>, ev: Event) {
        match ev {
            Event::TaskAvailable { task_id } => self.spawn(self.clone().take_boxed(task_id)),
            Event::TaskStateChanged { task_id, state } => {
                self.say(&format!("작업 {task_id}: {}", state_label(state)));
                if state == TaskState::Queued {
                    self.spawn(self.clone().take_boxed(task_id));
                }
            }
            Event::NewMessage(m) => {
                self.say(&format!("작업 {} [{}] {}", m.task_id, kind_label(&m), first_line(&m.body)));
                if m.kind == MsgKind::Question {
                    let me = self.clone();
                    self.spawn(Box::pin(async move { me.answer(Event::NewMessage(m)).await }));
                }
            }
            Event::ThreadPaused { task_id } => {
                self.say(&format!("작업 {task_id}: 대화 상한에 닿아 멈췄습니다. 방장이 `resume {task_id}`로 이어 갈 수 있습니다."));
            }
            Event::ScopeChanged => {
                let me = self.clone();
                self.spawn(Box::pin(async move {
                    me.say("방 작업 범위가 바뀌어 에이전트를 다시 등록합니다.");
                    me.register_or_retry().await;
                }));
            }
            Event::WorkspaceChanged { workspace_id, .. } => {
                // A stop sends no task event: wake the running item's heartbeat, whose next beat
                // then answers `stale_lease` (spec R18). This fires on every change of a workspace
                // whose item runs here (chat, worklog, queue), which only makes a beat early.
                let running = {
                    let ws = self.workspaces.lock().unwrap();
                    if let Some(wake) = ws.wakes.get(&workspace_id) {
                        wake.notify_one();
                    }
                    ws.wakes.contains_key(&workspace_id)
                };
                // While an item runs, the workspace is looked at once that run ended.
                if !running {
                    self.spawn(self.clone().check_boxed(workspace_id));
                }
            }
            Event::MemberPending { .. } => {}
        }
    }

    async fn answer(&self, ev: Event) {
        let Some(cfg) = &self.answer else { return };
        match handle_event(cfg, &self.client, &self.tracker, &ev).await {
            Ok(Some(o)) => {
                if o.declined.is_some() {
                    self.say(&format!("[개인 정보 요청 거절] 작업 {}의 질문이 PC 주인의 개인 정보를 요구해 AI를 실행하지 않고 거절 답변을 보냈습니다.", o.answer.task_id));
                } else if let Some(why) = &o.diagnostic {
                    self.say(&format!("작업 {}의 질문에 자동 답변 AI가 답하지 못했습니다: {why} 질문을 사람 확인으로 넘겼습니다.", o.answer.task_id));
                } else if o.ai_replied && !o.needs_human {
                    self.say(&format!("작업 {}의 질문에 AI가 자동으로 답했습니다.", o.answer.task_id));
                }
            }
            Ok(None) => {}
            Err(e) => self.say(&format!("질문에 자동으로 답하지 못했습니다: {e:#}")),
        }
    }

    /// The capability of this PC that should take `task`, if any.
    fn pick(&self, task: &TaskView) -> Option<(AgentCfg, CapabilityCfg, AgentId)> {
        let ids = self.agent_ids.lock().unwrap();
        let enabled = |a: &AgentCfg, c: &CapabilityCfg| !self.cfg.is_disabled(&a.name, &c.name);
        for a in &self.cfg.agent {
            let Some(id) = ids.get(&a.name) else { continue };
            let cap = match &task.target {
                Target::Capability(name) => a.capability.iter().find(|c| &c.name == name && enabled(a, c)),
                Target::Agent(target) if target == id => a.capability.iter().find(|c| enabled(a, c)),
                Target::Agent(_) => None,
            };
            if let Some(c) = cap {
                return Some((a.clone(), c.clone(), id.clone()));
            }
        }
        None
    }

    fn run_ctx(&self, agent: AgentCfg, agent_id: AgentId) -> RunContext {
        let mut ctx = RunContext::new(self.home.clone(), self.registry.clone(), self.mcp_url.clone(), agent, agent_id);
        ctx.user_home = self.user_home.clone();
        ctx.access = self.cfg.access_rules();
        ctx.privacy = self.cfg.privacy.clone();
        ctx
    }

    /// [`Room::pick`], and for a shared-workspace item the capability the workspace was made on
    /// (spec §6.4). A workspace takes no item while one of its items runs or reports here (one
    /// in flight per workspace, whatever `max_concurrent` allows) or while the last done item's
    /// changes are not reported (the next run resets to the reported `head`).
    async fn pick_task(self: &Arc<Self>, task: &TaskView) -> Option<Picked> {
        let Some(ws) = &task.workspace_id else {
            return self.pick(task).map(|(a, c, id)| (a, c, id, None));
        };
        {
            let st = self.workspaces.lock().unwrap();
            if st.held.contains_key(ws) || st.wakes.contains_key(ws) {
                return None;
            }
        }
        let snap = self.client.workspace(ws).await.ok()?;
        if let Some(item) = self.unreported(&snap) {
            self.hold(ws, item, None);
            self.spawn(self.clone().check_boxed(ws.clone()));
            return None;
        }
        if unreported_done(&snap).is_some() {
            // Running now (it reports its own) or impossible to report (said once).
            return None;
        }
        let (agent, cap, id) = self.workspace_cap(&snap)?;
        if self.cfg.is_disabled(&agent.name, &cap.name) {
            if self.workspaces.lock().unwrap().told_off.insert(ws.clone()) {
                self.say(&format!("'{}' 공동 작업 공간의 '{}' 일이 꺼져 있어 요청을 가져오지 않았습니다.", snap.title, snap.capability));
            }
            return None;
        }
        Some((agent, cap, id, Some(ws.clone())))
    }

    /// This PC's agent and capability a workspace was made on (disabled or not), if it is ours.
    fn workspace_cap(&self, snap: &WorkspaceSnapshot) -> Option<(AgentCfg, CapabilityCfg, AgentId)> {
        let ids = self.agent_ids.lock().unwrap();
        let agent = self.cfg.agent.iter().find(|a| ids.get(&a.name) == Some(&snap.agent_id))?;
        let cap = agent.capability.iter().find(|c| c.name == snap.capability)?;
        Some((agent.clone(), cap.clone(), snap.agent_id.clone()))
    }

    /// Runs one shared-workspace item (no `post_run`: the PR comes when the workspace finishes).
    /// Returns whether a run happened, like [`Room::try_run`].
    async fn run_item(self: &Arc<Self>, cap: &CapabilityCfg, task: &TaskView, mut ctx: RunContext, ws: WorkspaceId) -> bool {
        let wake = Arc::new(tokio::sync::Notify::new());
        ctx.heartbeat_wake = Some(wake.clone());
        {
            // Another item of this workspace got here first (two slots, two events).
            let mut st = self.workspaces.lock().unwrap();
            if st.wakes.contains_key(&ws) {
                return false;
            }
            st.wakes.insert(ws.clone(), wake);
        }
        let out = run_workspace_item(cap, task, &self.client, &ctx).await;
        self.workspaces.lock().unwrap().wakes.remove(&ws);
        let ran = match out {
            Ok(RunOutcome::Finished(r)) if r.declined.is_some() => {
                self.say(&format!("[개인 정보 요청 거절] 공동 작업 공간 항목 {}의 요청이 PC 주인의 개인 정보를 요구해 AI를 실행하지 않고 거절했습니다.", r.task_id));
                false
            }
            Ok(RunOutcome::Finished(r)) => {
                // The host's word: a stopped item's runner text is not what the others see.
                let label = match self.client.task(&r.task_id).await {
                    Ok(t) if t.result.as_deref() == Some(OWNER_STOPPED) => "주인이 중단함",
                    Ok(t) => state_label(t.state),
                    Err(_) => state_label(r.state),
                };
                self.say(&format!("공동 작업 공간 항목 {}의 요청을 '{}' 일로 처리했습니다: {label}", r.task_id, cap.name));
                true
            }
            Ok(RunOutcome::Skipped { reason }) => {
                self.say(&format!("공동 작업 공간 항목 {}의 요청을 가져오지 않았습니다: {reason}", task.id));
                false
            }
            Err(e) => {
                let msg = format!("{e:#}");
                if msg.starts_with(REPORT_FAILED) {
                    self.hold(&ws, task.id.clone(), Some(&msg));
                } else {
                    self.say(&format!("공동 작업 공간 항목 {}의 요청을 처리하다 오류가 났습니다: {msg}", task.id));
                }
                true
            }
        };
        // A finish or close that came while the item ran is handled now.
        self.spawn(self.clone().check_boxed(ws));
        ran
    }

    /// On start and after a reconnect: my workspaces that were finished or closed while this PC
    /// did not listen, finished ones whose worktree is left, and held change reports.
    async fn sweep_workspaces(self: &Arc<Self>) {
        let Ok(list) = self.client.workspaces().await else { return };
        for w in list {
            let leftover = self.home.join("workspaces").join(w.id.as_str()).exists();
            let todo = match w.phase {
                WorkspacePhase::Finishing => true,
                WorkspacePhase::Closed | WorkspacePhase::Finished => leftover,
                // An open one with a worktree here may have a done item whose report never
                // happened (the app stopped between the item's end and its report).
                _ => leftover || self.workspaces.lock().unwrap().held.contains_key(&w.id),
            };
            if todo {
                self.clone().check_workspace(w.id).await;
            }
        }
    }

    /// [`Room::check_workspace`] as a named future type (it and the rescan spawn each other).
    fn check_boxed(self: Arc<Self>, ws: WorkspaceId) -> BoxFut {
        Box::pin(async move { self.check_workspace(ws).await })
    }

    /// Looks at one workspace (spec §6.4): reports held changes, finishes it when it is mine and
    /// `finishing`, removes its worktree and branch when `closed` (worktree only when `finished`).
    /// One job per workspace at a time; a change seen meanwhile makes the job look again.
    async fn check_workspace(self: Arc<Self>, ws: WorkspaceId) {
        {
            let mut st = self.workspaces.lock().unwrap();
            if st.not_mine.contains(&ws) {
                return;
            }
            if let Some(again) = st.busy.get_mut(&ws) {
                *again = true;
                return;
            }
            st.busy.insert(ws.clone(), false);
        }
        loop {
            self.handle_workspace(&ws).await;
            let mut st = self.workspaces.lock().unwrap();
            if st.busy.get(&ws) == Some(&true) {
                st.busy.insert(ws.clone(), false);
                continue;
            }
            st.busy.remove(&ws);
            return;
        }
    }

    async fn handle_workspace(self: &Arc<Self>, ws: &WorkspaceId) {
        let Ok(snap) = self.client.workspace(ws).await else { return };
        if &snap.owner.member_id != self.client.member_id() {
            self.workspaces.lock().unwrap().not_mine.insert(ws.clone());
            return;
        }
        let mut held = self.workspaces.lock().unwrap().held.get(ws).cloned();
        if held.is_none() {
            if let Some(item) = self.unreported(&snap) {
                self.hold(ws, item.clone(), None);
                held = Some(item);
            }
        }
        if let (Some(item), false) = (&held, snap.state == WorkspaceState::Open) {
            // Finishing starts only after the last report (`changes_pending`), so a hold left
            // now belongs to an item whose commit can no longer reach the PR.
            self.workspaces.lock().unwrap().held.remove(ws);
            if snap.state == WorkspaceState::Finishing {
                self.say(&format!("{REPORT_FAILED}: '{}' 공동 작업 공간이 마무리 중이라 항목 {item}의 변경 내용을 더는 알릴 수 없습니다. 그 항목의 커밋은 PR에 들어가지 않습니다.", snap.title));
            }
        } else if let Some(item) = held {
            if !self.retry_report(&snap, item).await {
                return;
            }
            // The next item can be taken now.
            let me = self.clone();
            self.spawn(Box::pin(async move { me.rescan_queued().await }));
        }
        if snap.state == WorkspaceState::Open {
            // The host announces a workspace's front item only when it is requested or the queue
            // moves without a run; after a run ends here, the next one is taken from the snapshot.
            if snap.current.is_none() && !self.workspaces.lock().unwrap().held.contains_key(ws) {
                if let Some(front) = snap.queue.first() {
                    self.spawn(self.clone().take_boxed(front.id.clone()));
                }
            }
            return;
        }
        let Some((agent, cap, agent_id)) = self.workspace_cap(&snap) else {
            if snap.state == WorkspaceState::Finishing {
                self.say(&format!("'{}' 공동 작업 공간의 '{}' 일이 이 PC 설정에 없어 마무리하지 못했습니다.", snap.title, snap.capability));
            }
            return;
        };
        match snap.state {
            WorkspaceState::Finishing => {
                self.say(&format!("'{}' 공동 작업 공간을 마무리합니다.", snap.title));
                let ctx = self.run_ctx(agent, agent_id);
                match finish_workspace(&snap, &cap, &self.client, &ctx, &*self.creds, &self.api).await {
                    Ok(()) => self.say(&format!("'{}' 공동 작업 공간의 마무리 결과를 방 서버에 알렸습니다.", snap.title)),
                    Err(e) => self.say(&format!("'{}' 공동 작업 공간을 마무리하지 못했습니다: {e:#}", snap.title)),
                }
            }
            WorkspaceState::Closed | WorkspaceState::Finished => {
                let delete_branch = snap.state == WorkspaceState::Closed;
                if !delete_branch && !self.home.join("workspaces").join(ws.as_str()).exists() {
                    return;
                }
                let (home, source, id) = (self.home.clone(), cap.workdir.clone(), ws.clone());
                let done = tokio::task::spawn_blocking(move || discard_workspace(&home, &source, &id, delete_branch)).await;
                match done {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => self.say(&format!("'{}' 공동 작업 공간의 작업 복사본을 정리하지 못했습니다: {e:#}", snap.title)),
                    Err(e) => self.say(&format!("'{}' 공동 작업 공간의 작업 복사본을 정리하지 못했습니다: {e}", snap.title)),
                }
            }
            WorkspaceState::Open => {}
        }
    }

    /// The last done item of an open workspace whose changes the host does not have yet, when its
    /// commit is here (worktree, or the workspace branch a report re-attaches) and no item of it
    /// runs here now (a running item reports its own). When neither is left it says once that the
    /// report is impossible.
    fn unreported(&self, snap: &WorkspaceSnapshot) -> Option<TaskId> {
        if snap.state != WorkspaceState::Open || self.workspaces.lock().unwrap().wakes.contains_key(&snap.id) {
            return None;
        }
        let last = unreported_done(snap)?;
        if self.home.join("workspaces").join(snap.id.as_str()).join("wt").exists() {
            return Some(last.clone());
        }
        if let Some((_, cap, _)) = self.workspace_cap(snap) {
            if runner::worktree::workspace_branch_exists(&cap.workdir, &snap.id) {
                return Some(last.clone());
            }
        }
        // The commit lived only in a worktree and branch that are gone: nothing can report it,
        // and the host starts no further item before that report.
        if self.workspaces.lock().unwrap().told_lost.insert(snap.id.clone()) {
            self.say(&format!(
                "'{}' 공동 작업 공간의 마지막 요청({}) 변경 내용을 알릴 수 없습니다. 이 PC에 작업 복사본과 브랜치가 없습니다. 다음 요청을 실행할 수 없고 마무리도 할 수 없습니다. 닫기로 끝낼 수 있습니다. 이때 PR은 만들어지지 않습니다.",
                snap.title, last
            ));
        }
        None
    }

    /// Stops taking a workspace's items until `item`'s changes are reported. Says so once per hold:
    /// `why` (a run's error) or a line about a report that never happened.
    fn hold(&self, ws: &WorkspaceId, item: TaskId, why: Option<&str>) {
        if self.workspaces.lock().unwrap().held.insert(ws.clone(), item.clone()).is_some() {
            return;
        }
        let why = why.map(str::to_string).unwrap_or_else(|| format!("{REPORT_FAILED}: 끝난 항목 {item}의 변경 내용이 아직 방 서버에 없습니다."));
        self.say(&format!("{why} 이 공동 작업 공간의 다음 요청은 변경 내용을 알린 뒤에 가져옵니다."));
    }

    /// Reports the changes after a held item (`runner::workspace::report_changes`, the report
    /// `run_workspace_item` makes). Returns whether it is reported now; a failure stays held
    /// quietly (it was said when the hold began) and is retried on the next change or reconnect.
    async fn retry_report(&self, snap: &WorkspaceSnapshot, item: TaskId) -> bool {
        let Some((agent, cap, agent_id)) = self.workspace_cap(snap) else { return false };
        let (source, home, id, base) = (cap.workdir.clone(), self.home.clone(), snap.id.clone(), snap.base_commit.clone());
        let wt = tokio::task::spawn_blocking(move || runner::worktree::open_workspace(&source, &home, &id, base.as_deref())).await;
        let Ok(Ok(wt)) = wt else { return false };
        let ctx = self.run_ctx(agent, agent_id);
        if report_changes(&self.client, &ctx, &snap.id, &item, &wt).await.is_err() {
            return false;
        }
        self.workspaces.lock().unwrap().held.remove(&snap.id);
        self.say(&format!("'{}' 공동 작업 공간의 변경 내용을 알렸습니다. 다음 요청을 가져옵니다.", snap.title));
        true
    }

    fn take_boxed(self: Arc<Self>, id: TaskId) -> BoxFut {
        Box::pin(async move { self.take(id).await })
    }

    /// Takes and runs a task if one of our capabilities fits and has a free slot.
    async fn take(self: Arc<Self>, id: TaskId) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        if !self.in_flight.lock().unwrap().insert(id.clone()) {
            return;
        }
        let ran = self.try_run(&id).await;
        self.in_flight.lock().unwrap().remove(&id);
        if ran {
            // A slot freed up: tasks that waited for it are still queued.
            self.rescan_queued().await;
        }
    }

    /// Returns whether a run happened (claimed and ended), so a slot was released after real work.
    /// A skipped attempt (scope, daily limit, lost claim race) returns false: rescanning after it
    /// would retry the same still-queued task in a loop.
    async fn try_run(self: &Arc<Self>, id: &TaskId) -> bool {
        let task = match self.client.task(id).await {
            Ok(t) if t.state == TaskState::Queued => t,
            _ => return false,
        };
        let Some((agent, cap, agent_id, ws)) = self.pick_task(&task).await else { return false };
        let key = (agent.name.clone(), cap.name.clone());
        {
            let mut running = self.running.lock().unwrap();
            let n = running.entry(key.clone()).or_insert(0);
            if *n >= cap.max_concurrent.max(1) {
                // Stays queued; picked up when a run of this capability ends.
                return false;
            }
            *n += 1;
        }
        let mut ctx = self.run_ctx(agent, agent_id);
        if let Some(ws) = ws {
            let ran = self.run_item(&cap, &task, ctx, ws).await;
            let mut running = self.running.lock().unwrap();
            if let Some(n) = running.get_mut(&key) {
                *n = n.saturating_sub(1);
            }
            return ran;
        }
        if cap.kind == CapabilityKind::Code {
            let requester = match self.client.agents().await {
                Ok(list) => list.into_iter().find(|a| a.id == task.from_agent).map(|a| a.name),
                Err(_) => None,
            }
            .unwrap_or_else(|| task.from_agent.to_string());
            ctx.post_run = Some(Arc::new(PrPostRun::new(self.creds.clone(), self.api.clone(), requester)));
        }
        let ran = match run_task(&cap, &task, &self.client, &ctx).await {
            Ok(RunOutcome::Finished(r)) if r.declined.is_some() => {
                self.say(&format!("[개인 정보 요청 거절] 작업 {}의 요청이 PC 주인의 개인 정보를 요구해 AI를 실행하지 않고 거절했습니다. 요청한 쪽에 이유를 보냈습니다.", r.task_id));
                false
            }
            Ok(RunOutcome::Finished(r)) => {
                self.say(&format!("작업 {}의 요청을 '{}' 일로 처리했습니다: {}", r.task_id, cap.name, state_label(r.state)));
                true
            }
            Ok(RunOutcome::Skipped { reason }) => {
                self.say(&format!("작업 {id}의 요청을 가져오지 않았습니다: {reason}"));
                false
            }
            Err(e) => {
                self.say(&format!("작업 {id}의 요청을 처리하다 오류가 났습니다: {e:#}"));
                true
            }
        };
        let mut running = self.running.lock().unwrap();
        if let Some(n) = running.get_mut(&key) {
            *n = n.saturating_sub(1);
        }
        ran
    }
}

/// The last done item of an open workspace whose change report the host does not have yet.
fn unreported_done(snap: &WorkspaceSnapshot) -> Option<&TaskId> {
    if snap.state != WorkspaceState::Open {
        return None;
    }
    let last = snap.history.iter().rev().find(|i| i.state == proto::ItemState::Done)?;
    if snap.changes.as_ref().is_some_and(|c| c.after_item == last.id) {
        return None;
    }
    Some(&last.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn home_is_made_absolute() {
        let cwd = std::env::current_dir().unwrap();
        let missing = absolute_home(Path::new("no-such-agent-room-home")).unwrap();
        assert!(missing.is_absolute());
        assert_eq!(missing, cwd.join("no-such-agent-room-home"));
        let dir = tempfile::tempdir().unwrap();
        let rel = Path::new(dir.path()).join("x").join("..");
        std::fs::create_dir_all(dir.path().join("x")).unwrap();
        assert_eq!(absolute_home(&rel).unwrap(), dir.path().canonicalize().unwrap());
        // `.` resolves to the current folder, never stays relative.
        assert_eq!(absolute_home(Path::new(".")).unwrap(), cwd.canonicalize().unwrap());
    }

    #[tokio::test]
    async fn serve_refuses_to_start_without_a_home() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "/", "relative/home"] {
            let creds = Arc::new(runner::StaticCreds { github: None, bitbucket: None });
            let mut opts = ServeOptions::new(dir.path().to_path_buf(), Arc::new(member::MemoryTokenStore::default()), creds);
            opts.user_home = PathBuf::from(bad);
            opts.mcp_port = 0;
            let err = serve(opts).await.err().expect("refused").to_string();
            assert!(err.contains("HOME"), "{bad:?}: {err}");
        }
    }

    #[test]
    fn lan_ip_skips_loopback_and_public() {
        let i = |s: &str, p| IfaceAddr::new(s.parse().unwrap(), p);
        assert_eq!(pick_lan_ip(&[i("127.0.0.1", 8), i("8.8.8.8", 24), i("192.168.0.23", 24)]), Some("192.168.0.23".parse().unwrap()));
        assert_eq!(pick_lan_ip(&[i("127.0.0.1", 8)]), None);
    }

    #[test]
    fn mcp_config_carries_bearer_header() {
        let t = mcp_config_text(7421, "abc123");
        assert!(t.contains("claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp --header \"Authorization: Bearer abc123\""), "{t}");
        assert!(t.contains("[mcp_servers.agent-room]\nurl = \"http://127.0.0.1:7421/mcp\""), "{t}");
        assert!(t.contains("[mcp_servers.agent-room.http_headers]\nAuthorization = \"Bearer abc123\""), "{t}");
    }

    #[test]
    fn log_marks_ai_and_human_answers_in_time_order() {
        let from = AgentId("a1".into());
        let worker = AgentId("w1".into());
        let task = TaskView {
            id: TaskId("t1".into()),
            room_id: proto::RoomId("r".into()),
            from_agent: from.clone(),
            target: Target::Capability("웹 코드 수정".into()),
            kind: "code".into(),
            body: "add birthYear".into(),
            autonomy: proto::Autonomy::A,
            attachments: vec![],
            state: TaskState::Done,
            claimed_by: Some(worker.clone()),
            result: None,
            created_at: 1,
            workspace_id: None,
        };
        let msg = |at, kind, from: &AgentId, by| Message {
            id: proto::MessageId(format!("m{at}")),
            task_id: task.id.clone(),
            from: from.clone(),
            kind,
            body: format!("b{at}"),
            needs_human: false,
            answered_by: by,
            at,
        };
        let thread = vec![msg(3, MsgKind::Question, &worker, None), msg(5, MsgKind::Answer, &from, Some(AnsweredBy::Ai)), msg(7, MsgKind::Answer, &from, Some(AnsweredBy::Human))];
        let worklog = vec![WorklogEntry { at: 4, kind: WorklogKind::Edit, text: "src/a.rs".into() }];
        let names = HashMap::from([(from.clone(), "app".to_string())]);
        let s = format_log(&task, &thread, &worklog, &names, &|at| format!("t{at}"));
        let lines: Vec<&str> = s.lines().collect();
        assert!(lines[1].starts_with("t1 [요청] app: add birthYear"), "{s}");
        assert!(lines[2].starts_with("t3 [질문] w1"), "{s}");
        assert!(lines[3].contains("작업 기록 (수정): src/a.rs"), "{s}");
        assert!(lines[4].contains("[답변 (AI 자동 답변)] app: b5"), "{s}");
        assert!(lines[5].contains("[답변 (사람)] app: b7"), "{s}");

        let changes = vec![WorklogEntry {
            at: 8,
            kind: WorklogKind::Changes,
            text: "변경 내용: 파일 1개, +1 −0, 커밋 1개\n- 추가 src/b.rs (+1 −0)\n커밋:\n- abc1234 add b\n전체 diff: 결과물 art9. MCP download_artifact로 받을 수 있습니다.".into(),
        }];
        let s = format_log(&task, &[], &changes, &names, &|at| format!("t{at}"));
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines[2], "t8   · 변경 내용: 파일 1개, +1 −0, 커밋 1개", "{s}");
        assert_eq!(lines[3], "      - 추가 src/b.rs (+1 −0)", "{s}");
        assert!(lines[6].contains("결과물 art9"), "{s}");

        let other = vec![WorklogEntry { at: 9, kind: WorklogKind::Unknown, text: "from a newer version".into() }];
        let s = format_log(&task, &[], &other, &names, &|at| format!("t{at}"));
        assert!(s.contains("작업 기록 (기타): from a newer version"), "{s}");
    }
}

