//! End to end (Task 14): the owner `web` and three participants `a`, `b`, `c` share one workspace
//! on `web`'s code capability; `d` is in the room but not in the workspace. Every member runs
//! `serve` (own home, own local MCP) and keeps an event stream. At each checkpoint all four
//! workspace members read byte-identical snapshots; `d` never sees anything. In-process host on
//! loopback, fake agent, mock GitHub, no keychain.

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::Router;
use cli::{serve, ServeHandle, ServeOptions};
use futures_util::StreamExt;
use host::{start_host, HostConfig, HostHandle};
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{RoleClient, ServiceExt};
use runner::{ApiBases, HostCreds, StaticCreds};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CAP: &str = "web";
const ROOM: &str = "테스트방";
const TITLE: &str = "결제 화면 개편";
const ORIGIN: &str = "https://github.com/exampleco/web.git";
const PR_URL: &str = "https://github.com/exampleco/web/pull/42";

#[derive(Clone, Default)]
struct Mock {
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Mock {
    fn pr_creates(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p)| m == "POST" && p.ends_with("/pulls"))
            .count()
    }
}

async fn record(State(m): State<Mock>, method: Method, uri: Uri) -> axum::response::Response {
    m.seen
        .lock()
        .unwrap()
        .push((method.to_string(), uri.path().to_string()));
    if method == Method::GET {
        // "Is there an open PR for this branch?": none yet.
        return (StatusCode::OK, axum::Json(serde_json::json!([]))).into_response();
    }
    (
        StatusCode::CREATED,
        axum::Json(serde_json::json!({ "html_url": PR_URL })),
    )
        .into_response()
}

async fn mock_github() -> (ApiBases, Mock) {
    let mock = Mock::default();
    let app = Router::new().fallback(record).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        ApiBases {
            github: base.clone(),
            bitbucket: base,
        },
        mock,
    )
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fake-agent.sh")
        .canonicalize()
        .unwrap()
}

/// A repo whose GitHub-looking `origin` is redirected to a local bare repo (`root/origin.git`).
fn web_repo(root: &Path) -> PathBuf {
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
    git(
        &repo,
        &[
            "config",
            &format!("url.file://{}.insteadOf", bare.display()),
            ORIGIN,
        ],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    repo.canonicalize().unwrap()
}

async fn join(h: &HostHandle, home: &Path, name: &str, tokens: Arc<dyn TokenStore>) -> RoomClient {
    let mut events = h.subscribe();
    let opts = JoinOptions {
        allow_loopback: true,
        home: Some(home.to_path_buf()),
        tokens: Some(tokens),
        poll_interval: Duration::from_millis(20),
        ..JoinOptions::default()
    };
    let pending = RoomClient::join_with(&h.create_invite(), name, opts)
        .await
        .unwrap();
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

fn serve_opts(
    home: &Path,
    user_home: &Path,
    tokens: Arc<dyn TokenStore>,
    api: &ApiBases,
    lines: Arc<Mutex<Vec<String>>>,
) -> ServeOptions {
    let creds = StaticCreds {
        github: Some(HostCreds::GitHub {
            token: "tok-e2e".into(),
        }),
        bitbucket: None,
    };
    let mut o = ServeOptions::new(home.to_path_buf(), tokens, Arc::new(creds));
    o.user_home = user_home.to_path_buf();
    o.mcp_port = 0;
    o.api = api.clone();
    o.download_dir = Some(home.join("downloads"));
    o.output = Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_string()));
    o
}

type Mcp = RunningService<RoleClient, ()>;

async fn mcp_client(served: &ServeHandle) -> Mcp {
    let http = reqwest::Client::builder()
        .use_preconfigured_tls(member::pinned_tls_config([0; 32]))
        .build()
        .unwrap();
    let tcfg = StreamableHttpClientTransportConfig::with_uri(served.mcp_url())
        .auth_header(served.mcp_token().to_string());
    ().serve(StreamableHttpClientTransport::with_client(http, tcfg))
        .await
        .unwrap()
}

/// `get_workspace` over a member's local MCP: `(is_error, text)`.
async fn mcp_get_workspace(mcp: &Mcp, ws: &WorkspaceId) -> (bool, String) {
    let args = serde_json::json!({"room": ROOM, "workspace_id": ws.as_str()});
    let res = mcp
        .call_tool(
            CallToolRequestParams::new("get_workspace")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    let text: String = res
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect();
    (res.is_error == Some(true), text)
}

/// One room member: its client, its serve, its local MCP and what its event stream saw.
struct Member {
    name: &'static str,
    client: RoomClient,
    /// Highest `WorkspaceChanged.seq` seen on this member's own event stream.
    last_seq: Arc<AtomicU64>,
    /// How many `WorkspaceChanged` events arrived at all.
    ws_events: Arc<AtomicUsize>,
    served: Option<ServeHandle>,
    mcp: Option<Mcp>,
    lines: Arc<Mutex<Vec<String>>>,
    _home: tempfile::TempDir,
}

fn listen(client: &RoomClient) -> (Arc<AtomicU64>, Arc<AtomicUsize>) {
    let last = Arc::new(AtomicU64::new(0));
    let count = Arc::new(AtomicUsize::new(0));
    let mut events = Box::pin(
        client.events_with_backoff(Duration::from_millis(100), Duration::from_millis(500)),
    );
    let (l, c) = (last.clone(), count.clone());
    tokio::spawn(async move {
        while let Some(ev) = events.next().await {
            if let Event::WorkspaceChanged { seq, .. } = ev {
                c.fetch_add(1, Ordering::SeqCst);
                l.fetch_max(seq, Ordering::SeqCst);
            }
        }
    });
    (last, count)
}

fn seq_of(raw: &[u8]) -> u64 {
    let v: serde_json::Value = serde_json::from_slice(raw).unwrap();
    v["seq"].as_u64().unwrap_or_else(|| panic!("no seq: {v}"))
}

/// R17: waits (≤10 s) until every workspace member's event stream has seen the seq that all four
/// `workspace_raw` bodies and all three participants' MCP `get_workspace` results carry, then
/// checks the four bodies are byte-identical, each MCP result equals the parsed body and the app's
/// screen model is the same for all four. Returns the snapshot.
async fn checkpoint(what: &str, ws: &WorkspaceId, members: &[&Member]) -> WorkspaceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let events: Vec<u64> = members
            .iter()
            .map(|m| m.last_seq.load(Ordering::SeqCst))
            .collect();
        let mut raws = Vec::new();
        for m in members {
            raws.push(m.client.workspace_raw(ws).await.unwrap());
        }
        let mut mcps = Vec::new();
        for m in members.iter().filter(|m| m.name != "web") {
            let (err, text) = mcp_get_workspace(m.mcp.as_ref().unwrap(), ws).await;
            assert!(!err, "{what}: {} get_workspace failed: {text}", m.name);
            mcps.push((
                m.name,
                serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            ));
        }
        let seq = seq_of(&raws[0]);
        let settled = events.iter().all(|s| *s == seq)
            && raws.iter().all(|r| seq_of(r) == seq)
            && mcps.iter().all(|(_, v)| v["seq"].as_u64() == Some(seq));
        if settled {
            for (m, raw) in members.iter().zip(&raws) {
                assert_eq!(
                    raw, &raws[0],
                    "{what}: {} read other bytes than {}",
                    m.name, members[0].name
                );
            }
            let parsed: serde_json::Value = serde_json::from_slice(&raws[0]).unwrap();
            for (name, v) in &mcps {
                assert_eq!(
                    v, &parsed,
                    "{what}: {name}'s MCP get_workspace differs from the host body"
                );
            }
            let snap: WorkspaceSnapshot = serde_json::from_slice(&raws[0]).unwrap();
            let view = appcore::workspaces::workspace_view(&snap);
            for raw in &raws {
                let other: WorkspaceSnapshot = serde_json::from_slice(raw).unwrap();
                assert_eq!(
                    appcore::workspaces::workspace_view(&other),
                    view,
                    "{what}: screen models differ"
                );
            }
            return snap;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: members did not settle on one seq\nevents {:?}\nraw seqs {:?}\nmcp seqs {:?}\nweb serve: {:#?}",
            members.iter().map(|m| m.name).zip(events).collect::<Vec<_>>(),
            raws.iter().map(|r| seq_of(r)).collect::<Vec<_>>(),
            mcps.iter().map(|(n, v)| (*n, v["seq"].clone())).collect::<Vec<_>>(),
            members[0].lines.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Polls `web`'s snapshot (≤90 s) until `f` holds.
async fn wait_snap(
    what: &str,
    web: &Member,
    ws: &WorkspaceId,
    f: impl Fn(&WorkspaceSnapshot) -> bool,
) -> WorkspaceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let s = web.client.workspace(ws).await.unwrap();
        if f(&s) {
            return s;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: timed out\nsnapshot: {s:#?}\nweb serve: {:#?}",
            web.lines.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn done_count(s: &WorkspaceSnapshot) -> usize {
    s.history
        .iter()
        .filter(|i| i.state == ItemState::Done)
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_participants_see_identical_state() {
    let host_dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let user_home = work.path().canonicalize().unwrap();
    let mut cfg = HostConfig::new(
        host_dir.path().to_path_buf(),
        "127.0.0.1:0".parse().unwrap(),
        ROOM.into(),
    );
    cfg.advertise_addr = Some("127.0.0.1".parse().unwrap());
    let h = start_host(cfg).await.unwrap();
    let (api, mock) = mock_github().await;
    let repo = web_repo(&user_home);

    // Everyone joins and opens an event stream; only `web` lends a code capability.
    let mut members = Vec::new();
    for name in ["web", "a", "b", "c", "d"] {
        let home = tempfile::tempdir().unwrap();
        let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
        let client = join(&h, home.path(), name, tokens.clone()).await;
        if name == "web" {
            std::fs::write(
                home.path().join("runner.toml"),
                format!(
                    "[[agent]]\nname = \"web-agent\"\nruntime = \"claude\"\ncommand_template = {:?}\n\n[[agent.capability]]\nname = \"{CAP}\"\nworkdir = {:?}\nkind = \"code\"\n",
                    format!("sh '{}' {{prompt_file}} claude", fake_agent().display()),
                    repo.display().to_string()
                ),
            )
            .unwrap();
        }
        let (last_seq, ws_events) = listen(&client);
        members.push((
            Member {
                name,
                client,
                last_seq,
                ws_events,
                served: None,
                mcp: None,
                lines: Arc::default(),
                _home: home,
            },
            tokens,
        ));
    }
    // The event streams are open (the only connections so far) before anything happens.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !members.iter().all(|(m, _)| {
        h.members()
            .unwrap()
            .iter()
            .any(|x| &x.id == m.client.member_id() && x.online)
    }) {
        assert!(Instant::now() < deadline, "event streams did not connect");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for (m, tokens) in &mut members {
        let served = serve(serve_opts(
            m._home.path(),
            &user_home,
            tokens.clone(),
            &api,
            m.lines.clone(),
        ))
        .await
        .unwrap();
        m.mcp = Some(mcp_client(&served).await);
        m.served = Some(served);
    }
    let mut members: Vec<Member> = members.into_iter().map(|(m, _)| m).collect();
    let d = members.pop().unwrap();
    let [web, a, b, c] = &members[..] else {
        unreachable!()
    };
    let all = [web, a, b, c];

    // 1. web creates the workspace and invites a, b, c.
    let agent = web
        .client
        .agents()
        .await
        .unwrap()
        .into_iter()
        .find(|x| x.name == "web-agent")
        .unwrap()
        .id;
    let new = NewWorkspace {
        agent_id: agent,
        capability: CAP.into(),
        title: TITLE.into(),
        members: vec![
            a.client.member_id().clone(),
            b.client.member_id().clone(),
            c.client.member_id().clone(),
        ],
    };
    let ws = web.client.create_workspace(&new).await.unwrap().id;
    let s = checkpoint("after create", &ws, &all).await;
    assert_eq!(s.title, TITLE);
    assert_eq!(s.members.len(), 4, "{s:#?}");

    // 2. a, b and c send at the same moment. First lines carry no marker (P1).
    let (ia, ib, ic) = tokio::join!(
        a.client
            .workspace_request(&ws, "결제 버튼 색 바꿔줘\nQUESTION_FIRST\nTOUCH a.txt"),
        b.client
            .workspace_request(&ws, "결제 안내 문구 고쳐줘\nTOUCH b.txt"),
        c.client
            .workspace_request(&ws, "영수증 링크 추가해줘\nTOUCH c.txt"),
    );
    let (ia, ib, ic) = (ia.unwrap(), ib.unwrap(), ic.unwrap());
    let s = checkpoint("after three requests", &ws, &all).await;
    let known: Vec<&TaskId> = s
        .current
        .iter()
        .chain(&s.queue)
        .chain(&s.history)
        .map(|i| &i.id)
        .collect();
    for id in [&ia.id, &ib.id, &ic.id] {
        assert!(known.contains(&id), "{id} missing: {s:#?}");
    }

    // 3. The AI asks; b answers, c's answer to the same question is refused.
    let s = wait_snap("question asked", web, &ws, |s| {
        s.phase == WorkspacePhase::WaitingAnswer
    })
    .await;
    let question = s
        .conversation
        .iter()
        .find(|m| m.kind == WsMsgKind::Question && !m.answered)
        .unwrap_or_else(|| panic!("{s:#?}"))
        .id
        .clone();
    let s = checkpoint("waiting for an answer", &ws, &all).await;
    assert_eq!(s.phase, WorkspacePhase::WaitingAnswer, "{s:#?}");
    assert_eq!(s.current.as_ref().map(|i| &i.id), Some(&ia.id), "{s:#?}");
    b.client
        .workspace_post(
            &ws,
            &WorkspacePost {
                body: "네, 연도 4자리 숫자로 해 주세요.".into(),
                reply_to: Some(question.clone()),
            },
        )
        .await
        .unwrap();
    let err = c
        .client
        .workspace_post(
            &ws,
            &WorkspacePost {
                body: "문자열로 해 주세요.".into(),
                reply_to: Some(question.clone()),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some("already_answered"), "{err:?}");
    assert!(
        matches!(err, member::MemberError::Api { status: 409, .. }),
        "{err:?}"
    );

    // 4. Checkpoints while the items finish.
    wait_snap("first item done", web, &ws, |s| done_count(s) >= 1).await;
    checkpoint("after the first item", &ws, &all).await;
    wait_snap("all items done and reported", web, &ws, |s| {
        done_count(s) == 3
            && s.changes.as_ref().map(|c| &c.after_item) == s.history.last().map(|i| &i.id)
    })
    .await;
    let s = checkpoint("after all items", &ws, &all).await;
    assert!(s.current.is_none() && s.queue.is_empty(), "{s:#?}");
    let answers: Vec<_> = s
        .conversation
        .iter()
        .filter(|m| m.kind == WsMsgKind::Answer)
        .collect();
    assert_eq!(answers.len(), 1, "{s:#?}");
    assert_eq!(answers[0].by_member.as_ref(), Some(b.client.member_id()));
    assert_eq!(answers[0].reply_to.as_ref(), Some(&question));

    // 5. web finishes: one PR.
    web.client.workspace_finish(&ws).await.unwrap();
    wait_snap("finished", web, &ws, |s| {
        s.phase == WorkspacePhase::Finished
    })
    .await;
    let s = checkpoint("after finish", &ws, &all).await;
    assert_eq!(s.pr_url.as_deref(), Some(PR_URL), "{s:#?}");

    // History order is the order the host took the requests in (their request messages).
    let arrival: Vec<&TaskId> = s
        .conversation
        .iter()
        .filter(|m| m.kind == WsMsgKind::Request)
        .filter_map(|m| m.item_id.as_ref())
        .collect();
    let history: Vec<&TaskId> = s.history.iter().map(|i| &i.id).collect();
    assert_eq!(history, arrival, "{s:#?}");
    assert_eq!(history.len(), 3, "{s:#?}");
    assert!(
        [&ia.id, &ib.id, &ic.id]
            .iter()
            .all(|id| history.contains(id)),
        "{s:#?}"
    );
    assert!(
        s.history
            .iter()
            .all(|i| i.state == ItemState::Done && i.commit.is_some()),
        "{s:#?}"
    );
    let changes = s.changes.as_ref().unwrap();
    let paths: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    for p in ["a.txt", "b.txt", "c.txt", "birth-year.txt"] {
        assert!(paths.contains(&p), "{p} missing from {paths:?}");
    }
    assert_eq!(mock.pr_creates(), 1, "{:?}", mock.seen.lock().unwrap());
    // The PR's branch (pushed to origin) holds every done item's commit.
    let bare = user_home.join("origin.git");
    let pushed = git(
        &bare,
        &[
            "log",
            "--format=%H %s",
            &format!("main..agent-room/ws-{ws}"),
        ],
    );
    for item in &s.history {
        let commit = item.commit.as_deref().unwrap();
        assert!(
            pushed.lines().any(|l| l.starts_with(commit)),
            "commit {commit} of {} not in the PR branch:\n{pushed}",
            item.id
        );
    }
    for subject in [
        "agent-room: 결제 버튼 색 바꿔줘",
        "agent-room: 결제 안내 문구 고쳐줘",
        "agent-room: 영수증 링크 추가해줘",
        "fake: add birthYear",
    ] {
        assert!(
            pushed.lines().any(|l| l.ends_with(subject)),
            "{subject} missing:\n{pushed}"
        );
    }

    // 6. d is in the room but not in the workspace: it sees nothing.
    let err = d.client.workspace_raw(&ws).await.unwrap_err();
    assert_eq!(err.code(), Some("unknown_workspace"), "{err:?}");
    let err = d.client.task(&ia.id).await.unwrap_err();
    assert_eq!(err.code(), Some("unknown_task"), "{err:?}");
    let (is_err, text) = mcp_get_workspace(d.mcp.as_ref().unwrap(), &ws).await;
    assert!(is_err, "d's get_workspace succeeded: {text}");
    assert!(!text.contains(TITLE), "{text}");
    assert!(d.client.workspaces().await.unwrap().is_empty());
    assert_eq!(
        d.ws_events.load(Ordering::SeqCst),
        0,
        "d received WorkspaceChanged"
    );
    for m in &all {
        assert!(
            m.ws_events.load(Ordering::SeqCst) > 0,
            "{} got no WorkspaceChanged",
            m.name
        );
    }

    for m in members.into_iter().chain([d]) {
        if let Some(mcp) = m.mcp {
            mcp.cancel().await.unwrap();
        }
        if let Some(served) = m.served {
            served.shutdown().await;
        }
    }
    h.shutdown().await;
}
