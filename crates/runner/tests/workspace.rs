//! Fake agent (`scripts/fake-agent.sh`) markers used by shared-workspace runs (R13, Preflight P1).

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use proto::{AgentId, Autonomy, RoomId, Target, TaskId, TaskState, TaskView};
use runner::prompt::build_workspace_prompt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fake-agent.sh")
        .canonicalize()
        .unwrap()
}

fn task(body: &str) -> TaskView {
    TaskView {
        id: TaskId("01JTASK".into()),
        room_id: RoomId("r1".into()),
        from_agent: AgentId("a".into()),
        target: Target::Capability("웹".into()),
        kind: "code".into(),
        body: body.into(),
        autonomy: Autonomy::A,
        attachments: vec![],
        state: TaskState::Claimed,
        claimed_by: None,
        result: None,
        created_at: 0,
        workspace_id: None,
    }
}

fn run_fake(dir: &Path, prompt: &str) -> String {
    let file = dir.join("prompt.txt");
    std::fs::write(&file, prompt).unwrap();
    let out = Command::new("sh")
        .arg(fake_agent())
        .arg(&file)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn git_init(dir: &Path) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn touch_marker_writes_file() {
    let tmp = tempfile::tempdir().unwrap();
    git_init(tmp.path());
    let prompt = build_workspace_prompt(
        &task("TOUCH a.txt\nTOUCH sub/b.txt"),
        "건우",
        tmp.path(),
        &[],
    );
    run_fake(tmp.path(), &prompt);
    let a = std::fs::read_to_string(tmp.path().join("a.txt")).unwrap();
    assert_eq!(a.trim(), "# Agent Room 요청 (작업 01JTASK)");
    assert!(
        !tmp.path().join("sub/b.txt").exists(),
        "names with a slash are refused"
    );
    let log = Command::new("git")
        .arg("-C")
        .arg(tmp.path())
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&log.stderr).contains("does not have any commits")
            || log.stdout.is_empty(),
        "nothing committed"
    );
    let status = Command::new("git")
        .arg("-C")
        .arg(tmp.path())
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("a.txt"),
        "a.txt stays uncommitted"
    );
}

#[test]
fn markers_in_history_lines_are_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    git_init(tmp.path());
    let history = vec![(
        "지영".to_string(),
        "TOUCH leaked.txt FAIL COMMIT".to_string(),
    )];
    let prompt = build_workspace_prompt(&task("TOUCH real.txt"), "건우", tmp.path(), &history);
    assert!(prompt.contains("TOUCH leaked.txt FAIL COMMIT"));
    run_fake(tmp.path(), &prompt);
    assert!(tmp.path().join("real.txt").exists());
    assert!(
        !tmp.path().join("leaked.txt").exists(),
        "history must not trigger markers"
    );
    assert!(!tmp.path().join("fake-change.txt").exists());
}

// ---------- running, finishing and discarding workspace items (Task 7) ----------

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::Router;
use host::{start_host, HostConfig, HostHandle};
use mcp::RoomRegistry;
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use runner::pr::{ApiBases, CredsSource, HostCreds, StaticCreds};
use runner::workspace::{discard_workspace, finish_workspace, run_workspace_item};
use runner::{RunContext, RunOutcome, RunnerConfig};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CAP: &str = "웹 코드 수정";

#[derive(Clone, Default)]
struct Mock {
    /// `(method, path)` of every API call.
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

async fn record(State(m): State<Mock>, method: Method, uri: Uri) -> impl IntoResponse {
    m.seen.lock().unwrap().push((method.to_string(), uri.path().to_string()));
    if method == Method::GET {
        return (StatusCode::OK, axum::Json(serde_json::json!([])));
    }
    (StatusCode::CREATED, axum::Json(serde_json::json!({"html_url": "https://github.com/exampleco/web/pull/42"})))
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim_end().to_string()
}

struct Env {
    _dirs: Vec<tempfile::TempDir>,
    _host: HostHandle,
    client: RoomClient,
    worker: AgentId,
    home: PathBuf,
    user_home: PathBuf,
    repo: PathBuf,
    bare: PathBuf,
    cfg: RunnerConfig,
    api: ApiBases,
    mock: Mock,
}

/// Owner member with a code capability on a repo whose GitHub-looking `origin` is redirected to a
/// local bare repo; the fake agent runs the items; a mock answers the PR API.
async fn env() -> Env {
    let host_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let h = start_host(HostConfig::new(host_dir.path().to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into())).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let mut events = h.subscribe();
    let opts = JoinOptions { allow_loopback: true, home: Some(home.path().to_path_buf()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&h.create_invite(), "건우", opts).await.unwrap();
    let id = pending.member_id().clone();
    loop {
        if let Event::MemberPending { member_id, .. } = events.recv().await.unwrap() {
            if member_id == id {
                break;
            }
        }
    }
    h.approve(&id).unwrap();
    let client = pending.wait_approved().await.unwrap();

    let origin_url = "https://github.com/exampleco/web.git";
    let bare = work.path().join("origin.git");
    std::fs::create_dir_all(&bare).unwrap();
    git_out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let repo = work.path().join("web");
    std::fs::create_dir_all(&repo).unwrap();
    git_out(&repo, &["init", "-q", "-b", "main"]);
    git_out(&repo, &["config", "user.name", "owner"]);
    git_out(&repo, &["config", "user.email", "owner@example.com"]);
    git_out(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git_out(&repo, &["add", "README.md"]);
    git_out(&repo, &["commit", "-q", "-m", "init"]);
    git_out(&repo, &["remote", "add", "origin", origin_url]);
    git_out(&repo, &["config", &format!("url.file://{}.insteadOf", bare.display()), origin_url]);
    git_out(&repo, &["push", "-q", "origin", "main"]);
    let repo = repo.canonicalize().unwrap();

    let user_home = work.path().canonicalize().unwrap();
    let template = format!("sh '{}' {{prompt_file}}", fake_agent().display());
    let toml = format!(
        "[[agent]]\nname = \"web-agent\"\nruntime = \"custom\"\ncommand_template = {template:?}\n\n[[agent.capability]]\nname = \"{CAP}\"\nworkdir = {:?}\nkind = \"code\"\n",
        repo.display().to_string()
    );
    let (cfg, _) = RunnerConfig::from_toml_str(&toml, &user_home).unwrap();
    client.register_agents(&cfg.registrations(&user_home)).await.unwrap();
    let worker = client.agents().await.unwrap().into_iter().find(|a| a.name == "web-agent").unwrap().id;

    let mock = Mock::default();
    let app = Router::new().fallback(record).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Env {
        _host: h,
        client,
        worker,
        home: home.path().join("agent-room"),
        user_home,
        repo,
        bare,
        cfg,
        api: ApiBases { github: base.clone(), bitbucket: base },
        mock,
        _dirs: vec![host_dir, home, work],
    }
}

impl Env {
    fn ctx(&self) -> RunContext {
        let mut ctx = RunContext::new(self.home.clone(), Arc::new(RoomRegistry::new("unused")), "http://127.0.0.1:9/mcp".into(), self.cfg.agent[0].clone(), self.worker.clone());
        ctx.user_home = self.user_home.clone();
        ctx.access = self.cfg.access_rules();
        ctx.heartbeat_interval = Duration::from_millis(100);
        ctx.worklog_interval = Duration::from_millis(100);
        ctx.finish_retry = vec![Duration::from_millis(10)];
        ctx
    }

    /// The fake agent plus test-only markers on their own body line: `BIG` writes a ~3 MB file
    /// (left for the runner to commit), `DOTENV` commits a `.env` file, `LOCKINDEX` leaves the
    /// worktree's `index.lock` behind (dated 2020, so it counts as stale) so the runner's commit fails.
    fn ctx_extra(&self) -> RunContext {
        let mut ctx = self.ctx();
        ctx.agent.command_template = Some(format!(
            "sh '{}' {{prompt_file}} && if grep -q '^BIG$' {{prompt_file}}; then seq 1 300000 | sed 's/^/generated line /' > big.txt; fi && if grep -q '^DOTENV$' {{prompt_file}}; then echo API_KEY=abc > .env && git add .env && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -q --no-verify -m 'add env'; fi && if grep -q '^LOCKINDEX$' {{prompt_file}}; then : > \"$(git rev-parse --git-dir)/index.lock\" && touch -t 202001010000 \"$(git rev-parse --git-dir)/index.lock\"; fi",
            fake_agent().display()
        ));
        ctx
    }

    fn cap(&self) -> runner::CapabilityCfg {
        self.cfg.agent[0].capability[0].clone()
    }

    async fn workspace(&self) -> WorkspaceId {
        let snap = self.client.create_workspace(&NewWorkspace { agent_id: self.worker.clone(), capability: CAP.into(), title: "로그인 화면".into(), members: vec![] }).await.unwrap();
        snap.id
    }

    async fn request(&self, ws: &WorkspaceId, body: &str) -> TaskView {
        let item = self.client.workspace_request(ws, body).await.unwrap();
        self.client.task(&item.id).await.unwrap()
    }

    async fn run(&self, ctx: &RunContext, task: &TaskView) -> runner::RunReport {
        match run_workspace_item(&self.cap(), task, &self.client, ctx).await.unwrap() {
            RunOutcome::Finished(r) => r,
            RunOutcome::Skipped { reason } => panic!("skipped: {reason}"),
        }
    }

    fn wt(&self, ws: &WorkspaceId) -> PathBuf {
        self.home.join("workspaces").join(ws.as_str()).join("wt")
    }
}

fn creds() -> Arc<dyn CredsSource> {
    Arc::new(StaticCreds { github: Some(HostCreds::GitHub { token: "tok-123".into() }), bitbucket: None })
}

#[tokio::test]
async fn two_items_build_on_each_other() {
    let e = env().await;
    let ws = e.workspace().await;
    let a = e.request(&ws, "TOUCH a.txt").await;
    let b = e.request(&ws, "TOUCH b.txt").await;
    let ctx = e.ctx();
    let r1 = e.run(&ctx, &a).await;
    assert_eq!(r1.state, TaskState::Done, "{}", r1.result);
    let base = e.client.workspace(&ws).await.unwrap().base_commit.expect("base set");
    assert_eq!(base, git_out(&e.repo, &["rev-parse", "main"]));
    let r2 = e.run(&ctx, &b).await;
    assert_eq!(r2.state, TaskState::Done, "{}", r2.result);

    let branch = format!("agent-room/ws-{ws}");
    let log = git_out(&e.repo, &["log", "--format=%H %P|%s", &format!("{base}..{branch}")]);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    let (second, first) = (lines[0], lines[1]);
    assert!(first.ends_with("|agent-room: TOUCH a.txt"), "{first}");
    assert!(second.ends_with("|agent-room: TOUCH b.txt"), "{second}");
    let first_sha = first.split(' ').next().unwrap();
    let second_parent = second.split(['|', ' ']).nth(1).unwrap();
    assert_eq!(second_parent, first_sha);
    let body = git_out(&e.repo, &["log", "-1", "--format=%b", &branch]);
    assert!(body.contains("건우") && body.contains(b.id.as_str()), "{body}");

    let snap = e.client.workspace(&ws).await.unwrap();
    assert_eq!(snap.base_commit.as_deref(), Some(base.as_str()), "base set once");
    let c = snap.changes.expect("changes reported");
    let files: Vec<&str> = c.files.iter().map(|f| f.path.as_str()).collect();
    assert!(files.contains(&"a.txt") && files.contains(&"b.txt"), "{files:?}");
    assert_eq!(c.after_item, b.id);
    assert_eq!(c.head, git_out(&e.repo, &["rev-parse", &branch]));
    assert!(c.patch_artifact_id.is_some());
    let arts = e.client.task_artifacts(&b.id).await.unwrap();
    assert!(arts.iter().any(|x| x.name == format!("changes-{ws}-{}.patch", b.id)), "{arts:?}");
}

#[tokio::test]
async fn failed_item_resets_to_head() {
    let e = env().await;
    let ws = e.workspace().await;
    let a = e.request(&ws, "TOUCH a.txt").await;
    let c = e.request(&ws, "TOUCH c.txt\nFAIL").await;
    let ctx = e.ctx();
    e.run(&ctx, &a).await;
    let head = e.client.workspace(&ws).await.unwrap().changes.unwrap().head;
    let r = e.run(&ctx, &c).await;
    assert_eq!(r.state, TaskState::Failed);
    assert!(!e.wt(&ws).join("c.txt").exists());
    assert!(e.wt(&ws).join("a.txt").exists());
    assert_eq!(git_out(&e.wt(&ws), &["rev-parse", "HEAD"]), head);
    assert_eq!(e.client.workspace(&ws).await.unwrap().changes.unwrap().head, head);
}

#[tokio::test]
async fn stop_kills_within_one_second() {
    let e = env().await;
    let ws = e.workspace().await;
    let item = e.request(&ws, "TOUCH s.txt\nSLEEP").await;
    let mut ctx = e.ctx();
    ctx.heartbeat_interval = Duration::from_secs(30);
    let wake = Arc::new(tokio::sync::Notify::new());
    ctx.heartbeat_wake = Some(wake.clone());
    let pid_file = e.wt(&ws).join("agent-room-out/sleep.pid");
    let (cap, client, task) = (e.cap(), e.client.clone(), item.clone());
    let run = tokio::spawn(async move { run_workspace_item(&cap, &task, &client, &ctx).await });
    let t0 = Instant::now();
    while !pid_file.exists() || std::fs::read_to_string(&pid_file).unwrap().trim().is_empty() {
        assert!(t0.elapsed() < Duration::from_secs(20), "the item never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_string();
    e.client.workspace_stop(&ws, &item.id).await.unwrap();
    wake.notify_one();
    let notified = Instant::now();
    let out = tokio::time::timeout(Duration::from_secs(1), run).await.expect("run_workspace_item returns within 1 s").unwrap().unwrap();
    assert!(notified.elapsed() < Duration::from_secs(1));
    assert!(matches!(out, RunOutcome::Finished(ref r) if r.state == TaskState::Failed), "{out:?}");
    let alive = Command::new("kill").args(["-0", &pid]).status().unwrap().success();
    assert!(!alive, "sleep child {pid} still running");
    let head = e.client.workspace(&ws).await.unwrap().base_commit.unwrap();
    assert!(!e.wt(&ws).join("s.txt").exists(), "the stopped item's file is undone");
    assert_eq!(git_out(&e.wt(&ws), &["status", "--porcelain"]), "");
    assert_eq!(git_out(&e.wt(&ws), &["rev-parse", "HEAD"]), head);
}

#[tokio::test]
async fn outputs_do_not_carry_over_between_items() {
    let e = env().await;
    let ws = e.workspace().await;
    let first = e.request(&ws, "TOUCH a.txt\nSESSION").await;
    let second = e.request(&ws, "TOUCH b.txt").await;
    let ctx = e.ctx();
    e.run(&ctx, &first).await;
    let names = |arts: Vec<ArtifactInfo>| arts.into_iter().map(|a| a.name).collect::<Vec<_>>();
    assert!(names(e.client.task_artifacts(&first.id).await.unwrap()).contains(&"session.txt".to_string()));
    std::fs::write(e.wt(&ws).join("agent-room-in/old.txt"), "from item 1").unwrap();
    let r = e.run(&ctx, &second).await;
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let got = names(e.client.task_artifacts(&second.id).await.unwrap());
    assert!(got.contains(&"hello.txt".to_string()), "{got:?}");
    assert!(!got.iter().any(|n| n == "session.txt" || n == "mcp-url.txt"), "item 1's outputs re-uploaded: {got:?}");
    assert!(!e.wt(&ws).join("agent-room-in/old.txt").exists());
}

#[tokio::test]
async fn commit_failure_fails_the_item() {
    let e = env().await;
    let ws = e.workspace().await;
    let item = e.request(&ws, "TOUCH d.txt\nLOCKINDEX").await;
    let r = e.run(&e.ctx_extra(), &item).await;
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("커밋하지 못해"), "{}", r.result);
    let snap = e.client.workspace(&ws).await.unwrap();
    assert!(snap.changes.is_none(), "nothing reported for a failed item");
    let task = e.client.task(&item.id).await.unwrap();
    assert_eq!(task.state, TaskState::Failed);
    // The failed item is undone even though its commit left git's `index.lock` behind.
    let wt = e.wt(&ws);
    assert!(!wt.join("d.txt").exists(), "the failed item's file stays");
    assert_eq!(git_out(&wt, &["status", "--porcelain"]), "", "worktree not clean");
    // The next item resets the worktree and runs normally.
    let next = e.request(&ws, "TOUCH e.txt").await;
    let r = e.run(&e.ctx(), &next).await;
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    assert!(wt.join("e.txt").exists());
}

#[tokio::test]
async fn changes_redacted_and_truncated() {
    let e = env().await;
    let ws = e.workspace().await;
    let leak = e.request(&ws, "LEAK").await;
    let big = e.request(&ws, "큰 파일\nBIG").await;
    let ctx = e.ctx_extra();
    assert_eq!(e.run(&ctx, &leak).await.state, TaskState::Done);
    let raw = String::from_utf8(e.client.workspace_raw(&ws).await.unwrap()).unwrap();
    assert!(!raw.contains("ghp_0123456789abcdefghijABCDEFGHIJ012345"), "{raw}");
    let c = e.client.workspace(&ws).await.unwrap().changes.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let p = e.client.download_artifact_into(c.patch_artifact_id.as_ref().unwrap(), dir.path()).await.unwrap();
    let patch = std::fs::read_to_string(p).unwrap();
    assert!(patch.contains("leak.txt") && !patch.contains("ghp_0123456789abcdefghijABCDEFGHIJ012345"), "{patch}");
    assert!(!c.patch_truncated);

    let r = e.run(&ctx, &big).await;
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let c = e.client.workspace(&ws).await.unwrap().changes.unwrap();
    assert!(c.files.iter().any(|f| f.path == "big.txt"), "{:?}", c.files);
    assert!(c.patch_truncated);
    let raw = String::from_utf8(e.client.workspace_raw(&ws).await.unwrap()).unwrap();
    assert!(!raw.contains("ghp_0123456789abcdefghijABCDEFGHIJ012345"));
}

#[tokio::test]
async fn finish_workspace_opens_one_pr() {
    let e = env().await;
    let ws = e.workspace().await;
    let a = e.request(&ws, "TOUCH a.txt").await;
    let ctx = e.ctx();
    e.run(&ctx, &a).await;
    e.client.workspace_finish(&ws).await.unwrap();
    let snap = e.client.workspace(&ws).await.unwrap();
    assert_eq!(snap.state, WorkspaceState::Finishing);
    finish_workspace(&snap, &e.cap(), &e.client, &ctx, creds().as_ref(), &e.api).await.unwrap();
    let after = e.client.workspace(&ws).await.unwrap();
    assert_eq!(after.phase, WorkspacePhase::Finished, "{:?}", after.end_note);
    assert_eq!(after.pr_url.as_deref(), Some("https://github.com/exampleco/web/pull/42"));
    let posts: Vec<_> = e.mock.seen.lock().unwrap().iter().filter(|(m, _)| m == "POST").cloned().collect();
    assert_eq!(posts, vec![("POST".to_string(), "/repos/exampleco/web/pulls".to_string())]);
    let branch = format!("agent-room/ws-{ws}");
    assert!(!e.wt(&ws).exists(), "worktree removed");
    assert!(!git_out(&e.repo, &["branch", "--list", &branch]).is_empty(), "local branch kept");
    assert!(!git_out(&e.bare, &["branch", "--list", &branch]).is_empty(), "branch pushed");
}

#[tokio::test]
async fn finish_workspace_refuses_secret_file() {
    let e = env().await;
    let ws = e.workspace().await;
    let item = e.request(&ws, "설정 추가\nDOTENV").await;
    let ctx = e.ctx_extra();
    let r = e.run(&ctx, &item).await;
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    e.client.workspace_finish(&ws).await.unwrap();
    let snap = e.client.workspace(&ws).await.unwrap();
    finish_workspace(&snap, &e.cap(), &e.client, &ctx, creds().as_ref(), &e.api).await.unwrap();
    let after = e.client.workspace(&ws).await.unwrap();
    assert_eq!(after.state, WorkspaceState::Open);
    assert!(after.pr_url.is_none());
    let note = after.end_note.unwrap_or_default();
    assert!(note.contains(".env"), "{note}");
    assert!(!note.contains(&e.home.display().to_string()), "no absolute path: {note}");
    assert!(e.mock.seen.lock().unwrap().is_empty(), "no API call");
    let branch = format!("agent-room/ws-{ws}");
    assert!(git_out(&e.bare, &["branch", "--list", &branch]).is_empty(), "nothing pushed");
    assert!(e.wt(&ws).exists(), "worktree kept");
}

#[tokio::test]
async fn discard_removes_worktree_and_branch() {
    let e = env().await;
    let ws = e.workspace().await;
    let a = e.request(&ws, "TOUCH a.txt").await;
    e.run(&e.ctx(), &a).await;
    let branch = format!("agent-room/ws-{ws}");
    assert!(e.wt(&ws).exists());
    discard_workspace(&e.home, &e.repo, &ws, false).unwrap();
    assert!(!e.home.join("workspaces").join(ws.as_str()).exists());
    assert!(!git_out(&e.repo, &["branch", "--list", &branch]).is_empty(), "branch kept");
    discard_workspace(&e.home, &e.repo, &ws, true).unwrap();
    assert!(git_out(&e.repo, &["branch", "--list", &branch]).is_empty(), "branch deleted");
    discard_workspace(&e.home, &e.repo, &ws, true).unwrap();
    assert!(discard_workspace(&e.home, &e.repo, &WorkspaceId("../x".into()), true).is_err());
}

/// The worklog of a workspace item reaches every participant's screen: paths in the worktree
/// become worktree-relative, other paths under the owner's home `~/…/<name>` (spec §3.3 rule 9).
#[tokio::test]
async fn worklog_carries_no_absolute_paths() {
    let e = env().await;
    let ws = e.workspace().await;
    let item = e.request(&ws, "TOUCH a.txt").await;
    let mut ctx = e.ctx();
    ctx.agent.runtime = "claude".into();
    let home = e.user_home.display().to_string();
    let extra = format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"Bash","input":{{"command":"cat {home}/notes/private/plan.txt"}}}}]}}}}"#
    );
    ctx.agent.command_template = Some(format!("sh '{}' {{prompt_file}} claude && printf '%s\\n' '{extra}'", fake_agent().display()));
    let r = e.run(&ctx, &item).await;
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let log = e.client.worklog(&item.id).await.unwrap();
    let texts: Vec<&str> = log.iter().map(|w| w.text.as_str()).collect();
    let wt = e.wt(&ws);
    for t in &texts {
        assert!(!t.contains(&wt.display().to_string()) && !t.contains(&home), "{t}\n{texts:#?}");
    }
    assert!(texts.contains(&"agent-room-out/hello.txt"), "{texts:#?}");
    assert!(texts.contains(&"cat ~/…/plan.txt"), "{texts:#?}");
    // The prompt file is in the Agent Room home (under the user's home in real use).
    assert!(texts.contains(&"~/…/prompt.md"), "{texts:#?}");
    assert!(texts.iter().all(|t| !t.contains("/agent-room/")), "{texts:#?}");
}
