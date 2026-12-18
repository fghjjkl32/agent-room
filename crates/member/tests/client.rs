use futures_util::StreamExt;
use host::{start_host, HostConfig, HostHandle};
use member::{JoinOptions, MemberError, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use std::sync::Arc;
use std::time::Duration;

async fn start(dir: &std::path::Path) -> HostHandle {
    start_host(HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into())).await.unwrap()
}

fn opts(home: &std::path::Path, tokens: Arc<dyn TokenStore>) -> JoinOptions {
    JoinOptions { allow_loopback: true, home: Some(home.to_path_buf()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() }
}

/// Joins `name` and approves from the host side while the client waits.
async fn join_member(h: &HostHandle, home: &std::path::Path, tokens: Arc<dyn TokenStore>, name: &str) -> RoomClient {
    let mut events = h.subscribe();
    let pending = RoomClient::join_with(&h.create_invite(), name, opts(home, tokens)).await.unwrap();
    let id = pending.member_id().clone();
    loop {
        if let Event::MemberPending { member_id, .. } = events.recv().await.unwrap() {
            assert_eq!(member_id, id);
            break;
        }
    }
    h.approve(&id).unwrap();
    pending.wait_approved().await.unwrap()
}

fn cap(name: &str) -> CapabilityInfo {
    CapabilityInfo { name: name.into(), kind: "code".into(), workdir: "/Users/me/proj".into(), repo: None, home: "/Users/me".into() }
}

#[tokio::test]
async fn rejects_wrong_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let mut events = h.subscribe();
    let mut inv = h.create_invite();
    let good = inv.clone();
    inv.fingerprint[0] ^= 0xff;
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let err = RoomClient::join_with(&inv, "민수", opts(home.path(), tokens.clone())).await.err().expect("must fail");
    // A wrong certificate is its own, final error: retrying cannot fix it.
    assert!(matches!(err, MemberError::CertMismatch), "{err:?}");
    assert!(!err.is_transient());
    assert!(err.to_string().contains("인증서 지문이 초대 코드와 다릅니다"), "{err}");
    // No join reached the host, and the invite was not consumed.
    assert!(tokio::time::timeout(Duration::from_millis(200), events.recv()).await.is_err());
    RoomClient::join_with(&good, "민수", opts(home.path(), tokens)).await.unwrap();
}

#[tokio::test]
async fn join_checks_subnet_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let mut events = h.subscribe();
    // Loopback is never "the same office network" unless explicitly allowed.
    let err = RoomClient::join(&h.create_invite(), "민수").await.err().unwrap();
    assert!(matches!(err, MemberError::NotSameNetwork), "{err:?}");
    assert_eq!(err.to_string(), member::network_notice(member::NetHint::Join));
    assert!(tokio::time::timeout(Duration::from_millis(200), events.recv()).await.is_err());
}

#[tokio::test]
async fn client_full_join_flow() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());

    let a = join_member(&h, home.path(), tokens.clone(), "민수").await;
    let b = join_member(&h, home.path(), tokens.clone(), "지영").await;
    assert_ne!(a.member_id(), b.member_id());

    // Persisted: rooms.json lists both, tokens live in the injected store only.
    let saved = member::load_saved_rooms(home.path()).unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].room_name, "테스트방");
    assert_eq!(saved[0].fingerprint, h.fingerprint);
    assert!(tokens.get(&saved[0].room_id, &saved[0].member_id).unwrap().is_some());
    assert!(!std::fs::read_to_string(home.path().join("rooms.json")).unwrap().contains("token"));

    let room = a.room().await.unwrap();
    assert_eq!(room.name, "테스트방");
    assert_eq!(&room.id, a.room_id());

    a.register_agents(&[AgentRegistration { name: "a-agent".into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();
    b.register_agents(&[AgentRegistration { name: "b-agent".into(), runtime: "claude".into(), capabilities: vec![cap("proj")] }]).await.unwrap();
    let agents = a.agents().await.unwrap();
    let a_id = agents.iter().find(|x| x.name == "a-agent").unwrap().id.clone();
    let b_id = agents.iter().find(|x| x.name == "b-agent").unwrap().id.clone();

    let task = a
        .create_task(&NewTask { from_agent: a_id.clone(), target: Target::Capability("proj".into()), kind: "code".into(), body: "고쳐줘".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    assert_eq!(a.list_tasks(Some(TaskState::Queued), None).await.unwrap().len(), 1);

    let claim = b.claim(&task, &b_id).await.unwrap();
    b.heartbeat(&task, &claim.lease_id).await.unwrap();
    // A stale lease is refused.
    let err = b.heartbeat(&task, "nope").await.unwrap_err();
    assert!(matches!(err, MemberError::Api { status: 409, ref code } if code == "stale_lease"), "{err:?}");

    let q = b.post_message(&task, &PostMessage { from: b_id.clone(), kind: MsgKind::Question, body: "어느 브랜치?".into(), needs_human: false, answered_by: None }).await.unwrap();
    let msgs = a.messages(&task, None).await.unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(a.messages(&task, Some(&q.id)).await.unwrap().is_empty());

    b.post_worklog(&task, &[WorklogEntry { at: 1, kind: WorklogKind::Note, text: "읽는 중".into() }]).await.unwrap();
    assert_eq!(a.worklog(&task).await.unwrap().len(), 1);

    // Artifacts round trip, with the file streamed from disk.
    let src = home.path().join("out.txt");
    std::fs::write(&src, "결과물").unwrap();
    let art = b.upload_artifact_file(Some(&task), &src).await.unwrap();
    let dest = home.path().join("got.txt");
    assert_eq!(a.download_artifact(&art, &dest).await.unwrap(), "결과물".len() as u64);
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "결과물");
    let art2 = b.upload_artifact(None, "x.bin", vec![1, 2, 3]).await.unwrap();
    assert_ne!(art, art2);

    b.finish(&task, TaskState::Done, "끝", &claim.lease_id).await.unwrap();
    let view = a.task(&task).await.unwrap();
    assert_eq!(view.state, TaskState::Done);

    // Reconnect from the saved record alone (new process, same token store).
    let again = RoomClient::connect_with(&saved[0], tokens.as_ref()).await.unwrap();
    assert_eq!(again.room().await.unwrap().name, "테스트방");
    // Without a stored token connect fails clearly.
    let empty = MemoryTokenStore::default();
    assert!(matches!(RoomClient::connect_with(&saved[0], &empty).await, Err(MemberError::NoToken)));
}

#[tokio::test]
async fn rejected_join_reports_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let pending = RoomClient::join_with(&h.create_invite(), "민수", opts(home.path(), tokens)).await.unwrap();
    h.reject(pending.member_id()).unwrap();
    assert!(matches!(pending.wait_approved().await, Err(MemberError::JoinRejected)));
    assert!(member::load_saved_rooms(home.path()).unwrap().is_empty());
}

/// Raw TCP forwarder (TLS stays end to end) whose connections can be cut, stalled (kept open but
/// silent) or refused on demand.
struct Proxy {
    port: u16,
    conns: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    refuse: Arc<std::sync::atomic::AtomicBool>,
    stall: Arc<tokio::sync::Notify>,
    target: Arc<std::sync::Mutex<std::net::SocketAddr>>,
}

impl Proxy {
    async fn start(target: std::net::SocketAddr) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let conns: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>> = Default::default();
        let refuse: Arc<std::sync::atomic::AtomicBool> = Default::default();
        let stall: Arc<tokio::sync::Notify> = Default::default();
        let target = Arc::new(std::sync::Mutex::new(target));
        let (keep, refusing, stalling, aim) = (conns.clone(), refuse.clone(), stall.clone(), target.clone());
        tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                if refusing.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(inbound);
                    continue;
                }
                let stalling = stalling.clone();
                let to = *aim.lock().unwrap();
                let h = tokio::spawn(async move {
                    if let Ok(mut out) = tokio::net::TcpStream::connect(to).await {
                        let stalled = stalling.notified();
                        tokio::select! {
                            _ = tokio::io::copy_bidirectional(&mut inbound, &mut out) => {}
                            // Keep both sockets open but forward nothing more.
                            _ = stalled => std::future::pending::<()>().await,
                        }
                    }
                });
                keep.lock().unwrap().push(h);
            }
        });
        Proxy { port, conns, refuse, stall, target }
    }

    fn cut(&self) {
        for h in self.conns.lock().unwrap().drain(..) {
            h.abort();
        }
    }

    /// Open connections go silent; new ones work normally.
    fn stall(&self) {
        self.stall.notify_waiters();
    }

    /// New connections go to `to` (e.g. another host with another certificate).
    fn retarget(&self, to: std::net::SocketAddr) {
        *self.target.lock().unwrap() = to;
    }

    fn refuse(&self, on: bool) {
        self.refuse.store(on, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn events_stream_reconnects_after_connection_drop() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let tokens = Arc::new(MemoryTokenStore::default());
    let direct = join_member(&h, home.path(), tokens.clone(), "민수").await;
    // Reach the host only through the proxy so the test can sever the socket.
    let proxy = Proxy::start(h.addr).await;
    let mut saved = direct.saved_room().clone();
    saved.port = proxy.port;
    let a = RoomClient::connect_with(&saved, tokens.as_ref()).await.unwrap();

    let mut ev = Box::pin(a.events_with_backoff(Duration::from_millis(20), Duration::from_millis(100)));
    let next_event = |h: &HostHandle| {
        let _ = h.set_scope_rules(vec![]);
    };
    for round in 0..2 {
        let got = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                next_event(&h);
                if let Ok(Some(e)) = tokio::time::timeout(Duration::from_millis(100), ev.next()).await {
                    return e;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no event in round {round}"));
        assert_eq!(got, Event::ScopeChanged);
        proxy.cut();
    }
}

type FeedStream = std::pin::Pin<Box<dyn futures_util::Stream<Item = member::EventItem> + Send>>;

/// Keeps poking the host (scope change → event) until the stream yields an item, or a `Resync`
/// when `want_resync`. `None` after 10 s.
async fn next_item(h: &HostHandle, ev: &mut FeedStream, want_resync: bool) -> Option<member::EventItem> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let _ = h.set_scope_rules(vec![]);
            if let Ok(Some(item)) = tokio::time::timeout(Duration::from_millis(100), ev.next()).await {
                if !want_resync || item == member::EventItem::Resync {
                    return item;
                }
            }
        }
    })
    .await
    .ok()
}

#[tokio::test]
async fn events_stream_reconnects_after_silent_connection() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let tokens = Arc::new(MemoryTokenStore::default());
    let direct = join_member(&h, home.path(), tokens.clone(), "민수").await;
    let proxy = Proxy::start(h.addr).await;
    let mut saved = direct.saved_room().clone();
    saved.port = proxy.port;
    let a = RoomClient::connect_with(&saved, tokens.as_ref()).await.unwrap();

    let opts = member::EventOptions {
        initial_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(100),
        ping_every: Duration::from_millis(50),
        idle_timeout: Duration::from_millis(300),
        stable_after: Duration::from_secs(10),
    };
    let mut ev: FeedStream = Box::pin(a.event_feed(opts));
    assert_eq!(next_item(&h, &mut ev, false).await.expect("first event"), member::EventItem::Event(Event::ScopeChanged));
    // The socket stays open but nothing comes through any more (a dead Wi-Fi link, a sleeping
    // host): without keepalive the stream would wait forever.
    proxy.stall();
    assert_eq!(next_item(&h, &mut ev, true).await.expect("reconnect after silence"), member::EventItem::Resync);
    assert_eq!(next_item(&h, &mut ev, false).await.expect("events after reconnect"), member::EventItem::Event(Event::ScopeChanged));
}

#[tokio::test]
async fn join_waits_through_network_errors() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let proxy = Proxy::start(h.addr).await;
    let mut invite = h.create_invite();
    invite.port = proxy.port;
    let notices = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = notices.clone();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let mut o = opts(home.path(), tokens.clone());
    o.max_retry_delay = Duration::from_millis(100);
    o.notice = Some(Arc::new(move |l: &str| seen.lock().unwrap().push(l.to_string())));
    let mut events = h.subscribe();
    let pending = RoomClient::join_with(&invite, "민수", o).await.unwrap();
    let id = pending.member_id().clone();
    loop {
        if let Event::MemberPending { member_id, .. } = events.recv().await.unwrap() {
            assert_eq!(member_id, id);
            break;
        }
    }
    // The host becomes unreachable while the member waits; the owner approves meanwhile.
    proxy.refuse(true);
    proxy.cut();
    let waiting = tokio::spawn(pending.wait_approved());
    tokio::time::sleep(Duration::from_millis(400)).await;
    h.approve(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "a network error must not end the join");
    proxy.refuse(false);
    let client = tokio::time::timeout(Duration::from_secs(10), waiting).await.unwrap().unwrap().unwrap();
    assert_eq!(client.room().await.unwrap().name, "테스트방");
    let lines = notices.lock().unwrap().clone();
    assert!(lines.iter().any(|l| l.contains("계속 기다립니다")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("다시 연결했습니다")), "{lines:?}");
}

#[tokio::test]
async fn a_different_certificate_stops_retries() {
    let dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    // Same address later answered by a host with another certificate (folder reset, other PC).
    let other = start(other_dir.path()).await;
    assert_ne!(h.fingerprint, other.fingerprint);
    let proxy = Proxy::start(h.addr).await;
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let direct = join_member(&h, home.path(), tokens.clone(), "민수").await;

    // A pending join: the wait ends with the certificate error instead of retrying forever.
    let mut invite = h.create_invite();
    invite.port = proxy.port;
    let mut o = opts(home.path(), tokens.clone());
    o.max_retry_delay = Duration::from_millis(50);
    let pending = RoomClient::join_with(&invite, "지영", o).await.unwrap();
    proxy.retarget(other.addr);
    proxy.cut();
    let err = tokio::time::timeout(Duration::from_secs(10), pending.wait_approved()).await.expect("must not retry forever").err().unwrap();
    assert!(matches!(err, MemberError::CertMismatch), "{err:?}");

    // A saved room: connecting fails the same way, and is not transient.
    let mut saved = direct.saved_room().clone();
    saved.port = proxy.port;
    let err = RoomClient::connect_with(&saved, tokens.as_ref()).await.err().unwrap();
    assert!(matches!(err, MemberError::CertMismatch) && !err.is_transient(), "{err:?}");

    // The event stream gives up instead of reconnecting forever.
    let client = RoomClient::offline_with(&saved, tokens.as_ref()).unwrap();
    let mut ev = Box::pin(client.events_with_backoff(Duration::from_millis(10), Duration::from_millis(20)));
    assert_eq!(tokio::time::timeout(Duration::from_secs(10), ev.next()).await.expect("stream must end"), None);
    // event_feed says why before it ends.
    let mut feed = Box::pin(client.event_feed(member::EventOptions::default()));
    let last = tokio::time::timeout(Duration::from_secs(10), feed.next()).await.expect("fatal item");
    assert_eq!(last, Some(member::EventItem::Fatal(member::FatalReason::CertMismatch)));
    assert_eq!(tokio::time::timeout(Duration::from_secs(10), feed.next()).await.expect("stream must end"), None);
}

/// Real multicast round trip. Ignored by default (needs a LAN-capable machine); run with
/// `cargo test -p member -- --ignored mdns`.
#[tokio::test]
#[ignore]
async fn mdns_discovers_advertised_room() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = HostConfig::new(dir.path().to_path_buf(), "0.0.0.0:0".parse().unwrap(), "mdns-테스트방".into());
    cfg.advertise_mdns = true;
    let h = start_host(cfg).await.unwrap();
    let rooms = member::discover(Duration::from_secs(5)).await;
    assert!(rooms.iter().any(|r| r.name == "mdns-테스트방" && r.port == h.addr.port()), "{rooms:?}");
}

#[tokio::test]
async fn workspace_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let owner = join_member(&h, home.path(), tokens.clone(), "민수").await;
    let guest = join_member(&h, home.path(), tokens.clone(), "지영").await;
    let outsider = join_member(&h, home.path(), tokens.clone(), "철수").await;

    owner.register_agents(&[AgentRegistration { name: "o-agent".into(), runtime: "claude".into(), capabilities: vec![cap("proj")] }]).await.unwrap();
    let agent_id = owner.agents().await.unwrap().into_iter().find(|a| a.name == "o-agent").unwrap().id;

    let mut events = Box::pin(guest.events());
    let snap = owner
        .create_workspace(&NewWorkspace { agent_id, capability: "proj".into(), title: "같이 작업".into(), members: vec![guest.member_id().clone()] })
        .await
        .unwrap();
    assert_eq!(snap.members.len(), 2);
    let list = guest.workspaces().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, snap.id);
    assert!(outsider.workspaces().await.unwrap().is_empty());

    let item = guest.workspace_request(&snap.id, "첫 요청\n자세히").await.unwrap();
    let a = owner.workspace_raw(&snap.id).await.unwrap();
    let b = guest.workspace_raw(&snap.id).await.unwrap();
    assert_eq!(a, b);
    let parsed: WorkspaceSnapshot = serde_json::from_slice(&a).unwrap();
    assert_eq!(parsed, owner.workspace(&snap.id).await.unwrap());
    assert_eq!(parsed.queue.len(), 1);
    assert_eq!(parsed.queue[0].id, item.id);

    // An outsider cannot cancel, or even see, the workspace.
    let err = outsider.workspace_cancel(&snap.id, &item.id).await.unwrap_err();
    assert_eq!(err.code(), Some("unknown_workspace"), "{err:?}");
    let err = outsider.workspace(&snap.id).await.unwrap_err();
    assert_eq!(err.code(), Some("unknown_workspace"), "{err:?}");

    // The guest's event stream carries increasing seq numbers.
    let mut seqs = Vec::new();
    while seqs.len() < 2 {
        let ev = tokio::time::timeout(Duration::from_secs(5), events.next()).await.expect("event in time").expect("stream open");
        if let Event::WorkspaceChanged { workspace_id, seq } = ev {
            assert_eq!(workspace_id, snap.id);
            seqs.push(seq);
        }
    }
    assert!(seqs[0] < seqs[1], "{seqs:?}");

    guest.workspace_cancel(&snap.id, &item.id).await.unwrap();
    owner.workspace_post(&snap.id, &WorkspacePost { body: "안녕".into(), reply_to: None }).await.unwrap();
    owner.workspace_close(&snap.id).await.unwrap();
    assert_eq!(guest.workspace(&snap.id).await.unwrap().state, WorkspaceState::Closed);
}
