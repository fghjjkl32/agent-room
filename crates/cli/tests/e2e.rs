//! End to end (Task 12): one host and two members (`app`, `web`) in one process on loopback.
//! `app` asks over its local MCP for a code change; the fake agent on `web` asks a question first,
//! `app`'s auto answer replies, the fake agent commits, and `web`'s runner opens a PR on a mock
//! GitHub API. No keychain, no real AI, no network beyond 127.0.0.1.

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::Router;
use cli::{serve, ServeOptions};
use host::{start_host, HostConfig, HostHandle};
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use runner::{ApiBases, HostCreds, StaticCreds};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CAP: &str = "웹 코드 수정";
const ROOM: &str = "테스트방";
const ORIGIN: &str = "https://github.com/exampleco/web.git";
const PR_URL: &str = "https://github.com/exampleco/web/pull/42";

#[derive(Clone, Default)]
struct Mock {
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

async fn record(State(m): State<Mock>, method: Method, uri: Uri) -> impl IntoResponse {
    m.seen.lock().unwrap().push((method.to_string(), uri.path().to_string()));
    (StatusCode::CREATED, axum::Json(serde_json::json!({ "html_url": PR_URL })))
}

async fn mock_github() -> (ApiBases, Mock) {
    let mock = Mock::default();
    let app = Router::new().fallback(record).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (ApiBases { github: base.clone(), bitbucket: base }, mock)
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agent.sh").canonicalize().unwrap()
}

/// A repo whose GitHub-looking `origin` is redirected to a local bare repo.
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
    git(&repo, &["config", &format!("url.file://{}.insteadOf", bare.display()), ORIGIN]);
    git(&repo, &["push", "-q", "origin", "main"]);
    repo.canonicalize().unwrap()
}

async fn join(h: &HostHandle, home: &Path, name: &str, tokens: Arc<dyn TokenStore>) -> RoomClient {
    let mut events = h.subscribe();
    let opts = JoinOptions { allow_loopback: true, home: Some(home.to_path_buf()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let invite = h.create_invite();
    assert_eq!(invite.addr, "127.0.0.1".parse::<std::net::IpAddr>().unwrap(), "invite carries the advertised address");
    let pending = RoomClient::join_with(&invite, name, opts).await.unwrap();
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

fn serve_opts(home: &Path, user_home: &Path, tokens: Arc<dyn TokenStore>, api: &ApiBases, lines: Arc<Mutex<Vec<String>>>) -> ServeOptions {
    let creds = StaticCreds { github: Some(HostCreds::GitHub { token: "tok-e2e".into() }), bitbucket: None };
    let mut o = ServeOptions::new(home.to_path_buf(), tokens, Arc::new(creds));
    o.user_home = user_home.to_path_buf();
    o.mcp_port = 0;
    o.api = api.clone();
    o.download_dir = Some(home.join("downloads"));
    o.output = Arc::new(move |l: &str| lines.lock().unwrap().push(l.to_string()));
    o
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_field_request_round_trip() {
    let host_dir = tempfile::tempdir().unwrap();
    let app_home = tempfile::tempdir().unwrap();
    let web_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let user_home = work.path().canonicalize().unwrap();

    let mut cfg = HostConfig::new(host_dir.path().to_path_buf(), "127.0.0.1:0".parse().unwrap(), ROOM.into());
    cfg.advertise_addr = Some("127.0.0.1".parse().unwrap());
    let h = start_host(cfg).await.unwrap();

    let app_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let web_tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let app = join(&h, app_home.path(), "app", app_tokens.clone()).await;
    let _web = join(&h, web_home.path(), "web", web_tokens.clone()).await;

    // web lends a code capability on a repo; app has an agent only (the requester / answerer).
    let repo = web_repo(work.path());
    let fake = fake_agent();
    std::fs::write(
        web_home.path().join("runner.toml"),
        format!(
            "[[agent]]\nname = \"web-agent\"\nruntime = \"claude\"\ncommand_template = {:?}\n\n[[agent.capability]]\nname = \"{CAP}\"\nworkdir = {:?}\nkind = \"code\"\n",
            format!("sh '{}' {{prompt_file}} claude", fake.display()),
            repo.display().to_string()
        ),
    )
    .unwrap();
    std::fs::write(
        app_home.path().join("runner.toml"),
        format!("[[agent]]\nname = \"app-agent\"\nruntime = \"custom\"\ncommand_template = {:?}\n", format!("sh '{}' {{prompt_file}}", fake.display())),
    )
    .unwrap();

    let (api, mock) = mock_github().await;
    let web_lines = Arc::new(Mutex::new(Vec::new()));
    let app_lines = Arc::new(Mutex::new(Vec::new()));
    let web_serve = serve(serve_opts(web_home.path(), &user_home, web_tokens, &api, web_lines.clone())).await.unwrap();
    let app_serve = serve(serve_opts(app_home.path(), &user_home, app_tokens, &api, app_lines.clone())).await.unwrap();

    // app's Claude Code calls the local MCP with the user bearer token.
    let http = reqwest::Client::builder().use_preconfigured_tls(member::pinned_tls_config([0; 32])).build().unwrap();
    let tcfg = StreamableHttpClientTransportConfig::with_uri(app_serve.mcp_url()).auth_header(app_serve.mcp_token().to_string());
    let mcp_client = ().serve(StreamableHttpClientTransport::with_client(http, tcfg)).await.unwrap();
    let args = serde_json::json!({"room": ROOM, "to": CAP, "kind": "code", "body": "QUESTION_FIRST add birthYear"});
    let res = mcp_client.call_tool(CallToolRequestParams::new("send_request").with_arguments(args.as_object().unwrap().clone())).await.unwrap();
    assert_ne!(res.is_error, Some(true), "{res:?}");
    let text: String = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
    let sent: serde_json::Value = serde_json::from_str(&text).unwrap();
    let task_id = TaskId(sent["task_id"].as_str().unwrap().to_string());

    // app sees the task finish.
    let deadline = Instant::now() + Duration::from_secs(90);
    let task = loop {
        let t = app.task(&task_id).await.unwrap();
        if matches!(t.state, TaskState::Done | TaskState::Failed) {
            break t;
        }
        assert!(Instant::now() < deadline, "task did not finish: {t:?}\nweb: {:?}\napp: {:?}", web_lines.lock().unwrap(), app_lines.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let thread = app.messages(&task_id, None).await.unwrap();
    assert_eq!(task.state, TaskState::Done, "{task:?}\nthread: {thread:#?}\nweb: {:?}", web_lines.lock().unwrap());

    let result = thread.iter().find(|m| m.kind == MsgKind::Result).expect("result message");
    assert!(result.body.contains(PR_URL), "{}", result.body);
    let question = thread.iter().position(|m| m.kind == MsgKind::Question).expect("question");
    let answer = thread.iter().position(|m| m.kind == MsgKind::Answer).expect("answer");
    assert!(question < answer);
    assert_eq!(thread[answer].answered_by, Some(AnsweredBy::Ai));
    assert!(!thread[answer].needs_human);

    let prs: Vec<_> = mock.seen.lock().unwrap().iter().filter(|(m, p)| m == "POST" && p.ends_with("/pulls")).cloned().collect();
    assert_eq!(prs.len(), 1, "{prs:?}");

    let worklog = app.worklog(&task_id).await.unwrap();
    assert!(worklog.iter().any(|e| e.kind == WorklogKind::Edit), "{worklog:#?}");
    let changes = worklog.iter().find(|e| e.kind == WorklogKind::Changes).unwrap_or_else(|| panic!("no changes entry: {worklog:#?}"));
    assert!(changes.text.contains("- 추가 birth-year.txt (+1 −0)") && changes.text.contains("fake: add birthYear"), "{}", changes.text);

    // The requester's AI sees the same entry through MCP get_thread and can fetch the full diff.
    let args = serde_json::json!({"room": ROOM, "task_id": task_id.as_str()});
    let res = mcp_client.call_tool(CallToolRequestParams::new("get_thread").with_arguments(args.as_object().unwrap().clone())).await.unwrap();
    let text: String = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
    let got: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entry = got["worklog"].as_array().unwrap().iter().find(|w| w["kind"] == "changes").unwrap_or_else(|| panic!("{got:#}"));
    let entry_text = entry["text"].as_str().unwrap();
    let art = entry_text.split("결과물 ").nth(1).unwrap().split(['.', ' ']).next().unwrap();
    let args = serde_json::json!({"room": ROOM, "artifact_id": art});
    let res = mcp_client.call_tool(CallToolRequestParams::new("download_artifact").with_arguments(args.as_object().unwrap().clone())).await.unwrap();
    assert_ne!(res.is_error, Some(true), "{res:?}");
    let path: String = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
    let patch = std::fs::read_to_string(path.trim()).unwrap();
    assert!(patch.contains("+birthYear: number"), "{patch}");

    // The requester side printed the request's progress.
    assert!(app_lines.lock().unwrap().iter().any(|l| l.contains(task_id.as_str())), "{:?}", app_lines.lock().unwrap());

    mcp_client.cancel().await.unwrap();
    app_serve.shutdown().await;
    web_serve.shutdown().await;
    h.shutdown().await;
}
