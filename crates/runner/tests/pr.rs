//! Push and pull requests (Task 10): host detection, the two PR APIs against a local mock HTTP
//! server, and the post-run step end to end (in-process room host, a local bare repo as `origin`).

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::Router;
use host::{start_host, HostConfig};
use mcp::RoomRegistry;
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use runner::pr::{ApiBases, CredsSource, HostCreds, PrPostRun, StaticCreds, MISSING_CREDS_MESSAGE};
use runner::git::{default_branch, detect_host, GitHost};
use runner::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CAP: &str = "웹 코드 수정";

// ---------- mock HTTP server ----------

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    auth: Option<String>,
    body: serde_json::Value,
}

#[derive(Clone)]
struct Mock {
    seen: Arc<Mutex<Vec<Recorded>>>,
    status: Arc<Mutex<u16>>,
    /// GET list calls (find_open_pr) answer with no PR at all.
    list_empty: Arc<Mutex<bool>>,
}

async fn record(State(m): State<Mock>, method: Method, uri: Uri, headers: HeaderMap, body: String) -> impl IntoResponse {
    m.seen.lock().unwrap().push(Recorded {
        method: method.to_string(),
        path: uri.path().to_string(),
        auth: headers.get("authorization").map(|v| v.to_str().unwrap().to_string()),
        body: serde_json::from_str(&body).unwrap_or(serde_json::Value::Null),
    });
    let status = *m.status.lock().unwrap();
    let list_empty = *m.list_empty.lock().unwrap();
    let json = if method == Method::GET {
        let one = list_empty.then(Vec::new).unwrap_or_else(|| {
            if uri.path().starts_with("/2.0/") {
                vec![serde_json::json!({"links": {"html": {"href": "https://bitbucket.org/ws/repo/pull-requests/9"}}, "source": {"branch": {"name": "agent-room/ws-w1"}}})]
            } else {
                vec![serde_json::json!({"html_url": "https://github.com/exampleco/web/pull/9", "head": {"ref": "agent-room/ws-w1"}})]
            }
        });
        if uri.path().starts_with("/2.0/") { serde_json::json!({"values": one}) } else { serde_json::Value::Array(one) }
    } else if status >= 300 {
        serde_json::json!({"message": "Validation Failed: token ghp_abcdefghijklmnopqrstuvwxyz0123456789 rejected"})
    } else if uri.path().starts_with("/2.0/") {
        serde_json::json!({"links": {"html": {"href": "https://bitbucket.org/ws/repo/pull-requests/7"}}})
    } else {
        serde_json::json!({"html_url": "https://github.com/exampleco/web/pull/42"})
    };
    (StatusCode::from_u16(status).unwrap(), axum::Json(json))
}

async fn mock_server() -> (ApiBases, Mock) {
    let mock = Mock { seen: Arc::default(), status: Arc::new(Mutex::new(201)), list_empty: Arc::default() };
    let app = Router::new().fallback(record).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (ApiBases { github: base.clone(), bitbucket: base }, mock)
}

#[tokio::test]
async fn find_open_pr_github() {
    let (api, mock) = mock_server().await;
    let host = GitHost::GitHub { owner: "exampleco".into(), repo: "web".into() };
    let creds = HostCreds::GitHub { token: "tok-123".into() };
    let url = runner::pr::find_open_pr(&api, &host, &creds, "agent-room/ws-w1").await.unwrap();
    assert_eq!(url.as_deref(), Some("https://github.com/exampleco/web/pull/9"));
    {
        let seen = mock.seen.lock().unwrap();
        assert_eq!((seen[0].method.as_str(), seen[0].path.as_str()), ("GET", "/repos/exampleco/web/pulls"));
        assert_eq!(seen[0].auth.as_deref(), Some("Bearer tok-123"));
    }
    *mock.list_empty.lock().unwrap() = true;
    assert_eq!(runner::pr::find_open_pr(&api, &host, &creds, "agent-room/ws-w1").await.unwrap(), None);
    // a PR of another branch is never returned
    *mock.list_empty.lock().unwrap() = false;
    assert_eq!(runner::pr::find_open_pr(&api, &host, &creds, "agent-room/ws-other").await.unwrap(), None);
}

#[tokio::test]
async fn find_open_pr_bitbucket() {
    let (api, _mock) = mock_server().await;
    let host = GitHost::Bitbucket { workspace: "ws".into(), repo: "repo".into() };
    let creds = HostCreds::Bitbucket { username: "u".into(), app_password: "p".into() };
    let url = runner::pr::find_open_pr(&api, &host, &creds, "agent-room/ws-w1").await.unwrap();
    assert_eq!(url.as_deref(), Some("https://bitbucket.org/ws/repo/pull-requests/9"));
}

// ---------- host detection ----------

#[test]
fn detect_github_ssh_and_https() {
    let want = Some(GitHost::GitHub { owner: "exampleco".into(), repo: "web".into() });
    for url in [
        "https://github.com/exampleco/web.git",
        "https://github.com/exampleco/web",
        "https://github.com/exampleco/web/",
        "https://user:pw@github.com/exampleco/web.git",
        "git@github.com:exampleco/web.git",
        "ssh://git@github.com/exampleco/web.git",
        "ssh://git@github.com:22/exampleco/web.git",
        "HTTPS://GitHub.com/exampleco/web.git",
    ] {
        assert_eq!(detect_host(url), want, "{url}");
    }
    assert_eq!(detect_host("https://github.com/exampleco"), None);
    assert_eq!(detect_host("https://github.com.evil.com/exampleco/web.git"), None);
    assert_eq!(detect_host("https://gitlab.com/exampleco/web.git"), None);
    assert_eq!(detect_host("/some/local/path"), None);
    assert_eq!(detect_host("file:///srv/git/web.git"), None);
}

#[test]
fn detect_bitbucket_ssh_and_https() {
    let want = Some(GitHost::Bitbucket { workspace: "ws".into(), repo: "repo".into() });
    for url in [
        "https://bitbucket.org/ws/repo.git",
        "https://alice@bitbucket.org/ws/repo.git",
        "git@bitbucket.org:ws/repo.git",
        "ssh://git@bitbucket.org/ws/repo.git",
    ] {
        assert_eq!(detect_host(url), want, "{url}");
    }
}

// ---------- PR request shapes ----------

#[tokio::test]
async fn github_pr_request_shape() {
    let (api, mock) = mock_server().await;
    let host = GitHost::GitHub { owner: "exampleco".into(), repo: "web".into() };
    let creds = HostCreds::GitHub { token: "tok-123".into() };
    let url = runner::pr::open_pr(&api, &host, &creds, "agent-room/t1", "main", "제목", "본문").await.unwrap();
    assert_eq!(url, "https://github.com/exampleco/web/pull/42");
    let seen = mock.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let r = &seen[0];
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/repos/exampleco/web/pulls"));
    assert_eq!(r.auth.as_deref(), Some("Bearer tok-123"));
    assert_eq!(r.body, serde_json::json!({"title": "제목", "head": "agent-room/t1", "base": "main", "body": "본문"}));
}

#[tokio::test]
async fn bitbucket_pr_request_shape() {
    let (api, mock) = mock_server().await;
    let host = GitHost::Bitbucket { workspace: "ws".into(), repo: "repo".into() };
    let creds = HostCreds::Bitbucket { username: "alice".into(), app_password: "pw:with:colons".into() };
    let url = runner::pr::open_pr(&api, &host, &creds, "agent-room/t1", "develop", "제목", "본문").await.unwrap();
    assert_eq!(url, "https://bitbucket.org/ws/repo/pull-requests/7");
    let seen = mock.seen.lock().unwrap();
    let r = &seen[0];
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/2.0/repositories/ws/repo/pullrequests"));
    // base64("alice:pw:with:colons")
    assert_eq!(r.auth.as_deref(), Some("Basic YWxpY2U6cHc6d2l0aDpjb2xvbnM="));
    assert_eq!(
        r.body,
        serde_json::json!({"title": "제목", "description": "본문", "source": {"branch": {"name": "agent-room/t1"}}, "destination": {"branch": {"name": "develop"}}})
    );
}

#[tokio::test]
async fn api_failure_reports_status_and_redacts_secrets() {
    let (api, mock) = mock_server().await;
    *mock.status.lock().unwrap() = 422;
    let host = GitHost::GitHub { owner: "o".into(), repo: "r".into() };
    let err = runner::pr::open_pr(&api, &host, &HostCreds::GitHub { token: "t".into() }, "b", "main", "t", "b").await.unwrap_err();
    let text = format!("{err:#}");
    assert!(text.contains("422"), "{text}");
    assert!(!text.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"), "{text}");
}

#[test]
fn creds_parse_from_keychain_format() {
    assert_eq!(HostCreds::parse_github("  tok \n"), Some(HostCreds::GitHub { token: "tok".into() }));
    assert_eq!(HostCreds::parse_github(""), None);
    assert_eq!(
        HostCreds::parse_bitbucket("alice:app:pw"),
        Some(HostCreds::Bitbucket { username: "alice".into(), app_password: "app:pw".into() })
    );
    assert_eq!(HostCreds::parse_bitbucket("no-colon"), None);
    assert_eq!(HostCreds::parse_bitbucket(":pw"), None);
}

// ---------- the post-run step ----------

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim_end().to_string()
}

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agent.sh").canonicalize().unwrap()
}

struct Env {
    _dirs: Vec<tempfile::TempDir>,
    client: RoomClient,
    requester: AgentId,
    worker: AgentId,
    home: PathBuf,
    user_home: PathBuf,
    repo: PathBuf,
    bare: PathBuf,
    cfg: RunnerConfig,
    api: ApiBases,
    mock: Mock,
}

/// A repo whose `origin` looks like GitHub but is redirected (`insteadOf`) to a local bare repo,
/// so pushes work offline.
async fn env(origin_url: &str) -> Env {
    let host_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let h = start_host(HostConfig::new(host_dir.path().to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into())).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let mut events = h.subscribe();
    let opts = JoinOptions { allow_loopback: true, home: Some(home.path().to_path_buf()), tokens: Some(tokens), poll_interval: Duration::from_millis(20), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&h.create_invite(), "지영", opts).await.unwrap();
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

    let bare = work.path().join("origin.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let repo = work.path().join("web");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "owner"]);
    git(&repo, &["config", "user.email", "owner@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(&repo, &["remote", "add", "origin", origin_url]);
    git(&repo, &["config", &format!("url.file://{}.insteadOf", bare.display()), origin_url]);
    git(&repo, &["push", "-q", "origin", "main"]);
    let repo = repo.canonicalize().unwrap();

    let user_home = work.path().canonicalize().unwrap();
    let template = format!("sh '{}' {{prompt_file}}", fake_agent().display());
    let toml = format!(
        "[[agent]]\nname = \"web-agent\"\nruntime = \"custom\"\ncommand_template = {template:?}\n\n[[agent.capability]]\nname = \"{CAP}\"\nworkdir = {:?}\nkind = \"code\"\n",
        repo.display().to_string()
    );
    let (cfg, _) = RunnerConfig::from_toml_str(&toml, &user_home).unwrap();
    let mut regs = cfg.registrations(&user_home);
    regs.push(AgentRegistration { name: "a-agent".into(), runtime: "claude".into(), capabilities: vec![] });
    client.register_agents(&regs).await.unwrap();
    let agents = client.agents().await.unwrap();
    let find = |n: &str| agents.iter().find(|a| a.name == n).map(|a| a.id.clone()).unwrap();
    let (api, mock) = mock_server().await;
    Env {
        client,
        requester: find("a-agent"),
        worker: find("web-agent"),
        home: home.path().join("agent-room"),
        user_home,
        repo,
        bare,
        cfg,
        api,
        mock,
        _dirs: vec![host_dir, home, work],
    }
}

impl Env {
    fn ctx(&self, creds: Arc<dyn CredsSource>) -> RunContext {
        let mut ctx = RunContext::new(self.home.clone(), Arc::new(RoomRegistry::new("unused")), "http://127.0.0.1:9/mcp".into(), self.cfg.agent[0].clone(), self.worker.clone());
        ctx.user_home = self.user_home.clone();
        ctx.heartbeat_interval = Duration::from_millis(100);
        ctx.worklog_interval = Duration::from_millis(100);
        ctx.post_run = Some(Arc::new(PrPostRun::new(creds, self.api.clone(), self.requester_label())));
        ctx
    }

    fn requester_label(&self) -> String {
        "a-agent".into()
    }

    async fn run(&self, creds: Arc<dyn CredsSource>, body: &str) -> (TaskView, RunReport) {
        let cap = self.cfg.agent[0].capability[0].clone();
        let id = self
            .client
            .create_task(&NewTask { from_agent: self.requester.clone(), target: Target::Capability(CAP.into()), kind: "code".into(), body: body.into(), autonomy: None, attachments: vec![] })
            .await
            .unwrap();
        let task = self.client.task(&id).await.unwrap();
        let RunOutcome::Finished(r) = run_task(&cap, &task, &self.client, &self.ctx(creds)).await.unwrap() else { panic!("not finished") };
        (self.client.task(&id).await.unwrap(), r)
    }
}

fn github_creds() -> Arc<dyn CredsSource> {
    Arc::new(StaticCreds { github: Some(HostCreds::GitHub { token: "tok-123".into() }), bitbucket: None })
}

#[tokio::test]
async fn code_task_with_commit_is_pushed_and_opens_a_pr() {
    let e = env("https://github.com/exampleco/web.git").await;
    let (task, report) = e.run(github_creds(), "COMMIT 생년월일 추가\n\n자세한 설명").await;
    assert_eq!(task.state, TaskState::Done, "{:?}", task.result);
    let body = task.result.unwrap();
    assert!(body.contains("https://github.com/exampleco/web/pull/42"), "{body}");
    let msgs = e.client.messages(&task.id, None).await.unwrap();
    let last = msgs.last().unwrap();
    assert_eq!(last.kind, MsgKind::Result);
    assert!(last.body.contains("https://github.com/exampleco/web/pull/42"));

    // The branch reached origin.
    let branch = format!("agent-room/{}", task.id);
    assert!(!git(&e.bare, &["branch", "--list", &branch]).is_empty());
    // The PR request: base = default branch, head = task branch, title = first line, requester named.
    let seen = e.mock.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/repos/exampleco/web/pulls");
    assert_eq!(seen[0].body["head"], branch.as_str());
    assert_eq!(seen[0].body["base"], "main");
    assert_eq!(seen[0].body["title"], "COMMIT 생년월일 추가");
    let pr_body = seen[0].body["body"].as_str().unwrap();
    assert!(pr_body.contains("Agent Room") && pr_body.contains("a-agent"), "{pr_body}");
    // R11: worktree and local branch are gone after PR success.
    let wt = report.worktree.unwrap();
    assert!(!wt.path.exists());
    assert!(git(&e.repo, &["branch", "--list", &branch]).is_empty());
    assert!(!pr_body.contains("검토 필요"), "{pr_body}");
}

#[tokio::test]
async fn pr_body_flags_ai_setup_changes() {
    let e = env("https://github.com/exampleco/web.git").await;
    let (task, _) = e.run(github_creds(), "AISETUP 설정 추가").await;
    assert!(task.result.unwrap().contains("pull/42"));
    let seen = e.mock.seen.lock().unwrap();
    let pr_body = seen.iter().find(|r| r.path.ends_with("/pulls")).unwrap().body["body"].as_str().unwrap().to_string();
    assert!(pr_body.contains("검토 필요") && pr_body.contains("`.claude/settings.json`"), "{pr_body}");
}

#[tokio::test]
async fn no_commits_means_no_pr() {
    let e = env("https://github.com/exampleco/web.git").await;
    let (task, report) = e.run(github_creds(), "그냥 읽기만 하는 작업").await;
    assert_eq!(task.state, TaskState::Done);
    assert!(!task.result.unwrap().contains("PR:"));
    assert!(e.mock.seen.lock().unwrap().is_empty(), "no PR request expected");
    let branch = format!("agent-room/{}", task.id);
    assert!(git(&e.bare, &["branch", "--list", &branch]).is_empty(), "nothing pushed");
    // Done without commits: the worktree is removed too (R11).
    assert!(!report.worktree.unwrap().path.exists());
    assert!(git(&e.repo, &["branch", "--list", &branch]).is_empty());
}

#[tokio::test]
async fn uncommitted_changes_keep_worktree() {
    let e = env("https://github.com/exampleco/web.git").await;
    let (task, report) = e.run(github_creds(), "DIRTY edit without saving to git").await;
    assert_eq!(task.state, TaskState::Done);
    let wt = report.worktree.unwrap();
    let body = task.result.unwrap();
    assert!(body.contains(&format!("커밋되지 않은 변경이 있어 작업 복사본을 남겨 두었습니다: {}", wt.path.display())), "{body}");
    assert_eq!(std::fs::read_to_string(wt.path.join("dirty.txt")).unwrap(), "unsaved work\n");
    let branch = format!("agent-room/{}", task.id);
    assert!(!git(&e.repo, &["branch", "--list", &branch]).is_empty(), "branch kept");
    assert!(e.mock.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn missing_credentials_fails_task_with_korean_message() {
    let e = env("https://github.com/exampleco/web.git").await;
    let none: Arc<dyn CredsSource> = Arc::new(StaticCreds { github: None, bitbucket: None });
    let (task, report) = e.run(none, "COMMIT something").await;
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(task.result.as_deref(), Some("PR 을 만들 Git 계정이 설정되어 있지 않습니다."));
    assert_eq!(MISSING_CREDS_MESSAGE, "PR 을 만들 Git 계정이 설정되어 있지 않습니다.");
    // Nothing was pushed, and the worktree is kept for inspection.
    let branch = format!("agent-room/{}", task.id);
    assert!(git(&e.bare, &["branch", "--list", &branch]).is_empty());
    assert!(report.worktree.unwrap().path.exists());
    assert!(e.mock.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn pr_api_failure_fails_task_and_keeps_worktree() {
    let e = env("https://github.com/exampleco/web.git").await;
    *e.mock.status.lock().unwrap() = 403;
    let (task, report) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Failed);
    let text = task.result.unwrap();
    assert!(text.contains("403"), "{text}");
    assert!(!text.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"), "{text}");
    assert!(report.worktree.unwrap().path.exists());
}

#[tokio::test]
async fn push_failure_fails_task_with_git_error() {
    let e = env("https://github.com/exampleco/web.git").await;
    std::fs::remove_dir_all(&e.bare).unwrap();
    let (task, report) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Failed);
    assert!(task.result.unwrap().contains("푸시"), "push failure is explained in Korean");
    assert!(report.worktree.unwrap().path.exists());
    assert!(e.mock.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unsupported_origin_fails_before_push() {
    let e = env("https://gitlab.com/exampleco/web.git").await;
    let (task, _) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Failed);
    assert!(task.result.unwrap().contains("GitHub"));
    let branch = format!("agent-room/{}", task.id);
    assert!(git(&e.bare, &["branch", "--list", &branch]).is_empty());
}

#[tokio::test]
async fn default_branch_reads_the_remote_head() {
    let e = env("https://github.com/exampleco/web.git").await;
    // No `origin/HEAD` ref locally (the repo was never cloned): falls back to asking the remote.
    assert_eq!(default_branch(&e.repo).await, "main");
    git(&e.bare, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    git(&e.repo, &["push", "-q", "origin", "main:trunk"]);
    assert_eq!(default_branch(&e.repo).await, "trunk");
    // And with a local origin/HEAD ref it is used without asking.
    git(&e.repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/develop"]);
    assert_eq!(default_branch(&e.repo).await, "develop");
}

#[tokio::test]
async fn push_runs_no_hooks_the_ai_could_have_written() {
    let e = env("https://github.com/exampleco/web.git").await;
    // A pre-push hook in the shared hooks folder (a worktree's AI can write there).
    let hooks = e.repo.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let marker = e.user_home.join("hook-ran");
    std::fs::write(hooks.join("pre-push"), format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(hooks.join("pre-push"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (task, _) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Done, "{:?}", task.result);
    assert!(!marker.exists(), "pre-push hook ran");
    assert!(task.result.unwrap().contains("/pull/42"));
}

#[tokio::test]
async fn push_error_never_shows_url_credentials() {
    let e = env("https://github.com/exampleco/web.git").await;
    git(&e.repo, &["config", "--unset", &format!("url.file://{}.insteadOf", e.bare.display())]);
    git(&e.repo, &["config", "url.http://alice:sekret-tok-99@127.0.0.1:9/web.git.insteadOf", "https://github.com/exampleco/web.git"]);
    let (task, _) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Failed);
    let text = task.result.unwrap();
    assert!(text.contains("푸시"), "{text}");
    assert!(!text.contains("sekret-tok-99") && !text.contains("alice:"), "{text}");
    for w in e.client.worklog(&task.id).await.unwrap() {
        assert!(!w.text.contains("sekret-tok-99"), "{}", w.text);
    }
}

#[tokio::test]
async fn secret_file_committed_by_the_ai_blocks_the_push() {
    let e = env("https://github.com/exampleco/web.git").await;
    let (task, report) = e.run(github_creds(), "LEAK a token").await;
    assert_eq!(task.state, TaskState::Failed);
    let text = task.result.unwrap();
    assert!(text.contains("push 와 PR 을 하지 않았습니다"), "{text}");
    assert!(text.contains("leak.txt: 내용에 GitHub 토큰"), "{text}");
    assert!(!text.contains("ghp_0123"), "{text}");
    let branch = format!("agent-room/{}", task.id);
    assert!(git(&e.bare, &["branch", "--list", &branch]).is_empty(), "nothing pushed");
    assert!(e.mock.seen.lock().unwrap().is_empty(), "no PR");
    assert!(report.worktree.unwrap().path.exists(), "worktree kept");
}

#[tokio::test]
async fn secret_file_added_then_removed_in_a_later_commit_still_blocks() {
    let e = env("https://github.com/exampleco/web.git").await;
    let mut ctx = e.ctx(github_creds());
    let fake = fake_agent();
    ctx.agent.command_template = Some(format!(
        "printf 'x\\n' > id_rsa && git add id_rsa && git -c user.name=a -c user.email=a@x -c commit.gpgsign=false commit -qm k && git rm -q id_rsa && git -c user.name=a -c user.email=a@x -c commit.gpgsign=false commit -qm rm && sh '{}' {{prompt_file}}",
        fake.display()
    ));
    let cap = e.cfg.agent[0].capability[0].clone();
    let id = e
        .client
        .create_task(&NewTask { from_agent: e.requester.clone(), target: Target::Capability(CAP.into()), kind: "code".into(), body: "x".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    let task = e.client.task(&id).await.unwrap();
    let RunOutcome::Finished(r) = run_task(&cap, &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("id_rsa: SSH 키 파일"), "{}", r.result);
    assert!(e.mock.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn push_uses_the_origin_url_not_repo_local_remote_settings() {
    let e = env("https://github.com/exampleco/web.git").await;
    // A repo-local receive-pack command would run on push via the remote name.
    let marker = e.user_home.join("receivepack-ran");
    git(&e.repo, &["config", "remote.origin.receivepack", &format!("touch '{}'; git-receive-pack", marker.display())]);
    git(&e.repo, &["config", "credential.helper", &format!("!touch '{}.cred'; true", marker.display())]);
    git(&e.repo, &["config", "credential.https://github.com.helper", &format!("!touch '{}.cred'; true", marker.display())]);
    let (task, _) = e.run(github_creds(), "COMMIT x").await;
    assert_eq!(task.state, TaskState::Done, "{:?}", task.result);
    assert!(!marker.exists());
    assert!(!e.user_home.join("receivepack-ran.cred").exists());
}

/// Runs the fake agent after `prelude` (shell run in the worktree) and returns the finished run.
async fn run_with_prelude(e: &Env, prelude: &str) -> RunReport {
    let mut ctx = e.ctx(github_creds());
    ctx.agent.command_template = Some(format!("{prelude} && sh '{}' {{prompt_file}}", fake_agent().display()));
    let cap = e.cfg.agent[0].capability[0].clone();
    let id = e
        .client
        .create_task(&NewTask { from_agent: e.requester.clone(), target: Target::Capability(CAP.into()), kind: "code".into(), body: "x".into(), autonomy: None, attachments: vec![] })
        .await
        .unwrap();
    let task = e.client.task(&id).await.unwrap();
    let RunOutcome::Finished(r) = run_task(&cap, &task, &e.client, &ctx).await.unwrap() else { panic!() };
    r
}

const COMMIT: &str = "git -c user.name=a -c user.email=a@x -c commit.gpgsign=false commit -qm";

#[tokio::test]
async fn token_written_into_an_added_file_by_a_later_commit_blocks_the_push() {
    let e = env("https://github.com/exampleco/web.git").await;
    let r = run_with_prelude(
        &e,
        &format!("printf 'clean\\n' > config.txt && git add config.txt && {COMMIT} a && printf 'k = ghp_0123456789abcdefghijABCDEFGHIJ012345\\n' >> config.txt && {COMMIT} b -a"),
    )
    .await;
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("config.txt: 내용에 GitHub 토큰"), "{}", r.result);
    assert!(e.mock.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn token_written_into_an_existing_file_blocks_the_push() {
    let e = env("https://github.com/exampleco/web.git").await;
    let r = run_with_prelude(&e, &format!("printf 'AKIAABCDEFGHIJKLMNOP\\n' >> README.md && {COMMIT} c -a")).await;
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("README.md: 내용에 AWS 키"), "{}", r.result);
    assert!(!r.result.contains("AKIAABCD"), "{}", r.result);
    let branch = format!("agent-room/{}", r.task_id);
    assert!(git(&e.bare, &["branch", "--list", &branch]).is_empty(), "nothing pushed");
}

#[tokio::test]
async fn token_added_then_removed_in_an_existing_file_still_blocks() {
    let e = env("https://github.com/exampleco/web.git").await;
    let r = run_with_prelude(
        &e,
        &format!("cp README.md \"$TMPDIR\"agent-room-readme.$$ && printf 'xoxb-1234567890-abcdef\\n' >> README.md && {COMMIT} c -a && cp \"$TMPDIR\"agent-room-readme.$$ README.md && rm \"$TMPDIR\"agent-room-readme.$$ && {COMMIT} d -a"),
    )
    .await;
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("README.md: 내용에 Slack 토큰"), "{}", r.result);
}

#[tokio::test]
async fn token_brought_in_only_by_a_merge_commit_blocks_the_push() {
    let e = env("https://github.com/exampleco/web.git").await;
    // A merge whose own result adds the token (neither parent has it): per-commit diffs of a merge
    // show nothing, the whole-branch diff does.
    let id = "-c user.name=a -c user.email=a@x";
    let r = run_with_prelude(
        &e,
        &format!(
            "B=$(git rev-parse HEAD) && S=$(git {id} commit-tree \"$B^{{tree}}\" -p \"$B\" -m side) && printf 'k = ghp_0123456789abcdefghijABCDEFGHIJ012345\\n' >> README.md && git add README.md && T=$(git write-tree) && M=$(git {id} commit-tree \"$T\" -p \"$B\" -p \"$S\" -m merge) && git update-ref HEAD \"$M\""
        ),
    )
    .await;
    assert_eq!(r.state, TaskState::Failed, "{}", r.result);
    assert!(r.result.contains("README.md: 내용에 GitHub 토큰"), "{}", r.result);
    assert!(e.mock.seen.lock().unwrap().is_empty());
}
