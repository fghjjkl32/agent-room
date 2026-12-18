//! The event bridge on a loopback room (Task 9).

use appcore::hosted::NetCfg;
use appcore::join::self_join;
use appcore::notify::{Notice, UiEvent};
use appcore::serve_sup::ServeSupervisor;
use appcore::{App, AppConfig};
use cli::ServeOptions;
use member::{MemoryTokenStore, RoomClient, TokenStore};
use proto::{AgentId, AgentRegistration, MemberId, NewTask, TaskState, Target};
use runner::{HumanNeeded, StaticCreds};
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn register(c: &RoomClient, name: &str) -> AgentId {
    c.register_agents(&[AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();
    c.agents().await.unwrap().into_iter().find(|a| a.name == name).unwrap().id
}

async fn wait_for<T: Clone + std::fmt::Debug>(what: &str, seen: &Arc<Mutex<Vec<T>>>, f: impl Fn(&T) -> bool) -> T {
    for _ in 0..100 {
        if let Some(x) = seen.lock().unwrap().iter().find(|x| f(x)) {
            return x.clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}: not seen in {:#?}", seen.lock().unwrap());
}

#[tokio::test]
async fn bridge_emits_member_pending_and_thread_updated() {
    let (oh, sh) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let (htx, hrx) = tokio::sync::mpsc::unbounded_channel();
    let (h, t) = (oh.path().to_path_buf(), tokens.clone());
    let serve = ServeSupervisor::new(Box::new(move || ServeOptions::new(h.clone(), t.clone(), Arc::new(StaticCreds { github: None, bitbucket: None }))));
    let net = NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None };
    let app = App::new(AppConfig { home: oh.path().to_path_buf(), tokens: tokens.clone(), net, download_dir: oh.path().join("dl"), human_needed: Some(hrx) }, serve);

    let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let ui: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
    let (n, u) = (notices.clone(), ui.clone());
    let on_notice = Arc::new(move |x: Notice| n.lock().unwrap().push(x));
    let on_ui = Arc::new(move |x: UiEvent| u.lock().unwrap().push(x));

    let (room, _) = app.hosted.create("팀", proto::Autonomy::A, &[]).await.unwrap();
    let first = app.spawn_bridge(on_notice.clone(), on_ui.clone()).await;
    // The app joining its own room is approved at once and is not a join request.
    self_join(&app.home, &app.hosted, &room, "방장", tokens.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());
    assert!(!ui.lock().unwrap().iter().any(|e| matches!(e, UiEvent::MemberPending { .. })));

    // What serve does after a join: restart, then a new bridge that also listens as a member.
    drop(first);
    let _bridge = app.spawn_bridge(on_notice, on_ui).await;
    let owner = app.client(&room).await.unwrap();
    let mine = register(&owner, "owner-agent").await;

    let invite = app.hosted.create_invite(&room).unwrap();
    let pending = cli::join_room(sh.path(), &invite, "민수", true, Arc::new(MemoryTokenStore::default()), None).await.unwrap();
    let member_id = MemberId(pending.member_id().to_string());
    let got = wait_for("member-pending", &ui, |e| matches!(e, UiEvent::MemberPending { .. })).await;
    assert_eq!(got, UiEvent::MemberPending { room: room.clone(), member_id: member_id.clone(), name: "민수".into() });
    let n = wait_for("join notice", &notices, |n| n.kind == "member_pending").await;
    assert_eq!((n.title.as_str(), n.body.as_str()), ("참여 요청", "민수 님이 '팀' 방에 참여하려고 합니다."));

    app.hosted.approve(&room, &member_id).unwrap();
    let stranger = pending.wait_approved().await.unwrap();
    let theirs = register(&stranger, "minsu-agent").await;
    let task = owner.create_task(&NewTask { from_agent: mine, target: Target::Agent(theirs.clone()), kind: "code".into(), body: "로그인 고치기".into(), autonomy: None, attachments: vec![] }).await.unwrap();
    // The claim is announced to everyone in the room.
    let lease = stranger.claim(&task, &theirs).await.unwrap().lease_id;
    let updated = UiEvent::ThreadUpdated { room: room.clone(), task: task.clone() };
    wait_for("thread-updated", &ui, |e| *e == updated).await;
    htx.send(HumanNeeded { task_id: task.clone() }).unwrap();
    let h = wait_for("human notice", &notices, |n| n.kind == "human_needed").await;
    assert_eq!(h.body, "'로그인 고치기' 작업에 AI 가 확실히 답하지 못한 질문이 있습니다.");
    stranger.finish(&task, TaskState::Done, "됐습니다", &lease).await.unwrap();
    let done = wait_for("done notice", &notices, |n| n.kind == "task_done").await;
    assert_eq!((done.body.as_str(), done.room.as_ref(), done.task.as_ref()), ("'로그인 고치기' 작업이 끝났습니다.", Some(&room), Some(&task)));
    assert_eq!(notices.lock().unwrap().iter().filter(|n| n.kind == "member_pending").count(), 1);
    app.hosted.shutdown_all().await;
}

#[tokio::test]
async fn restarted_bridge_notifies_what_it_missed_but_not_history() {
    let oh = tempfile::tempdir().unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let (h, t) = (oh.path().to_path_buf(), tokens.clone());
    let serve = ServeSupervisor::new(Box::new(move || ServeOptions::new(h.clone(), t.clone(), Arc::new(StaticCreds { github: None, bitbucket: None }))));
    let net = NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None };
    let app = App::new(AppConfig { home: oh.path().to_path_buf(), tokens: tokens.clone(), net, download_dir: oh.path().join("dl"), human_needed: None }, serve);
    let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let n = notices.clone();
    let on_notice = Arc::new(move |x: Notice| n.lock().unwrap().push(x));
    let on_ui = Arc::new(|_: UiEvent| {});

    let (room, _) = app.hosted.create("팀", proto::Autonomy::A, &[]).await.unwrap();
    self_join(&app.home, &app.hosted, &room, "방장", tokens.clone()).await.unwrap();
    let owner = app.client(&room).await.unwrap();
    let reg = |name: &str| AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: vec![] };
    owner.register_agents(&[reg("sender"), reg("worker")]).await.unwrap();
    let agents = owner.agents().await.unwrap();
    let id = |name: &str| agents.iter().find(|a| a.name == name).unwrap().id.clone();
    let (sender, worker) = (id("sender"), id("worker"));
    let finished = |body: &'static str| {
        let (owner, sender, worker) = (owner.clone(), sender.clone(), worker.clone());
        async move {
            let task = owner.create_task(&NewTask { from_agent: sender, target: Target::Agent(worker.clone()), kind: "code".into(), body: body.into(), autonomy: None, attachments: vec![] }).await.unwrap();
            let lease = owner.claim(&task, &worker).await.unwrap().lease_id;
            owner.finish(&task, TaskState::Done, "됐습니다", &lease).await.unwrap();
            task
        }
    };

    // Finished before the app listened: history, not news.
    finished("예전 일").await;
    let first = app.spawn_bridge(on_notice.clone(), on_ui.clone()).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(notices.lock().unwrap().is_empty(), "{:?}", notices.lock().unwrap());

    // Finished while no bridge listened (serve restarting): told once the next bridge starts.
    drop(first);
    let missed = finished("놓친 일").await;
    let _second = app.spawn_bridge(on_notice, on_ui).await;
    let done = wait_for("missed done", &notices, |n| n.kind == "task_done").await;
    assert_eq!((done.task.as_ref(), done.body.as_str()), (Some(&missed), "'놓친 일' 작업이 끝났습니다."));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(notices.lock().unwrap().len(), 1, "{:?}", notices.lock().unwrap());
    app.hosted.shutdown_all().await;
}

/// An app hosting "팀", joined as "방장", whose agent `coder` has the code capability `web`.
async fn ws_app(home: &std::path::Path) -> (App, proto::RoomId, RoomClient, AgentId) {
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let (h, t) = (home.to_path_buf(), tokens.clone());
    let serve = ServeSupervisor::new(Box::new(move || ServeOptions::new(h.clone(), t.clone(), Arc::new(StaticCreds { github: None, bitbucket: None }))));
    let net = NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None };
    let app = App::new(AppConfig { home: home.to_path_buf(), tokens: tokens.clone(), net, download_dir: home.join("dl"), human_needed: None }, serve);
    let (room, _) = app.hosted.create("팀", proto::Autonomy::A, &[]).await.unwrap();
    self_join(&app.home, &app.hosted, &room, "방장", tokens).await.unwrap();
    let client = app.client(&room).await.unwrap();
    let cap = proto::CapabilityInfo { name: "web".into(), kind: "code".into(), workdir: "/Users/me/web".into(), repo: None, home: "/Users/me".into() };
    client.register_agents(&[AgentRegistration { name: "coder".into(), runtime: "claude".into(), capabilities: vec![cap] }]).await.unwrap();
    let agent = client.agents().await.unwrap().into_iter().find(|a| a.name == "coder").unwrap().id;
    (app, room, client, agent)
}

fn new_ws(agent: &AgentId) -> proto::NewWorkspace {
    proto::NewWorkspace { agent_id: agent.clone(), capability: "web".into(), title: "결제 화면".into(), members: vec![] }
}

#[tokio::test]
async fn workspace_changed_becomes_workspace_updated() {
    let oh = tempfile::tempdir().unwrap();
    let (app, room, client, agent) = ws_app(oh.path()).await;
    let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let ui: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
    let (n, u) = (notices.clone(), ui.clone());
    let _bridge = app.spawn_bridge(Arc::new(move |x: Notice| n.lock().unwrap().push(x)), Arc::new(move |x: UiEvent| u.lock().unwrap().push(x))).await;
    // Let the event connection come up before anything changes.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let ws = client.create_workspace(&new_ws(&agent)).await.unwrap().id;
    let first = UiEvent::WorkspaceUpdated { room: room.clone(), workspace: ws.clone(), seq: 1 };
    wait_for("workspace-updated", &ui, |e| *e == first).await;

    // A question in my item, then my item done.
    let item = client.workspace_request(&ws, "버튼 색 바꾸기").await.unwrap().id;
    let lease = client.claim(&item, &agent).await.unwrap().lease_id;
    let q = proto::PostMessage { from: agent.clone(), kind: proto::MsgKind::Question, body: "어느 색인가요?".into(), needs_human: false, answered_by: None };
    client.post_message(&item, &q).await.unwrap();
    let asked = wait_for("question notice", &notices, |n| n.kind == "workspace_question").await;
    assert_eq!((asked.title.as_str(), asked.body.as_str()), ("AI 질문", "'결제 화면' 공동 작업 공간에서 AI 가 답을 기다립니다."));
    assert_eq!((asked.room.as_ref(), asked.workspace.as_ref()), (Some(&room), Some(&ws)));
    client.finish(&item, TaskState::Done, "바꿨습니다", &lease).await.unwrap();
    let done = wait_for("done notice", &notices, |n| n.kind == "workspace_done").await;
    assert_eq!(done.body, "'버튼 색 바꾸기' 요청이 끝났습니다.");
    // The item's own task notice is not shown on top.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let kinds: Vec<&str> = notices.lock().unwrap().iter().map(|n| n.kind).collect();
    assert_eq!(kinds, vec!["workspace_question", "workspace_done"]);
    let seqs: Vec<u64> = ui.lock().unwrap().iter().filter_map(|e| if let UiEvent::WorkspaceUpdated { seq, .. } = e { Some(*seq) } else { None }).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
    app.hosted.shutdown_all().await;
}

#[tokio::test]
async fn resync_replays_workspace_updated() {
    let oh = tempfile::tempdir().unwrap();
    let (app, room, client, agent) = ws_app(oh.path()).await;
    // Changed while nothing listened.
    let ws = client.create_workspace(&new_ws(&agent)).await.unwrap().id;
    client.workspace_request(&ws, "첫 요청").await.unwrap();
    let ui: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
    let u = ui.clone();
    let on_ui: appcore::notify::UiSink = Arc::new(move |x: UiEvent| u.lock().unwrap().push(x));
    let on_notice: appcore::notify::NoticeSink = Arc::new(|_: Notice| {});
    // The seq also moves with this member's presence (its event connection going up and down).
    let replayed = |e: &UiEvent| matches!(e, UiEvent::WorkspaceUpdated { room: r, workspace: w, seq } if *r == room && *w == ws && *seq >= 2);
    let first = app.spawn_bridge(on_notice.clone(), on_ui.clone()).await;
    wait_for("replay on start", &ui, replayed).await;
    // A restarted bridge (same catch-up as after a reconnect) replays it again.
    drop(first);
    ui.lock().unwrap().clear();
    let _second = app.spawn_bridge(on_notice, on_ui).await;
    wait_for("replay after restart", &ui, replayed).await;
    app.hosted.shutdown_all().await;
}
