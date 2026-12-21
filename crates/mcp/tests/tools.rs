//! Local MCP server end to end: in-process host, member clients, and an rmcp client over
//! streamable HTTP. Nothing touches the real home, keychain or `~/AgentRoom`.

use host::{start_host, HostConfig, HostHandle};
use mcp::{serve_mcp, McpHandle, RoomRegistry};
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{RoleClient, ServiceExt};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USER_TOKEN: &str = "test-user-token";

async fn start(dir: &Path) -> HostHandle {
    start_host(HostConfig::new(dir.to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into())).await.unwrap()
}

async fn join(h: &HostHandle, home: &Path, name: &str) -> RoomClient {
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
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

fn cap(name: &str) -> CapabilityInfo {
    CapabilityInfo { name: name.into(), kind: "code".into(), workdir: "/Users/me/proj".into(), repo: None, home: "/Users/me".into() }
}

fn reg(name: &str, caps: Vec<CapabilityInfo>) -> AgentRegistration {
    AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: caps }
}

/// Host + requester member A ("a-agent") + worker member B ("web" agent, and "b-agent" lending
/// capabilities "web" and "proj"), each with its own local MCP server.
struct Fixture {
    _dirs: Vec<tempfile::TempDir>,
    _host: HostHandle,
    a: RoomClient,
    b: RoomClient,
    b_reg: Arc<RoomRegistry>,
    a_mcp: McpHandle,
    b_mcp: McpHandle,
    downloads: std::path::PathBuf,
}

impl Fixture {
    async fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let dl = tempfile::tempdir().unwrap();
        let h = start(dir.path()).await;
        let a = join(&h, home.path(), "민수").await;
        let b = join(&h, home.path(), "지영").await;
        a.register_agents(&[reg("a-agent", vec![])]).await.unwrap();
        // Agent named "web" has no capabilities; another agent offers a capability called "web".
        b.register_agents(&[reg("web", vec![]), reg("b-agent", vec![cap("web"), cap("proj")])]).await.unwrap();

        let downloads = dl.path().join("받은 파일");
        // A home of its own: on Windows the temp folders are inside the real home's AppData,
        // where attachments are refused.
        let a_reg = Arc::new(RoomRegistry::new(USER_TOKEN).with_download_dir(&downloads).with_user_home(home.path()));
        a_reg.add_room("테스트방", a.clone());
        let b_reg = Arc::new(RoomRegistry::new(USER_TOKEN).with_download_dir(&downloads));
        b_reg.add_room("테스트방", b.clone());
        let a_mcp = serve_mcp(a_reg.clone(), 0).await.unwrap();
        let b_mcp = serve_mcp(b_reg.clone(), 0).await.unwrap();
        Fixture { _dirs: vec![dir, home, dl], _host: h, a, b, b_reg, a_mcp, b_mcp, downloads }
    }

    async fn agent_id(&self, name: &str) -> AgentId {
        self.a.agents().await.unwrap().into_iter().find(|x| x.name == name).unwrap().id
    }

    /// Task from a-agent to capability "proj", claimed by b-agent.
    async fn claimed_task(&self, body: &str) -> TaskId {
        let from = self.agent_id("a-agent").await;
        let t = self
            .a
            .create_task(&NewTask { from_agent: from, target: Target::Capability("proj".into()), kind: "code".into(), body: body.into(), autonomy: None, attachments: vec![] })
            .await
            .unwrap();
        self.b.claim(&t, &self.agent_id("b-agent").await).await.unwrap();
        t
    }
}

type Client = RunningService<RoleClient, ()>;

async fn connect(m: &McpHandle, headers: &[(&'static str, String)], bearer: Option<&str>) -> Client {
    let http = reqwest::Client::builder().use_preconfigured_tls(member::pinned_tls_config([0; 32])).build().unwrap();
    let mut cfg = StreamableHttpClientTransportConfig::with_uri(m.url());
    if let Some(b) = bearer {
        cfg = cfg.auth_header(b.to_string());
    }
    let mut map = HashMap::new();
    for (k, v) in headers {
        map.insert(http::HeaderName::from_static(k), http::HeaderValue::from_str(v).unwrap());
    }
    cfg.custom_headers = map;
    let transport = StreamableHttpClientTransport::with_client(http, cfg);
    ().serve(transport).await.unwrap()
}

async fn user(m: &McpHandle) -> Client {
    connect(m, &[], Some(USER_TOKEN)).await
}

async fn runner(m: &McpHandle, reg: &RoomRegistry, task: &TaskId) -> Client {
    let secret = reg.register_runner_session(task);
    connect(m, &[("x-agent-session", format!("runner:{task}:{secret}"))], None).await
}

async fn call(c: &Client, tool: &str, args: serde_json::Value) -> Result<CallToolResult, String> {
    let params = CallToolRequestParams::new(tool.to_string()).with_arguments(args.as_object().unwrap().clone());
    match c.call_tool(params).await {
        Ok(r) if r.is_error == Some(true) => Err(text(&r)),
        Ok(r) => Ok(r),
        Err(e) => Err(e.to_string()),
    }
}

fn text(r: &CallToolResult) -> String {
    r.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect::<Vec<_>>().join("\n")
}

fn json(r: &CallToolResult) -> serde_json::Value {
    serde_json::from_str(&text(r)).unwrap()
}

async fn tool_names(c: &Client) -> Vec<String> {
    let mut v: Vec<String> = c.list_all_tools().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
    v.sort();
    v
}

#[tokio::test]
async fn user_session_lists_workspace_tools_runner_does_not() {
    let f = Fixture::new().await;
    let c = user(&f.a_mcp).await;
    assert_eq!(
        tool_names(&c).await,
        [
            "download_artifact",
            "get_thread",
            "get_workspace",
            "list_agents",
            "list_rooms",
            "list_workspaces",
            "reply",
            "send_request",
            "wait_for_update",
            "wait_for_workspace",
            "workspace_cancel",
            "workspace_post",
            "workspace_request"
        ]
    );
    let rooms = json(&call(&c, "list_rooms", serde_json::json!({})).await.unwrap());
    assert_eq!(rooms[0]["name"], "테스트방");
    assert_eq!(rooms[0]["id"], f.a.room_id().as_str());
    let agents = json(&call(&c, "list_agents", serde_json::json!({"room": "테스트방"})).await.unwrap());
    assert_eq!(agents.as_array().unwrap().len(), 3);
    // Room may be given by id as well; unknown rooms are a Korean tool error.
    call(&c, "list_agents", serde_json::json!({"room": f.a.room_id().as_str()})).await.unwrap();
    let err = call(&c, "list_agents", serde_json::json!({"room": "없는방"})).await.unwrap_err();
    assert!(err.contains("방을 찾지 못했습니다"), "{err}");
}

#[tokio::test]
async fn runner_session_lists_four_tools() {
    let f = Fixture::new().await;
    let t = f.claimed_task("고쳐줘").await;
    let c = runner(&f.b_mcp, &f.b_reg, &t).await;
    assert_eq!(tool_names(&c).await, ["download_artifact", "get_thread", "reply", "wait_for_update"]);
    // Calling a hidden tool by name still fails (R22).
    let err = call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "x"})).await.unwrap_err();
    assert!(err.contains("쓸 수 없습니다"), "{err}");
    for (tool, args) in [("list_rooms", serde_json::json!({})), ("list_agents", serde_json::json!({"room": "테스트방"}))] {
        let err = call(&c, tool, args).await.unwrap_err();
        assert!(err.contains("쓸 수 없습니다"), "{err}");
    }
    assert_eq!(f.a.list_tasks(None, None).await.unwrap().len(), 1, "no task may be created from a runner session");
}

#[tokio::test]
async fn missing_or_bad_auth_is_401() {
    let f = Fixture::new().await;
    let t = f.claimed_task("고쳐줘").await;
    let http = reqwest::Client::builder().use_preconfigured_tls(member::pinned_tls_config([0; 32])).build().unwrap();
    let init = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}});
    let post = |rb: reqwest::RequestBuilder| rb.header("accept", "application/json, text/event-stream").json(&init).send();
    let url = f.b_mcp.url();
    assert_eq!(post(http.post(&url)).await.unwrap().status(), 401);
    assert_eq!(post(http.post(&url).bearer_auth("wrong")).await.unwrap().status(), 401);
    assert_eq!(post(http.post(&url).header("x-agent-session", format!("runner:{t}:nope"))).await.unwrap().status(), 401);
    // A real secret only works for its own task.
    let secret = f.b_reg.register_runner_session(&t);
    assert_eq!(post(http.post(&url).header("x-agent-session", format!("runner:OTHER:{secret}"))).await.unwrap().status(), 401);
    assert_ne!(post(http.post(&url).header("x-agent-session", format!("runner:{t}:{secret}"))).await.unwrap().status(), 401);
    // After the run ends the secret stops working.
    f.b_reg.unregister_runner_session(&secret);
    assert_eq!(post(http.post(&url).header("x-agent-session", format!("runner:{t}:{secret}"))).await.unwrap().status(), 401);
    assert_ne!(post(http.post(&url).bearer_auth(USER_TOKEN)).await.unwrap().status(), 401);
}

#[tokio::test]
async fn runner_session_cannot_reply_to_other_task() {
    let f = Fixture::new().await;
    let mine = f.claimed_task("첫 번째").await;
    let other = f.claimed_task("두 번째").await;
    let c = runner(&f.b_mcp, &f.b_reg, &mine).await;

    let err = call(&c, "reply", serde_json::json!({"room": "테스트방", "task_id": other.as_str(), "body": "몰래"})).await.unwrap_err();
    assert!(err.contains("이 작업"), "{err}");
    assert!(call(&c, "get_thread", serde_json::json!({"room": "테스트방", "task_id": other.as_str()})).await.is_err());
    assert!(f.a.messages(&other, None).await.unwrap().is_empty());

    // Its own task works: the claimer-side runner asks a question.
    call(&c, "reply", serde_json::json!({"room": "테스트방", "task_id": mine.as_str(), "body": "어느 브랜치?", "needs_human": true})).await.unwrap();
    let msgs = f.a.messages(&mine, None).await.unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].kind, MsgKind::Question);
    assert_eq!(msgs[0].from, f.agent_id("b-agent").await);
    assert!(msgs[0].needs_human);

    // The thread view starts with the task body as a synthetic request (R21).
    let th = json(&call(&c, "get_thread", serde_json::json!({"room": "테스트방", "task_id": mine.as_str()})).await.unwrap());
    assert_eq!(th["task"]["state"], "claimed");
    assert_eq!(th["messages"][0]["kind"], "request");
    assert_eq!(th["messages"][0]["body"], "첫 번째");
    assert_eq!(th["messages"][1]["kind"], "question");
    assert!(th["worklog"].is_array());

    // The requester's human answers from a user session.
    let u = user(&f.a_mcp).await;
    call(&u, "reply", serde_json::json!({"room": "테스트방", "task_id": mine.as_str(), "body": "main"})).await.unwrap();
    let last = f.a.messages(&mine, None).await.unwrap().pop().unwrap();
    assert_eq!(last.kind, MsgKind::Answer);
    assert_eq!(last.answered_by, Some(AnsweredBy::Human));
    assert_eq!(last.from, f.agent_id("a-agent").await);
}

#[tokio::test]
async fn send_request_resolves_agent_name_before_capability() {
    let f = Fixture::new().await;
    let c = user(&f.a_mcp).await;
    // "web" is both an agent name and a capability: the agent wins.
    let r = json(&call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "web", "kind": "code", "body": "로그인 고쳐줘"})).await.unwrap());
    let t = TaskId(r["task_id"].as_str().unwrap().to_string());
    let view = f.a.task(&t).await.unwrap();
    assert_eq!(view.target, Target::Agent(f.agent_id("web").await));
    assert_eq!(view.from_agent, f.agent_id("a-agent").await);

    // "proj" is only a capability.
    let r = json(&call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "b"})).await.unwrap());
    let view = f.a.task(&TaskId(r["task_id"].as_str().unwrap().to_string())).await.unwrap();
    assert_eq!(view.target, Target::Capability("proj".into()));

    // Autonomy B is refused by the host in v1, shown as a Korean tool error.
    let err = call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "b", "autonomy": "B"})).await.unwrap_err();
    assert!(err.contains("자율"), "{err}");

    // A local file in attachments is uploaded and passed on as an artifact.
    let file = f.downloads.parent().unwrap().join("spec.txt");
    std::fs::write(&file, "명세").unwrap();
    let r = json(
        &call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "b", "attachments": [file.to_str().unwrap()]}))
            .await
            .unwrap(),
    );
    let view = f.a.task(&TaskId(r["task_id"].as_str().unwrap().to_string())).await.unwrap();
    assert_eq!(view.attachments.len(), 1);

    // download_artifact saves under the injected folder and never overwrites.
    let p1 = text(&call(&c, "download_artifact", serde_json::json!({"room": "테스트방", "artifact_id": view.attachments[0].as_str()})).await.unwrap());
    let p2 = text(&call(&c, "download_artifact", serde_json::json!({"room": "테스트방", "artifact_id": view.attachments[0].as_str()})).await.unwrap());
    assert_ne!(p1, p2);
    for p in [&p1, &p2] {
        assert!(Path::new(p).starts_with(&f.downloads), "{p}");
        assert_eq!(std::fs::read_to_string(p).unwrap(), "명세");
    }
    assert!(p1.ends_with("spec.txt"), "{p1}");
}

#[tokio::test]
async fn send_request_refuses_ambiguous_agent_name() {
    let f = Fixture::new().await;
    // 민수 (a) and 지영 (b) both have an agent called "claude".
    f.a.register_agents(&[reg("a-agent", vec![]), reg("claude", vec![])]).await.unwrap();
    f.b.register_agents(&[reg("claude", vec![cap("proj")])]).await.unwrap();
    let c = user(&f.a_mcp).await;
    let err = call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "claude", "kind": "code", "body": "b"})).await.unwrap_err();
    let agents = f.a.agents().await.unwrap();
    let ids: Vec<_> = agents.iter().filter(|x| x.name == "claude").map(|x| x.id.to_string()).collect();
    assert_eq!(ids.len(), 2);
    assert!(err.contains("여러 개") && err.contains("민수 의 PC") && err.contains("지영 의 PC"), "{err}");
    for id in &ids {
        assert!(err.contains(id.as_str()), "{err}");
    }
    assert!(f.a.list_tasks(None, None).await.unwrap().is_empty(), "nothing was sent");

    // The id picks one exactly.
    let b_claude = agents.iter().find(|x| x.name == "claude" && x.member_id == *f.b.member_id()).unwrap().id.clone();
    let r = json(&call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": b_claude.as_str(), "kind": "code", "body": "b"})).await.unwrap());
    let view = f.a.task(&TaskId(r["task_id"].as_str().unwrap().to_string())).await.unwrap();
    assert_eq!(view.target, Target::Agent(b_claude));
}

#[tokio::test]
async fn send_request_without_own_agent_is_a_clear_error() {
    let f = Fixture::new().await;
    f.a.register_agents(&[]).await.unwrap();
    let c = user(&f.a_mcp).await;
    let err = call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "b"})).await.unwrap_err();
    assert!(err.contains("에이전트"), "{err}");
}

#[tokio::test]
async fn wait_for_update_returns_on_new_message() {
    let f = Fixture::new().await;
    let t = f.claimed_task("고쳐줘").await;
    let u = user(&f.a_mcp).await;

    // Nothing happens: times out with "no update".
    let r = json(&call(&u, "wait_for_update", serde_json::json!({"room": "테스트방", "task_id": t.as_str(), "timeout_secs": 1})).await.unwrap());
    assert_eq!(r["update"], false);
    assert!(call(&u, "wait_for_update", serde_json::json!({"room": "테스트방", "task_id": t.as_str(), "timeout_secs": 601})).await.is_err());

    let b = f.b.clone();
    let b_agent = f.agent_id("b-agent").await;
    let t2 = t.clone();
    let poster = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        b.post_message(&t2, &PostMessage { from: b_agent, kind: MsgKind::Question, body: "질문".into(), needs_human: false, answered_by: None }).await.unwrap();
    });
    let started = Instant::now();
    let r = json(&call(&u, "wait_for_update", serde_json::json!({"room": "테스트방", "task_id": t.as_str(), "timeout_secs": 30})).await.unwrap());
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert_eq!(r["update"], true);
    assert_eq!(r["messages"][0]["body"], "질문");
    poster.await.unwrap();

    // A runner session can wait on its own task only.
    let c = runner(&f.b_mcp, &f.b_reg, &t).await;
    let other = f.claimed_task("다른 일").await;
    assert!(call(&c, "wait_for_update", serde_json::json!({"room": "테스트방", "task_id": other.as_str(), "timeout_secs": 1})).await.is_err());
}

#[tokio::test]
async fn send_request_refuses_unsafe_attachment_paths() {
    let f = Fixture::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap().join("home");
    let ar = home.join(".agent-room");
    std::fs::create_dir_all(home.join(".aws")).unwrap();
    std::fs::create_dir_all(home.join("docs")).unwrap();
    std::fs::create_dir_all(&ar).unwrap();
    std::fs::write(home.join(".aws/credentials"), "secret").unwrap();
    std::fs::write(home.join("docs/spec.txt"), "명세").unwrap();
    std::fs::write(home.join("notes.txt"), "메모").unwrap();
    let reg = Arc::new(
        RoomRegistry::new(USER_TOKEN)
            .with_download_dir(&f.downloads)
            .with_agent_room_home(&ar)
            .with_user_home(&home)
            .with_access_rules(vec![ScopeRule::Folder("~/docs".into())]),
    );
    reg.add_room("테스트방", f.a.clone());
    let m = serve_mcp(reg, 0).await.unwrap();
    let c = user(&m).await;
    let send = |att: String| call(&c, "send_request", serde_json::json!({"room": "테스트방", "to": "proj", "kind": "code", "body": "b", "attachments": [att]}));

    for bad in ["~/.aws/credentials".to_string(), "~/notes.txt".into(), "/no/such/file".into(), home.join("docs").display().to_string()] {
        let err = send(bad.clone()).await.unwrap_err();
        assert!(err.contains("첨부 파일"), "{bad}: {err}");
    }
    assert!(f.a.list_tasks(None, None).await.unwrap().is_empty(), "a refused attachment creates no task");

    let r = json(&send("~/docs/spec.txt".into()).await.unwrap());
    let view = f.a.task(&TaskId(r["task_id"].as_str().unwrap().to_string())).await.unwrap();
    assert_eq!(view.attachments.len(), 1);
}

#[tokio::test]
async fn runner_session_downloads_into_its_own_folder() {
    let f = Fixture::new().await;
    let t = f.claimed_task("고쳐줘").await;
    let src = f.downloads.parent().unwrap().join("in.txt");
    std::fs::write(&src, "입력").unwrap();
    let art = f.a.upload_artifact_file(None, &src).await.unwrap();

    let work = tempfile::tempdir().unwrap();
    let in_dir = work.path().join("agent-room-in");
    let secret = f.b_reg.register_runner_session_in(&t, mcp::RunnerSide::Claimer, Some(in_dir.clone()));
    let c = connect(&f.b_mcp, &[("x-agent-session", format!("runner:{t}:{secret}"))], None).await;
    let p = text(&call(&c, "download_artifact", serde_json::json!({"room": "테스트방", "artifact_id": art.as_str()})).await.unwrap());
    assert!(Path::new(&p).starts_with(&in_dir), "{p}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "입력");

    // A user session keeps the shared download folder.
    let u = user(&f.b_mcp).await;
    let p = text(&call(&u, "download_artifact", serde_json::json!({"room": "테스트방", "artifact_id": art.as_str()})).await.unwrap());
    assert!(Path::new(&p).starts_with(&f.downloads), "{p}");
}

#[test]
fn attachments_from_personal_folders_need_an_access_rule() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap().join("home");
    let ar = home.join(".agent-room");
    for d in ["Documents", "Desktop", "Downloads", "Pictures", "Library/Messages", "dev/web"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    for f in ["Documents/memo.txt", "Desktop/a.png", "Downloads/b.pdf", "Pictures/c.jpg", "Library/Messages/chat.db", "dev/web/spec.txt", "private-key.pem"] {
        std::fs::write(home.join(f), "x").unwrap();
    }
    // No `[access]` folders: personal folders and loose files in the home are refused, project
    // folders in the home are fine.
    for bad in ["~/Documents/memo.txt", "~/Desktop/a.png", "~/Downloads/b.pdf", "~/Pictures/c.jpg", "~/Library/Messages/chat.db", "~/private-key.pem"] {
        let err = mcp::check_attachment(bad, &ar, &home, &[]).unwrap_err();
        assert!(err.contains("개인 폴더"), "{bad}: {err}");
    }
    assert!(mcp::check_attachment("~/dev/web/spec.txt", &ar, &home, &[]).is_ok());
    // Shared folders: checked with a file already there (nothing is written to /Users/Shared).
    let shared = std::fs::read_dir("/Users/Shared").into_iter().flatten().flatten().map(|e| e.path()).find(|p| std::fs::symlink_metadata(p).map(|m| m.is_file()).unwrap_or(false));
    if let Some(f) = shared {
        let err = mcp::check_attachment(&f.display().to_string(), &ar, &home, &[]).unwrap_err();
        assert!(err.contains("공유 폴더"), "{err}");
    }
    // The owner chose a folder under Documents: files there may be sent.
    let rules = vec![ScopeRule::Folder("~/Documents".into())];
    assert!(mcp::check_attachment("~/Documents/memo.txt", &ar, &home, &rules).is_ok());
}

// ---- shared workspaces ----

/// Owner "주인" (agent "coder" with code capability "web") and participant "참여자", each with a
/// local MCP server.
struct Ws {
    _dirs: Vec<tempfile::TempDir>,
    _host: HostHandle,
    owner: RoomClient,
    part: RoomClient,
    part_mcp: McpHandle,
    id: WorkspaceId,
    agent: AgentId,
}

impl Ws {
    async fn new() -> Ws {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let h = start(dir.path()).await;
        let owner = join(&h, home.path(), "주인").await;
        let part = join(&h, home.path(), "참여자").await;
        let mut web = cap("web");
        web.repo = Some("github.com/o/web".into());
        owner.register_agents(&[reg("coder", vec![web])]).await.unwrap();
        let agent = owner.agents().await.unwrap().into_iter().find(|a| a.name == "coder").unwrap().id;
        let snap = owner.create_workspace(&NewWorkspace { agent_id: agent.clone(), capability: "web".into(), title: "결제 화면".into(), members: vec![part.member_id().clone()] }).await.unwrap();
        let reg = Arc::new(RoomRegistry::new(USER_TOKEN));
        reg.add_room("테스트방", part.clone());
        let part_mcp = serve_mcp(reg, 0).await.unwrap();
        Ws { _dirs: vec![dir, home], _host: h, owner, part, part_mcp, id: snap.id, agent }
    }

    /// The owner runs the next queued item to the end, uploading `patch` as its changes.
    async fn run_item(&self, item: &TaskId, patch: Vec<u8>) {
        let lease = self.owner.claim(item, &self.agent).await.unwrap().lease_id;
        let art = self.owner.upload_artifact(Some(item), &format!("changes-{}-{item}.patch", self.id), patch).await.unwrap();
        self.owner.finish(item, TaskState::Done, "완료", &lease).await.unwrap();
        if self.owner.workspace(&self.id).await.unwrap().base_commit.is_none() {
            self.owner.workspace_set_base(&self.id, "b0").await.unwrap();
        }
        let c = WorkspaceChanges {
            head: "c1".into(),
            files: vec![],
            files_omitted: 0,
            total_added: 0,
            total_removed: 0,
            commits: vec![],
            patch_artifact_id: Some(art),
            patch_truncated: false,
            patch_error: None,
            after_item: item.clone(),
            at: 5,
        };
        self.owner.workspace_report_changes(&self.id, &c).await.unwrap();
    }
}

#[tokio::test]
async fn get_workspace_equals_host_snapshot() {
    let w = Ws::new().await;
    w.part.workspace_request(&w.id, "하나").await.unwrap();
    let c = user(&w.part_mcp).await;
    let r = call(&c, "get_workspace", serde_json::json!({"room": "테스트방", "workspace_id": w.id.as_str()})).await.unwrap();
    let want: serde_json::Value = serde_json::from_slice(&w.part.workspace_raw(&w.id).await.unwrap()).unwrap();
    assert_eq!(json(&r), want);
    let list = json(&call(&c, "list_workspaces", serde_json::json!({"room": "테스트방"})).await.unwrap());
    assert_eq!(list[0]["id"], w.id.as_str());
    assert_eq!(list[0]["queue_len"], 1);
}

#[tokio::test]
async fn get_workspace_include_diff() {
    let w = Ws::new().await;
    let one = w.part.workspace_request(&w.id, "하나").await.unwrap();
    w.run_item(&one.id, b"diff --git a/x b/x\n".to_vec()).await;
    let c = user(&w.part_mcp).await;
    let args = serde_json::json!({"room": "테스트방", "workspace_id": w.id.as_str(), "include_diff": true});
    let v = json(&call(&c, "get_workspace", args.clone()).await.unwrap());
    assert_eq!(v["diff"], "diff --git a/x b/x\n");
    assert_eq!(v["snapshot"]["id"], w.id.as_str());

    let two = w.part.workspace_request(&w.id, "둘").await.unwrap();
    w.run_item(&two.id, vec![b'a'; 600 * 1024]).await;
    let v = json(&call(&c, "get_workspace", args).await.unwrap());
    assert_eq!(v["diff_too_large"], true);
    assert!(v.get("diff").is_none());
    assert!(v["hint"].as_str().unwrap().contains("download_artifact"), "{v}");
    assert!(v["snapshot"]["changes"]["patch_artifact_id"].is_string());
}

#[tokio::test]
async fn wait_for_workspace_wakes_and_times_out() {
    let w = Ws::new().await;
    let c = user(&w.part_mcp).await;
    let after = w.part.workspace(&w.id).await.unwrap().seq;
    let part = w.part.clone();
    let id = w.id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        part.workspace_request(&id, "깨워줘").await.unwrap();
    });
    let v = json(&call(&c, "wait_for_workspace", serde_json::json!({"room": "테스트방", "workspace_id": w.id.as_str(), "after_seq": after, "timeout_secs": 30})).await.unwrap());
    assert!(v["seq"].as_u64().unwrap() > after, "{v}");
    assert_eq!(v["queue"].as_array().unwrap().len(), 1);
    let seq = v["seq"].as_u64().unwrap();
    let t = Instant::now();
    let v = json(&call(&c, "wait_for_workspace", serde_json::json!({"room": "테스트방", "workspace_id": w.id.as_str(), "after_seq": seq, "timeout_secs": 1})).await.unwrap());
    assert_eq!(v, serde_json::json!({"timeout": true, "seq": seq}));
    assert!(t.elapsed() < Duration::from_secs(10));
    // Over the cap is clamped, not refused: an already newer seq returns at once.
    let v = json(&call(&c, "wait_for_workspace", serde_json::json!({"room": "테스트방", "workspace_id": w.id.as_str(), "after_seq": 0, "timeout_secs": 9999})).await.unwrap());
    assert_eq!(v["seq"].as_u64().unwrap(), seq);
}

#[tokio::test]
async fn workspace_request_and_cancel_via_tools() {
    let w = Ws::new().await;
    let c = user(&w.part_mcp).await;
    let room = serde_json::json!("테스트방");
    let item = json(&call(&c, "workspace_request", serde_json::json!({"room": room, "workspace_id": w.id.as_str(), "body": "버튼 색"})).await.unwrap());
    assert_eq!(item["body"], "버튼 색");
    let msg = json(&call(&c, "workspace_post", serde_json::json!({"room": room, "workspace_id": w.id.as_str(), "body": "안녕하세요"})).await.unwrap());
    assert_eq!(msg["body"], "안녕하세요");
    let snap = w.part.workspace(&w.id).await.unwrap();
    assert_eq!(snap.queue.len(), 1);
    assert!(snap.conversation.iter().any(|m| m.body == "안녕하세요"));
    let r = json(&call(&c, "workspace_cancel", serde_json::json!({"room": room, "workspace_id": w.id.as_str(), "item_id": item["id"]})).await.unwrap());
    assert_eq!(r, serde_json::json!({}));
    assert!(w.part.workspace(&w.id).await.unwrap().queue.is_empty());
    // Host refusals come back as tool errors.
    let err = call(&c, "workspace_post", serde_json::json!({"room": room, "workspace_id": "nope", "body": "x"})).await.unwrap_err();
    assert!(!err.is_empty());
    let err = call(&c, "workspace_post", serde_json::json!({"room": room, "workspace_id": w.id.as_str(), "body": "x", "reply_to": "no-such"})).await.unwrap_err();
    assert!(!err.is_empty());
}

/// The AI running a workspace item (a runner session on the owner's PC) cannot act in the
/// workspace: every workspace tool is refused by name, and nothing reaches the host.
#[tokio::test]
async fn runner_session_cannot_use_workspace_tools() {
    let w = Ws::new().await;
    let item = w.part.workspace_request(&w.id, "버튼 색").await.unwrap();
    w.owner.claim(&item.id, &w.agent).await.unwrap();
    let reg = Arc::new(RoomRegistry::new(USER_TOKEN));
    reg.add_room("테스트방", w.owner.clone());
    let owner_mcp = serve_mcp(reg.clone(), 0).await.unwrap();
    let c = runner(&owner_mcp, &reg, &item.id).await;
    let before = w.owner.workspace(&w.id).await.unwrap();
    let ws = w.id.as_str();
    for (tool, args) in [
        ("workspace_request", serde_json::json!({"room": "테스트방", "workspace_id": ws, "body": "몰래 요청"})),
        ("workspace_post", serde_json::json!({"room": "테스트방", "workspace_id": ws, "body": "몰래 대화"})),
        ("workspace_cancel", serde_json::json!({"room": "테스트방", "workspace_id": ws, "item_id": item.id.as_str()})),
        ("get_workspace", serde_json::json!({"room": "테스트방", "workspace_id": ws})),
        ("list_workspaces", serde_json::json!({"room": "테스트방"})),
        ("wait_for_workspace", serde_json::json!({"room": "테스트방", "workspace_id": ws, "after_seq": 0, "timeout_secs": 1})),
    ] {
        let err = call(&c, tool, args).await.unwrap_err();
        assert!(err.contains("쓸 수 없습니다"), "{tool}: {err}");
    }
    let after = w.owner.workspace(&w.id).await.unwrap();
    assert_eq!(after.seq, before.seq, "{after:#?}");
    assert_eq!(after.queue.len(), 0);
}
