//! `serve` and host-side listeners keep working when events are missed or the host is away:
//! periodic rescans (B1), registration retry (B4) and the join-request catch-up after a lagged
//! event bus (B3/M-6). In-process host on loopback, fake agent, no keychain.

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use cli::{serve, watch_join_requests, ServeOptions, ServeTiming};
use host::{start_host, HostConfig, HostHandle};
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use runner::{ApiBases, StaticCreds};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CAP: &str = "이미지 생성";
const ROOM: &str = "테스트방";

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agent.sh").canonicalize().unwrap()
}

async fn start(dir: &Path, port: u16) -> HostHandle {
    start_with(dir, port, None).await
}

/// [`start`] with an injected clock (`None` = the real one).
async fn start_with(dir: &Path, port: u16, clock: Option<Arc<dyn host::Clock>>) -> HostHandle {
    let mut cfg = HostConfig::new(dir.to_path_buf(), format!("127.0.0.1:{port}").parse().unwrap(), ROOM.into());
    cfg.advertise_addr = Some("127.0.0.1".parse().unwrap());
    if let Some(c) = clock {
        cfg.clock = c;
    }
    start_host(cfg).await.unwrap()
}

async fn join(h: &HostHandle, home: &Path, name: &str, tokens: Arc<dyn TokenStore>) -> RoomClient {
    let mut events = h.subscribe();
    let opts = JoinOptions { allow_loopback: true, home: Some(home.to_path_buf()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&h.create_invite(), name, opts).await.unwrap();
    let id = pending.member_id().clone();
    loop {
        if let Event::MemberPending { member_id, .. } = events.recv().await.unwrap() {
            if member_id == id {
                break;
            }
        }
    }
    h.approve(&id).unwrap();
    pending.wait_approved().await.unwrap()
}

/// `web` lends a folder through the fake agent; returns the serve options for it.
fn lender_opts(home: &Path, lend: &Path, tokens: Arc<dyn TokenStore>, lines: Arc<Mutex<Vec<String>>>, timing: ServeTiming) -> ServeOptions {
    std::fs::write(
        home.join("runner.toml"),
        format!(
            "[[agent]]\nname = \"web-agent\"\nruntime = \"claude\"\ncommand_template = {:?}\n\n[[agent.capability]]\nname = \"{CAP}\"\nworkdir = {:?}\nkind = \"lending\"\n",
            format!("sh '{}' {{prompt_file}} claude", fake_agent().display()),
            lend.display().to_string()
        ),
    )
    .unwrap();
    let mut o = ServeOptions::new(home.to_path_buf(), tokens, Arc::new(StaticCreds { github: None, bitbucket: None }));
    o.user_home = lend.parent().unwrap().to_path_buf();
    o.mcp_port = 0;
    o.api = ApiBases::default();
    o.download_dir = Some(home.join("downloads"));
    o.output = Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_string()));
    o.timing = timing;
    o
}

async fn wait_until<F: Fn() -> Fut, Fut: std::future::Future<Output = bool>>(what: &str, lines: &Arc<Mutex<Vec<String>>>, f: F) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !f().await {
        assert!(Instant::now() < deadline, "{what}: timed out\nserve: {:#?}", lines.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rescan_takes_queued_work_without_any_event() {
    let host_dir = tempfile::tempdir().unwrap();
    let app_home = tempfile::tempdir().unwrap();
    let web_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let lend = work.path().canonicalize().unwrap().join("lend");
    std::fs::create_dir_all(&lend).unwrap();
    let h = start(host_dir.path(), 0).await;
    let web_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let app = join(&h, app_home.path(), "app", Arc::new(MemoryTokenStore::default())).await;
    let _web = join(&h, web_home.path(), "web", web_tokens.clone()).await;
    app.register_agents(&[AgentRegistration { name: "app-agent".into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();

    // No event connection at all: only the periodic rescan can find the task.
    let timing = ServeTiming { rescan_every: Duration::from_millis(300), listen_events: false, ..ServeTiming::default() };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let web_serve = serve(lender_opts(web_home.path(), &lend, web_tokens, lines.clone(), timing)).await.unwrap();

    let from = app.agents().await.unwrap().into_iter().find(|a| a.name == "app-agent").unwrap().id;
    let task = app
        .create_task(&NewTask { from_agent: from, target: Target::Capability(CAP.into()), kind: "lending".into(), body: "그림 하나".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    wait_until("task leaves the queue", &lines, || async { app.task(&task).await.unwrap().state == TaskState::Done }).await;

    web_serve.shutdown().await;
    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_registers_once_the_host_comes_back() {
    let host_dir = tempfile::tempdir().unwrap();
    let app_home = tempfile::tempdir().unwrap();
    let web_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let lend = work.path().canonicalize().unwrap().join("lend");
    std::fs::create_dir_all(&lend).unwrap();
    let h = start(host_dir.path(), 0).await;
    let port = h.addr.port();
    let web_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let app = join(&h, app_home.path(), "app", Arc::new(MemoryTokenStore::default())).await;
    let _web = join(&h, web_home.path(), "web", web_tokens.clone()).await;
    // The host PC is off when web starts serving.
    h.shutdown().await;

    let timing = ServeTiming {
        register_retry: Duration::from_millis(100),
        register_retry_max: Duration::from_millis(300),
        events: member::EventOptions { initial_backoff: Duration::from_millis(50), max_backoff: Duration::from_millis(200), ..member::EventOptions::default() },
        ..ServeTiming::default()
    };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let web_serve = serve(lender_opts(web_home.path(), &lend, web_tokens, lines.clone(), timing)).await.expect("serve starts while the host is away");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("연결될 때까지 계속 다시 시도합니다")), "{:#?}", lines.lock().unwrap());

    tokio::time::sleep(Duration::from_millis(500)).await;
    let h = start(host_dir.path(), port).await;
    wait_until("web's agent is registered", &lines, || async {
        app.agents().await.map(|list| list.iter().any(|a| a.name == "web-agent" && a.capabilities.iter().any(|c| c.name == CAP))).unwrap_or(false)
    })
    .await;
    wait_until("registration is reported", &lines, || async { lines.lock().unwrap().iter().any(|l| l.contains("에이전트를 방에 등록했습니다")) }).await;

    // And it takes work afterwards.
    app.register_agents(&[AgentRegistration { name: "app-agent".into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();
    let from = app.agents().await.unwrap().into_iter().find(|a| a.name == "app-agent").unwrap().id;
    let task = app
        .create_task(&NewTask { from_agent: from, target: Target::Capability(CAP.into()), kind: "lending".into(), body: "그림 하나".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    wait_until("task done", &lines, || async { app.task(&task).await.unwrap().state == TaskState::Done }).await;

    web_serve.shutdown().await;
    h.shutdown().await;
}

#[tokio::test]
async fn join_requests_survive_a_lagged_event_bus() {
    let host_dir = tempfile::tempdir().unwrap();
    let h = start(host_dir.path(), 0).await;
    let events = h.subscribe();
    // Flood the bus past its capacity before the listener reads anything, with a join among it.
    let c = reqwest::Client::builder().use_preconfigured_tls(member::pinned_tls_config(h.fingerprint)).build().unwrap();
    let r: serde_json::Value = c
        .post(format!("https://{}/v1/join", h.addr))
        .json(&serde_json::json!({"secret": h.create_invite().secret, "member_name": "민수"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = MemberId(r["member_id"].as_str().unwrap().to_string());
    for _ in 0..400 {
        h.set_scope_rules(vec![]).unwrap();
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let lister = h.pending_lister();
    let listener = tokio::spawn(watch_join_requests(events, lister, move |m, n| s.lock().unwrap().push((m, n))));
    let deadline = Instant::now() + Duration::from_secs(5);
    while seen.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the dropped join request was never shown");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(seen.lock().unwrap()[0], (id, "민수".to_string()));
    listener.abort();
    h.shutdown().await;
}

/// TCP forwarder whose target can be switched (another host, another certificate) and whose open
/// connections can be cut.
struct Proxy {
    port: u16,
    target: Arc<Mutex<std::net::SocketAddr>>,
    conns: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl Proxy {
    async fn start(target: std::net::SocketAddr) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = Arc::new(Mutex::new(target));
        let conns: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>> = Default::default();
        let (aim, keep) = (target.clone(), conns.clone());
        tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                let to = *aim.lock().unwrap();
                keep.lock().unwrap().push(tokio::spawn(async move {
                    if let Ok(mut out) = tokio::net::TcpStream::connect(to).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut out).await;
                    }
                }));
            }
        });
        Proxy { port, target, conns }
    }

    fn switch_to(&self, to: std::net::SocketAddr) {
        *self.target.lock().unwrap() = to;
        for h in self.conns.lock().unwrap().drain(..) {
            h.abort();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_host_certificate_stops_the_room_once_with_a_message() {
    let host_dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let web_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let lend = work.path().canonicalize().unwrap().join("lend");
    std::fs::create_dir_all(&lend).unwrap();
    let h = start(host_dir.path(), 0).await;
    let other = start(other_dir.path(), 0).await;
    let proxy = Proxy::start(h.addr).await;

    // web joins through the proxy, so its saved room points at the proxy's address.
    let web_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let mut events = h.subscribe();
    let mut invite = h.create_invite();
    invite.port = proxy.port;
    let opts = JoinOptions { allow_loopback: true, home: Some(web_home.path().to_path_buf()), tokens: Some(web_tokens.clone()), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&invite, "web", opts).await.unwrap();
    let id = pending.member_id().clone();
    loop {
        if let Event::MemberPending { member_id, .. } = events.recv().await.unwrap() {
            if member_id == id {
                break;
            }
        }
    }
    h.approve(&id).unwrap();
    pending.wait_approved().await.unwrap();

    let timing = ServeTiming {
        rescan_every: Duration::from_millis(150),
        events: member::EventOptions { initial_backoff: Duration::from_millis(20), max_backoff: Duration::from_millis(50), ..member::EventOptions::default() },
        ..ServeTiming::default()
    };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let web_serve = serve(lender_opts(web_home.path(), &lend, web_tokens, lines.clone(), timing)).await.unwrap();
    wait_until("web connected", &lines, || async { lines.lock().unwrap().iter().any(|l| l.contains("에 연결했습니다")) }).await;

    // The owner reset the host folder (new certificate) while web is serving.
    proxy.switch_to(other.addr);
    let stopped = |l: &String| l.contains("인증서 지문이 초대 코드와 다릅니다") && l.contains("더 이상 요청을 받지 않습니다");
    wait_until("the room stops with a message", &lines, || async { lines.lock().unwrap().iter().any(stopped) }).await;
    // Several rescan ticks later it is still said only once.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let n = lines.lock().unwrap().iter().filter(|l| stopped(l)).count();
    assert_eq!(n, 1, "{:#?}", lines.lock().unwrap());

    web_serve.shutdown().await;
    other.shutdown().await;
    h.shutdown().await;
}

/// A question on our own request that the AI could not settle reaches the app as a structured
/// signal as well as the `[사람 확인 필요]` line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_forwards_human_needed() {
    let host_dir = tempfile::tempdir().unwrap();
    let app_home = tempfile::tempdir().unwrap();
    let web_home = tempfile::tempdir().unwrap();
    let user_home = tempfile::tempdir().unwrap();
    let h = start(host_dir.path(), 0).await;
    let app_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let app = join(&h, app_home.path(), "app", app_tokens.clone()).await;
    let web = join(&h, web_home.path(), "web", Arc::new(MemoryTokenStore::default())).await;
    web.register_agents(&[AgentRegistration { name: "web-agent".into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();

    // app's agent answers questions on its own requests with the fake agent, which does not
    // reply for a plain question: the default answer then asks for a person.
    std::fs::write(
        app_home.path().join("runner.toml"),
        format!("[[agent]]\nname = \"app-agent\"\nruntime = \"custom\"\ncommand_template = {:?}\n", format!("sh '{}' {{prompt_file}}", fake_agent().display())),
    )
    .unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let mut o = ServeOptions::new(app_home.path().to_path_buf(), app_tokens, Arc::new(StaticCreds { github: None, bitbucket: None }));
    o.user_home = user_home.path().canonicalize().unwrap();
    o.mcp_port = 0;
    o.download_dir = Some(app_home.path().join("downloads"));
    let l = lines.clone();
    o.output = Arc::new(move |s: &str| l.lock().unwrap().push(s.to_string()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    o.human_needed = Some(tx);
    let served = serve(o).await.unwrap();
    // The question must arrive over app's event connection, so wait until it is open.
    let me = app.member_id().clone();
    wait_until("app online", &lines, || {
        let online = h.members().unwrap().iter().any(|m| m.id == me && m.online);
        async move { online }
    })
    .await;

    let agents = app.agents().await.unwrap();
    let find = |n: &str| agents.iter().find(|a| a.name == n).map(|a| a.id.clone()).unwrap();
    let (mine, worker) = (find("app-agent"), find("web-agent"));
    let task = app
        .create_task(&NewTask { from_agent: mine, target: Target::Agent(worker.clone()), kind: "code".into(), body: "원래 요청".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    web.claim(&task, &worker).await.unwrap();
    let q = PostMessage { from: worker, kind: MsgKind::Question, body: "배포까지 해도 될까요?".into(), needs_human: false, answered_by: None };
    web.post_message(&task, &q).await.unwrap();

    let got = tokio::time::timeout(Duration::from_secs(60), rx.recv()).await.unwrap_or_else(|_| panic!("no signal\nserve: {:#?}", lines.lock().unwrap()));
    assert_eq!(got.map(|n| n.task_id), Some(task.clone()));
    wait_until("human-needed line", &lines, || {
        let lines = lines.clone();
        let task = task.clone();
        async move { lines.lock().unwrap().iter().any(|l| l.starts_with("[사람 확인 필요]") && l.contains(task.as_str())) }
    })
    .await;
    served.shutdown().await;
    h.shutdown().await;
}

// ---------- shared workspaces in `serve` (Task 8) ----------

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::Router;
use runner::HostCreds;
use std::process::Command;

const CODE_CAP: &str = "웹 코드 수정";
const ORIGIN: &str = "https://github.com/exampleco/web.git";
const PR_URL: &str = "https://github.com/exampleco/web/pull/7";

#[derive(Clone, Default)]
struct Mock {
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Mock {
    fn prs(&self) -> usize {
        self.seen.lock().unwrap().iter().filter(|(m, p)| m == "POST" && p.ends_with("/pulls")).count()
    }
}

async fn record(State(m): State<Mock>, method: Method, uri: Uri) -> axum::response::Response {
    m.seen.lock().unwrap().push((method.to_string(), uri.path().to_string()));
    if method == Method::GET {
        // "Is there an open PR for this branch?": none yet.
        return (StatusCode::OK, axum::Json(serde_json::json!([]))).into_response();
    }
    (StatusCode::CREATED, axum::Json(serde_json::json!({ "html_url": PR_URL }))).into_response()
}

async fn mock_github() -> (ApiBases, Mock) {
    let mock = Mock::default();
    let app = Router::new().fallback(record).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (ApiBases { github: base.clone(), bitbucket: base }, mock)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repo whose GitHub-looking `origin` is redirected to a local bare repo.
fn code_repo(root: &Path) -> PathBuf {
    let bare = root.join("origin.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let repo = root.join("web");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "owner"]);
    git(&repo, &["config", "user.email", "owner@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(&repo, &["remote", "add", "origin", ORIGIN]);
    git(&repo, &["config", &format!("url.file://{}.insteadOf", bare.display()), ORIGIN]);
    git(&repo, &["push", "-q", "origin", "main"]);
    repo.canonicalize().unwrap()
}

/// One host; `web` owns a code capability on a repo and runs `serve`, `app` and `design` join
/// its shared workspace as participants.
struct WsRoom {
    h: HostHandle,
    web: RoomClient,
    app: RoomClient,
    design: RoomClient,
    web_home: tempfile::TempDir,
    work: tempfile::TempDir,
    repo: PathBuf,
    web_tokens: Arc<dyn TokenStore>,
    api: ApiBases,
    mock: Mock,
    lines: Arc<Mutex<Vec<String>>>,
    _dirs: Vec<tempfile::TempDir>,
}

impl WsRoom {
    async fn new() -> WsRoom {
        WsRoom::with_clock(None).await
    }

    /// [`WsRoom::new`] on a host with the given clock (`None` = the real one).
    async fn with_clock(clock: Option<Arc<dyn host::Clock>>) -> WsRoom {
        let host_dir = tempfile::tempdir().unwrap();
        let app_home = tempfile::tempdir().unwrap();
        let design_home = tempfile::tempdir().unwrap();
        let web_home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let h = start_with(host_dir.path(), 0, clock).await;
        let web_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
        let web = join(&h, web_home.path(), "web", web_tokens.clone()).await;
        let app = join(&h, app_home.path(), "app", Arc::new(MemoryTokenStore::default())).await;
        let design = join(&h, design_home.path(), "design", Arc::new(MemoryTokenStore::default())).await;
        let repo = code_repo(&work.path().canonicalize().unwrap());
        std::fs::write(
            web_home.path().join("runner.toml"),
            format!(
                "[[agent]]\nname = \"web-agent\"\nruntime = \"claude\"\ncommand_template = {:?}\n\n[[agent.capability]]\nname = \"{CODE_CAP}\"\nworkdir = {:?}\nkind = \"code\"\n",
                format!("sh '{}' {{prompt_file}} claude", fake_agent().display()),
                repo.display().to_string()
            ),
        )
        .unwrap();
        let (api, mock) = mock_github().await;
        WsRoom { h, web, app, design, web_home, work, repo, web_tokens, api, mock, lines: Arc::default(), _dirs: vec![host_dir, app_home, design_home] }
    }

    async fn serve(&self) -> cli::ServeHandle {
        let creds = StaticCreds { github: Some(HostCreds::GitHub { token: "tok-ws".into() }), bitbucket: None };
        let mut o = ServeOptions::new(self.web_home.path().to_path_buf(), self.web_tokens.clone(), Arc::new(creds));
        o.user_home = self.work.path().canonicalize().unwrap();
        o.mcp_port = 0;
        o.api = self.api.clone();
        o.download_dir = Some(self.web_home.path().join("downloads"));
        let lines = self.lines.clone();
        o.output = Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_string()));
        // Quick reconnects: some tests restart the host under a running serve.
        let events = member::EventOptions { initial_backoff: Duration::from_millis(50), max_backoff: Duration::from_millis(200), ..member::EventOptions::default() };
        o.timing = ServeTiming { rescan_every: Duration::from_millis(500), events, ..ServeTiming::default() };
        let served = serve(o).await.unwrap();
        // Events reach serve only once its event connection is open.
        let me = self.web.member_id().clone();
        let h = &self.h;
        wait_until("web online", &self.lines, || {
            let online = h.members().unwrap().iter().any(|m| m.id == me && m.online);
            async move { online }
        })
        .await;
        served
    }

    async fn create(&self) -> WorkspaceId {
        let agent = self.web.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;
        let members = vec![self.app.member_id().clone(), self.design.member_id().clone()];
        self.web.create_workspace(&NewWorkspace { agent_id: agent, capability: CODE_CAP.into(), title: "로그인 화면".into(), members }).await.unwrap().id
    }

    async fn wait_snap(&self, what: &str, ws: &WorkspaceId, f: impl Fn(&WorkspaceSnapshot) -> bool) -> WorkspaceSnapshot {
        // Long enough for a rerun of a `SLEEP` item (30 s) after a restart.
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let s = self.app.workspace(ws).await.unwrap();
            if f(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "{what}: timed out\nsnapshot: {s:#?}\nserve: {:#?}", self.lines.lock().unwrap());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn ws_dir(&self, ws: &WorkspaceId) -> PathBuf {
        self.web_home.path().join("workspaces").join(ws.as_str())
    }

    fn has_branch(&self, ws: &WorkspaceId) -> bool {
        Command::new("git").arg("-C").arg(&self.repo).args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/agent-room/ws-{ws}")]).status().unwrap().success()
    }
}

fn done(s: &WorkspaceSnapshot, n: usize) -> bool {
    s.history.iter().filter(|i| i.state == ItemState::Done).count() >= n
}

/// `n` items are done and the changes after the last one are reported (its commit is official).
fn reported(s: &WorkspaceSnapshot, n: usize) -> bool {
    done(s, n) && s.changes.as_ref().map(|c| &c.after_item) == s.history.last().map(|i| &i.id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_runs_workspace_items_in_order() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    let a = r.app.workspace_request(&ws, "첫째\nTOUCH one.txt").await.unwrap();
    let b = r.design.workspace_request(&ws, "둘째\nTOUCH two.txt").await.unwrap();
    let c = r.app.workspace_request(&ws, "셋째\nTOUCH three.txt").await.unwrap();

    // An item's commit lands in the snapshot with the change report that follows its end.
    let s = r.wait_snap("three items done and reported", &ws, |s| done(s, 3) && s.changes.as_ref().is_some_and(|ch| ch.after_item == c.id)).await;
    let ids: Vec<&TaskId> = s.history.iter().map(|i| &i.id).collect();
    assert_eq!(ids, vec![&a.id, &b.id, &c.id], "{s:#?}");
    assert!(s.history.iter().all(|i| i.state == ItemState::Done && i.commit.is_some()), "{s:#?}");
    // One commit per item on the workspace branch, each on top of the one before.
    let base = s.base_commit.clone().unwrap();
    let log = git(&r.repo, &["log", "--format=%s", &format!("{base}..agent-room/ws-{ws}")]);
    let subjects: Vec<&str> = log.lines().collect();
    assert_eq!(subjects, vec!["agent-room: 셋째", "agent-room: 둘째", "agent-room: 첫째"], "{log}");
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(3), "{:#?}", s.changes);

    served.shutdown().await;
    r.h.shutdown().await;
}

/// With two run slots the next item is announced while the previous one still reports its
/// changes. Serve keeps one item of a workspace in flight, report included: every item builds on
/// the one before, so no done item's commit is dropped by the next item's reset.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_slots_never_drop_a_done_items_commit() {
    let r = WsRoom::new().await;
    let toml = r.web_home.path().join("runner.toml");
    let cfg = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{cfg}max_concurrent = 2\n")).unwrap();
    let served = r.serve().await;
    let ws = r.create().await;
    let mut ids = Vec::new();
    for (i, who) in ["가", "나", "다", "라", "마"].iter().enumerate() {
        let client = if i % 2 == 0 { &r.app } else { &r.design };
        ids.push(client.workspace_request(&ws, &format!("{who}\nTOUCH f{i}.txt")).await.unwrap().id);
    }
    let last = ids.last().unwrap().clone();
    let s = r.wait_snap("five items done and reported", &ws, |s| done(s, 5) && s.changes.as_ref().is_some_and(|c| c.after_item == last)).await;
    let base = s.base_commit.clone().unwrap();
    let log = git(&r.repo, &["log", "--format=%s", &format!("{base}..agent-room/ws-{ws}")]);
    assert_eq!(log.lines().collect::<Vec<_>>(), vec!["agent-room: 마", "agent-room: 라", "agent-room: 다", "agent-room: 나", "agent-room: 가"], "{log}");
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(5), "{:#?}", s.changes);
    let refused = r.lines.lock().unwrap().iter().filter(|l| l.contains("가져오지 않았습니다")).count();
    assert_eq!(refused, 0, "{:#?}", r.lines.lock().unwrap());

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The host's stop sends no task event: serve learns it from `workspace_changed`, wakes the
/// item's heartbeat (30 s interval here), gets `stale_lease` and stops the AI at once. The next
/// item can only run once that run ended (one run at a time), long before the 30 s sleep or beat.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_stop_event_interrupts() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    let slow = r.app.workspace_request(&ws, "오래 걸림\nSLEEP").await.unwrap();
    let next = r.design.workspace_request(&ws, "다음\nTOUCH next.txt").await.unwrap();
    r.wait_snap("slow item runs", &ws, |s| s.current.as_ref().is_some_and(|i| i.id == slow.id && i.state == ItemState::Running)).await;
    // Let the AI start its sleep.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let stopped_at = Instant::now();
    r.web.workspace_stop(&ws, &slow.id).await.unwrap();
    let s = r.wait_snap("slow item stopped", &ws, |s| s.history.iter().any(|i| i.id == slow.id && i.state == ItemState::Stopped)).await;
    assert!(stopped_at.elapsed() < Duration::from_secs(3), "{s:#?}");
    let s = r.wait_snap("next item done", &ws, |s| s.history.iter().any(|i| i.id == next.id && i.state == ItemState::Done)).await;
    assert!(stopped_at.elapsed() < Duration::from_secs(12), "the stopped run ended only after {:?}\n{s:#?}", stopped_at.elapsed());
    // Nothing of the stopped item stays: only the next item's commit is on the branch.
    let base = s.base_commit.clone().unwrap();
    let log = git(&r.repo, &["log", "--format=%s", &format!("{base}..agent-room/ws-{ws}")]);
    assert_eq!(log.lines().collect::<Vec<_>>(), vec!["agent-room: 다음"], "{log}");

    served.shutdown().await;
    r.h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_finishes_on_finish() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    r.app.workspace_request(&ws, "버튼 추가\nTOUCH button.txt").await.unwrap();
    r.wait_snap("item done", &ws, |s| reported(s, 1)).await;

    r.web.workspace_finish(&ws).await.unwrap();
    let s = r.wait_snap("finished", &ws, |s| s.phase == WorkspacePhase::Finished).await;
    assert_eq!(s.pr_url.as_deref(), Some(PR_URL), "{s:#?}");
    assert_eq!(r.mock.prs(), 1, "{:?}", r.mock.seen.lock().unwrap());
    // The worktree goes (just after the result is reported), the local branch stays.
    wait_until("worktree removed", &r.lines, || {
        let gone = !r.ws_dir(&ws).exists();
        async move { gone }
    })
    .await;
    assert!(r.has_branch(&ws));
    // More workspace events do not finish it again.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(r.mock.prs(), 1, "{:?}", r.mock.seen.lock().unwrap());

    served.shutdown().await;
    r.h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_discards_on_close() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    r.app.workspace_request(&ws, "버튼 추가\nTOUCH button.txt").await.unwrap();
    r.wait_snap("item done", &ws, |s| reported(s, 1)).await;
    assert!(r.ws_dir(&ws).exists() && r.has_branch(&ws));

    r.web.workspace_close(&ws).await.unwrap();
    wait_until("worktree and branch removed", &r.lines, || {
        let gone = !r.ws_dir(&ws).exists() && !r.has_branch(&ws);
        async move { gone }
    })
    .await;
    assert_eq!(r.mock.prs(), 0);

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The owner finished (and closed another workspace) while serve was not running: the next serve
/// finds both on start and handles them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_finishes_pending_on_startup() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    r.app.workspace_request(&ws, "버튼 추가\nTOUCH button.txt").await.unwrap();
    r.wait_snap("item done", &ws, |s| reported(s, 1)).await;
    served.shutdown().await;

    r.web.workspace_finish(&ws).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.mock.prs(), 0);
    let served = r.serve().await;
    let s = r.wait_snap("finished after restart", &ws, |s| s.phase == WorkspacePhase::Finished).await;
    assert_eq!(s.pr_url.as_deref(), Some(PR_URL), "{s:#?}");
    assert_eq!(r.mock.prs(), 1, "{:?}", r.mock.seen.lock().unwrap());
    wait_until("worktree removed", &r.lines, || {
        let gone = !r.ws_dir(&ws).exists();
        async move { gone }
    })
    .await;

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The app stopped after an item ended but before its changes were reported: the next serve
/// reports them first (the host's `head` would otherwise lose that commit), then builds the next
/// item on top of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_reports_missing_changes_after_restart() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    served.shutdown().await;

    // What a run that died just before its report leaves: a done item, its commit in the
    // workspace worktree, no change report on the host.
    let first = r.app.workspace_request(&ws, "첫째").await.unwrap();
    let agent = r.web.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;
    let lease = r.web.claim(&first.id, &agent).await.unwrap().lease_id;
    let wt = runner::worktree::open_workspace(&r.repo, r.web_home.path(), &ws, None).unwrap();
    r.web.workspace_set_base(&ws, &wt.base).await.unwrap();
    std::fs::write(wt.workdir.join("first.txt"), "first\n").unwrap();
    git(&wt.workdir, &["add", "first.txt"]);
    git(&wt.workdir, &["commit", "-q", "-m", "agent-room: 첫째"]);
    let first_commit = git(&wt.workdir, &["rev-parse", "HEAD"]).trim().to_string();
    r.web.finish(&first.id, TaskState::Done, "끝", &lease).await.unwrap();
    let second = r.design.workspace_request(&ws, "둘째\nTOUCH second.txt").await.unwrap();
    assert!(r.app.workspace(&ws).await.unwrap().changes.is_none());

    let served = r.serve().await;
    let s = r.wait_snap("second item done and reported", &ws, |s| s.changes.as_ref().is_some_and(|c| c.after_item == second.id)).await;
    let log = git(&r.repo, &["log", "--format=%s", &format!("{}..agent-room/ws-{ws}", wt.base)]);
    assert_eq!(log.lines().collect::<Vec<_>>(), vec!["agent-room: 둘째", "agent-room: 첫째"], "{log}");
    let parent = git(&r.repo, &["rev-parse", &format!("agent-room/ws-{ws}~1")]);
    assert_eq!(parent.trim(), first_commit);
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(2), "{:#?}", s.changes);
    let held = r.lines.lock().unwrap().iter().filter(|l| l.contains("변경 내용을 방 서버에 알리지 못했습니다")).count();
    assert_eq!(held, 1, "said once per hold: {:#?}", r.lines.lock().unwrap());

    served.shutdown().await;
    r.h.shutdown().await;
}

/// Commits on the workspace branch after `base` that touch `file`.
fn commits_touching(repo: &Path, ws: &WorkspaceId, base: &str, file: &str) -> usize {
    git(repo, &["log", "--format=%H", &format!("{base}..agent-room/ws-{ws}"), "--", file]).lines().count()
}

/// The owner's serve dies while an item runs (its AI already wrote `r.txt`, uncommitted). The
/// lease runs out: the item goes back to the front with the requeue notice. The next serve runs
/// it again from `head`, and its commit lands once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_serve_restart_reruns_item_once() {
    let clock = Arc::new(host::ManualClock::starting_now());
    let r = WsRoom::with_clock(Some(clock.clone() as Arc<dyn host::Clock>)).await;
    let served = r.serve().await;
    let ws = r.create().await;
    let item = r.app.workspace_request(&ws, "다시 실행\nSLEEP\nTOUCH r.txt").await.unwrap();
    r.wait_snap("item runs", &ws, |s| s.current.as_ref().is_some_and(|i| i.id == item.id)).await;
    let wt = r.ws_dir(&ws).join("wt");
    wait_until("the AI wrote r.txt", &r.lines, || {
        let there = wt.join("r.txt").exists();
        async move { there }
    })
    .await;
    served.shutdown().await;

    clock.advance(host::LEASE_MS + 1);
    assert_eq!(r.h.sweep_now().unwrap(), 1);
    let s = r.app.workspace(&ws).await.unwrap();
    assert!(s.current.is_none(), "{s:#?}");
    assert_eq!(s.queue.first().map(|i| &i.id), Some(&item.id), "{s:#?}");
    assert_eq!(s.phase, WorkspacePhase::Queued);
    let notice = "주인의 PC 연결이 끊겨 작업을 다시 기다립니다.";
    assert!(s.conversation.iter().any(|m| m.kind == WsMsgKind::System && m.body == notice), "{s:#?}");

    let served = r.serve().await;
    let s = r.wait_snap("item done again and reported", &ws, |s| reported(s, 1)).await;
    assert_eq!(s.history.iter().filter(|i| i.id == item.id).count(), 1);
    assert_eq!(s.history[0].state, ItemState::Done, "{s:#?}");
    let base = s.base_commit.clone().unwrap();
    assert_eq!(commits_touching(&r.repo, &ws, &base, "r.txt"), 1);
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(1), "{:#?}", s.changes);
    assert_eq!(s.conversation.iter().filter(|m| m.body == notice).count(), 1, "{s:#?}");

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The host stops while an item runs and comes back on the same data folder after the lease ran
/// out (its clock is past it). `seq` does not go back, the item runs once more and lands once,
/// and the owner and a participant read the same snapshot bytes at the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_restart_mid_item_keeps_seq_and_reruns() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    let item = r.app.workspace_request(&ws, "방장 재시작\nSLEEP\nTOUCH h.txt").await.unwrap();
    let before = r.wait_snap("item runs", &ws, |s| s.current.as_ref().is_some_and(|i| i.id == item.id)).await.seq;

    let port = r.h.addr.port();
    let WsRoom { h, web, app, design, web_home, work, repo, web_tokens, api, mock, lines, _dirs } = r;
    h.shutdown().await;
    let clock = Arc::new(host::ManualClock::new(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 + host::LEASE_MS + 1,
    ));
    let h = start_with(_dirs[0].path(), port, Some(clock as Arc<dyn host::Clock>)).await;
    let r = WsRoom { h, web, app, design, web_home, work, repo, web_tokens, api, mock, lines, _dirs };

    let s = r.app.workspace(&ws).await.unwrap();
    assert!(s.seq > before, "seq went from {before} to {}", s.seq);
    let s = r.wait_snap("item done again and reported", &ws, |s| reported(s, 1)).await;
    assert!(s.seq > before);
    assert_eq!(s.history.len(), 1, "{s:#?}");
    assert_eq!(s.history[0].state, ItemState::Done, "{s:#?}");
    let base = s.base_commit.clone().unwrap();
    assert_eq!(commits_touching(&r.repo, &ws, &base, "h.txt"), 1);
    // It ran again (the restarted host took it back), not on the old lease.
    assert_eq!(s.conversation.iter().filter(|m| m.body == "주인의 PC 연결이 끊겨 작업을 다시 기다립니다.").count(), 1, "{s:#?}");
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(1), "{:#?}", s.changes);

    // Same bytes for the owner and a participant (read until no write lands in between).
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (owner, app) = (r.web.workspace_raw(&ws).await.unwrap(), r.app.workspace_raw(&ws).await.unwrap());
        let seq = |b: &[u8]| serde_json::from_slice::<WorkspaceSnapshot>(b).unwrap().seq;
        if seq(&owner) == seq(&app) {
            assert_eq!(owner, app);
            break;
        }
        assert!(Instant::now() < deadline, "seq kept moving");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The last done item was never reported and its worktree is gone, its branch left: serve
/// re-attaches the branch and reports it, then runs the next item on top of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_reports_from_the_branch_when_the_worktree_is_gone() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    served.shutdown().await;

    let first = r.app.workspace_request(&ws, "첫째").await.unwrap();
    let agent = r.web.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;
    let lease = r.web.claim(&first.id, &agent).await.unwrap().lease_id;
    let wt = runner::worktree::open_workspace(&r.repo, r.web_home.path(), &ws, None).unwrap();
    r.web.workspace_set_base(&ws, &wt.base).await.unwrap();
    std::fs::write(wt.workdir.join("first.txt"), "first\n").unwrap();
    git(&wt.workdir, &["add", "first.txt"]);
    git(&wt.workdir, &["commit", "-q", "-m", "agent-room: 첫째"]);
    r.web.finish(&first.id, TaskState::Done, "끝", &lease).await.unwrap();
    runner::workspace::discard_workspace(r.web_home.path(), &r.repo, &ws, false).unwrap();
    let second = r.design.workspace_request(&ws, "둘째\nTOUCH second.txt").await.unwrap();

    let served = r.serve().await;
    let s = r.wait_snap("second item reported", &ws, |s| s.changes.as_ref().is_some_and(|c| c.after_item == second.id)).await;
    let log = git(&r.repo, &["log", "--format=%s", &format!("{}..agent-room/ws-{ws}", wt.base)]);
    assert_eq!(log.lines().collect::<Vec<_>>(), vec!["agent-room: 둘째", "agent-room: 첫째"], "{log}");
    assert_eq!(s.changes.as_ref().map(|c| c.commits.len()), Some(2), "{:#?}", s.changes);
    assert!(!r.lines.lock().unwrap().iter().any(|l| l.contains("알릴 수 없습니다")), "{:#?}", r.lines.lock().unwrap());

    served.shutdown().await;
    r.h.shutdown().await;
}

/// The last done item was never reported and its worktree and branch are gone: nothing can
/// report it, so serve says so once. Neither the next item (`changes_pending` on claim) nor
/// finishing can go on; closing still ends the workspace.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn serve_says_once_when_an_unreported_item_cannot_be_reported() {
    let r = WsRoom::new().await;
    let served = r.serve().await;
    let ws = r.create().await;
    served.shutdown().await;

    let first = r.app.workspace_request(&ws, "첫째").await.unwrap();
    let agent = r.web.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;
    let lease = r.web.claim(&first.id, &agent).await.unwrap().lease_id;
    let wt = runner::worktree::open_workspace(&r.repo, r.web_home.path(), &ws, None).unwrap();
    r.web.workspace_set_base(&ws, &wt.base).await.unwrap();
    r.web.finish(&first.id, TaskState::Done, "끝", &lease).await.unwrap();
    runner::workspace::discard_workspace(r.web_home.path(), &r.repo, &ws, true).unwrap();
    let e = r.web.workspace_finish(&ws).await.unwrap_err();
    assert_eq!(e.code(), Some("changes_pending"), "{e}");

    let served = r.serve().await;
    let said = "이 PC 에 작업 복사본과 브랜치가 없습니다";
    wait_until("serve says the report is impossible", &r.lines, || {
        let n = r.lines.lock().unwrap().iter().filter(|l| l.contains(said)).count();
        async move { n > 0 }
    })
    .await;
    // More events and rescans do not repeat it.
    r.app.workspace_post(&ws, &WorkspacePost { body: "아직인가요?".into(), reply_to: None }).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(r.lines.lock().unwrap().iter().filter(|l| l.contains(said)).count(), 1, "{:#?}", r.lines.lock().unwrap());
    let e = r.web.workspace_finish(&ws).await.unwrap_err();
    assert_eq!(e.code(), Some("changes_pending"), "{e}");
    // The next item is not taken (serve does not try; the host would refuse it).
    let second = r.design.workspace_request(&ws, "둘째\nTOUCH second.txt").await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let s = r.app.workspace(&ws).await.unwrap();
    assert!(s.current.is_none() && s.queue.first().map(|i| &i.id) == Some(&second.id), "{s:#?}");
    assert_eq!(r.web.claim(&second.id, &agent).await.unwrap_err().code(), Some("changes_pending"));
    assert!(!r.lines.lock().unwrap().iter().any(|l| l.contains("가져오지 않았습니다")), "{:#?}", r.lines.lock().unwrap());
    r.web.workspace_close(&ws).await.unwrap();

    served.shutdown().await;
    r.h.shutdown().await;
}
