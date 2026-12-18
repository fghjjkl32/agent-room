//! `serve` and host-side listeners keep working when events are missed or the host is away:
//! periodic rescans (B1), registration retry (B4) and the join-request catch-up after a lagged
//! event bus (B3/M-6). In-process host on loopback, fake agent, no keychain.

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
    let mut cfg = HostConfig::new(dir.to_path_buf(), format!("127.0.0.1:{port}").parse().unwrap(), ROOM.into());
    cfg.advertise_addr = Some("127.0.0.1".parse().unwrap());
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
