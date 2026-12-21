//! Runner execution end to end: in-process host, one member, temp git repos, temp homes and the
//! deterministic `scripts/fake-agent.sh`. Never touches the real `~/.agent-room` or real AIs.

// `sh` fake agents, unix paths and AI runs, which Windows refuses (fail closed).
#![cfg(unix)]

use host::{start_host, HostConfig, HostHandle, ManualClock, LEASE_MS};
use mcp::RoomRegistry;
use member::{JoinOptions, MemoryTokenStore, RoomClient, TokenStore};
use proto::*;
use runner::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

const CAP: &str = "웹 코드 수정";

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agent.sh").canonicalize().unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// A repo with one commit, an origin remote and the given user identity.
fn make_repo(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "owner"]);
    git(dir, &["config", "user.email", "owner@example.com"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(dir, &["add", "README.md"]);
    git(dir, &["commit", "-q", "-m", "init"]);
    git(dir, &["remote", "add", "origin", "https://github.com/exampleco/web.git"]);
    dir.canonicalize().unwrap()
}

struct Env {
    _dirs: Vec<tempfile::TempDir>,
    host: HostHandle,
    client: RoomClient,
    requester: AgentId,
    worker: AgentId,
    home: PathBuf,
    user_home: PathBuf,
    repo: PathBuf,
    lend_dir: PathBuf,
    cfg: RunnerConfig,
}

fn config_toml(runtime: &str, template: &str, repo: &Path, lend_dir: &Path, allow: &[&str]) -> String {
    let allow = allow.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>().join(", ");
    format!(
        r#"
[access]
allow = [{allow}]

[[agent]]
name = "web-agent"
runtime = "{runtime}"
command_template = {template:?}

[[agent.capability]]
name = "{CAP}"
workdir = {repo:?}
kind = "code"

[[agent.capability]]
name = "이미지 생성"
workdir = {lend:?}
kind = "lending"
daily_limit = 1
"#,
        repo = repo.display().to_string(),
        lend = lend_dir.display().to_string(),
    )
}

async fn env_with(runtime: &str, allow: &[&str]) -> Env {
    env_full(runtime, allow, None).await
}

async fn env_full(runtime: &str, allow: &[&str], clock: Option<Arc<ManualClock>>) -> Env {
    env_at(runtime, allow, clock, "web").await
}

/// [`env_full`] with the code repo at `<user home>/<repo_rel>` (e.g. `Documents/web`).
async fn env_at(runtime: &str, allow: &[&str], clock: Option<Arc<ManualClock>>, repo_rel: &str) -> Env {
    let host_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let mut hc = HostConfig::new(host_dir.path().to_path_buf(), "127.0.0.1:0".parse().unwrap(), "테스트방".into());
    if let Some(c) = clock {
        hc.clock = c;
    }
    let h = start_host(hc).await.unwrap();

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

    let repo = make_repo(&work.path().join(repo_rel));
    let lend_dir = work.path().join("lend");
    let user_home = work.path().canonicalize().unwrap();
    let mut template = format!("sh '{}' {{prompt_file}}", fake_agent().display());
    if runtime == "claude" {
        template.push_str(" claude");
    }
    let (cfg, warnings) = RunnerConfig::from_toml_str(&config_toml(runtime, &template, &repo, &lend_dir, allow), &user_home).unwrap();
    let mut regs = cfg.registrations(&user_home);
    regs.push(AgentRegistration { name: "a-agent".into(), runtime: "claude".into(), capabilities: vec![] });
    client.register_agents(&regs).await.unwrap();
    let agents = client.agents().await.unwrap();
    let find = |n: &str| agents.iter().find(|a| a.name == n).map(|a| a.id.clone());
    let worker = find("web-agent").unwrap_or_else(|| panic!("web-agent not registered; warnings: {warnings:?}"));
    let requester = find("a-agent").unwrap();
    let agent_home = home.path().join("agent-room");
    Env { _dirs: vec![host_dir, home, work], host: h, client, requester, worker, home: agent_home, user_home, repo, lend_dir, cfg }
}

async fn env(runtime: &str) -> Env {
    env_with(runtime, &[]).await
}

impl Env {
    fn ctx(&self) -> RunContext {
        let mut ctx = RunContext::new(
            self.home.clone(),
            Arc::new(RoomRegistry::new("unused-user-token")),
            "http://127.0.0.1:9/mcp".into(),
            self.cfg.agent[0].clone(),
            self.worker.clone(),
        );
        ctx.user_home = self.user_home.clone();
        ctx.access = self.cfg.access_rules();
        ctx.heartbeat_interval = Duration::from_millis(100);
        ctx.worklog_interval = Duration::from_millis(100);
        ctx
    }

    fn cap(&self, name: &str) -> CapabilityCfg {
        self.cfg.agent[0].capability.iter().find(|c| c.name == name).unwrap().clone()
    }

    async fn task(&self, cap: &str, body: &str) -> TaskView {
        let id = self
            .client
            .create_task(&NewTask { from_agent: self.requester.clone(), target: Target::Capability(cap.into()), kind: "code".into(), body: body.into(), autonomy: None, attachments: vec![] })
            .await
            .unwrap();
        self.client.task(&id).await.unwrap()
    }

    async fn run(&self, cap: &str, body: &str) -> (TaskView, RunReport) {
        let task = self.task(cap, body).await;
        let out = run_task(&self.cap(cap), &task, &self.client, &self.ctx()).await.unwrap();
        let RunOutcome::Finished(report) = out else { panic!("expected a finished run, got {out:?}") };
        (self.client.task(&task.id).await.unwrap(), report)
    }
}

fn first_line(task: &TaskView, cap: &CapabilityCfg, workdir: &Path) -> String {
    build_prompt(task, cap.autonomy, workdir, cap.kind == CapabilityKind::Lending).lines().next().unwrap().to_string()
}

#[tokio::test]
async fn success_posts_result_and_artifact() {
    let e = env("custom").await;
    let (task, report) = e.run(CAP, "add birthYear to User").await;
    assert_eq!(task.state, TaskState::Done);
    assert_eq!(report.state, TaskState::Done);
    let wt = report.worktree.clone().expect("code task has a worktree");
    let expected = first_line(&task, &e.cap(CAP), &wt.path);
    assert_eq!(task.result.as_deref(), Some(expected.as_str()));
    let msgs = e.client.messages(&task.id, None).await.unwrap();
    let last = msgs.last().unwrap();
    assert_eq!(last.kind, MsgKind::Result);
    assert_eq!(last.body, expected);

    assert_eq!(report.artifacts.len(), 1);
    let dest = e.home.join("downloaded.txt");
    e.client.download_artifact(&report.artifacts[0], &dest).await.unwrap();
    assert_eq!(std::fs::read_to_string(dest).unwrap(), "hello from fake agent\n");
    // The output folder is never committed and is not left as an untracked file either.
    assert_eq!(git(&wt.path, &["status", "--porcelain"]), "");
    let _ = &e.host;
}

#[tokio::test]
async fn failure_posts_failure_message() {
    let e = env("custom").await;
    let (task, report) = e.run(CAP, "please FAIL now").await;
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(report.state, TaskState::Failed);
    let msgs = e.client.messages(&task.id, None).await.unwrap();
    let last = msgs.last().unwrap();
    assert_eq!(last.kind, MsgKind::Failure);
    assert!(last.body.contains("종료 코드 1"), "{}", last.body);
    assert!(last.body.contains("fake agent failed on purpose"), "{}", last.body);
}

#[tokio::test]
async fn spawn_failure_and_missing_repo_are_posted_as_failures() {
    let e = env("custom").await;
    // The command does not exist: the shell exits 127 and the task still finishes as Failed.
    let mut ctx = e.ctx();
    ctx.agent.command_template = Some("/nonexistent/agent-binary {prompt_file}".into());
    let task = e.task(CAP, "anything").await;
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed);
    assert_eq!(e.client.task(&task.id).await.unwrap().state, TaskState::Failed);

    // A code capability whose folder is no longer a git repository fails visibly after claim.
    let mut cap = e.cap(CAP);
    let plain = e.user_home.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    cap.workdir = plain;
    let task = e.task(CAP, "anything").await;
    let RunOutcome::Finished(r) = run_task(&cap, &task, &e.client, &e.ctx()).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed);
    let msgs = e.client.messages(&task.id, None).await.unwrap();
    assert!(msgs.last().unwrap().body.contains("작업 복사본"), "{}", msgs.last().unwrap().body);
}

#[tokio::test]
async fn worktree_isolated_from_owner_checkout() {
    let e = env("custom").await;
    std::fs::write(e.repo.join("README.md"), "owner is editing\n").unwrap();
    let head_before = git(&e.repo, &["rev-parse", "HEAD"]);
    let status_before = git(&e.repo, &["status", "--porcelain"]);

    let (task, report) = e.run(CAP, "COMMIT a change").await;
    assert_eq!(task.state, TaskState::Done);

    assert_eq!(std::fs::read_to_string(e.repo.join("README.md")).unwrap(), "owner is editing\n");
    assert_eq!(git(&e.repo, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(git(&e.repo, &["status", "--porcelain"]), status_before);
    assert!(!e.repo.join("fake-change.txt").exists());

    let wt = report.worktree.expect("worktree");
    assert_eq!(wt.path, e.home.join("worktrees").join(task.id.as_str()));
    assert_eq!(wt.branch, format!("agent-room/{}", task.id));
    assert_eq!(wt.base, head_before.trim());
    assert!(wt.path.join("fake-change.txt").exists(), "worktree kept after the run (Task 10 removes it)");
    assert_eq!(git(&wt.path, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), wt.branch);
    assert_eq!(git(&e.repo, &["log", "--oneline", &format!("{}..{}", wt.base, wt.branch)]).lines().count(), 1);
}

#[test]
fn claude_stream_json_maps_to_worklog() {
    let lines = include_str!("fixtures/claude-stream.jsonl").lines().collect::<Vec<_>>();
    let entries: Vec<WorklogEntry> = lines.iter().filter_map(|l| parse_events("claude", l)).collect();
    let kinds: Vec<WorklogKind> = entries.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec![WorklogKind::Read, WorklogKind::Edit, WorklogKind::Command, WorklogKind::Usage]);
    assert!(entries[0].text.ends_with("src/user.ts"));
    assert!(entries[1].text.ends_with("src/user.ts"));
    assert_eq!(entries[2].text, "npm test -- user.test.ts");
    assert!(entries[3].text.contains("182"), "{}", entries[3].text);
    assert_eq!(final_message("claude", &lines).as_deref(), Some("User 타입에 birthYear 를 추가하고 커밋했습니다."));
    assert_eq!(parse_events("claude", "not json"), None);
}

#[test]
fn codex_json_maps_to_worklog() {
    let lines = include_str!("fixtures/codex-exec.jsonl").lines().collect::<Vec<_>>();
    let entries: Vec<WorklogEntry> = lines.iter().filter_map(|l| parse_events("codex", l)).collect();
    let kinds: Vec<WorklogKind> = entries.iter().map(|e| e.kind).collect();
    // `item.started` is skipped so a command is logged once.
    assert_eq!(kinds, vec![WorklogKind::Command, WorklogKind::Edit, WorklogKind::Command, WorklogKind::Usage]);
    assert_eq!(entries[0].text, "bash -lc 'sed -n 1,40p src/user.ts'");
    assert!(entries[1].text.ends_with("src/user.ts"));
    assert!(entries[3].text.contains("24763") && entries[3].text.contains("122"), "{}", entries[3].text);
    assert_eq!(final_message("codex", &lines).as_deref(), Some("User 타입에 birthYear 를 추가했습니다."));
    // Custom runtimes: the last non-empty stdout line.
    assert_eq!(final_message("custom", &["a", "b", "  "]).as_deref(), Some("b"));
}

#[test]
fn redact_masks_secret_shapes() {
    let cases = [
        "key sk-ant-api03-AbCdEfGhIjKlMnOpQrStUvWx done",
        "token ghp_0123456789abcdefghijABCDEFGHIJ012345 done",
        "slack xoxb-1234567890-0987654321-AbCdEfGhIjKl done",
        "aws AKIAIOSFODNN7EXAMPLE done",
        "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig done",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY----- done",
    ];
    for c in cases {
        let r = redact(c);
        assert!(r.contains("[가림]"), "not masked: {c:?} -> {r:?}");
        assert!(r.ends_with("done"), "{r:?}");
        for secret in ["AbCdEfGh", "0123456789abcdef", "1234567890-0987", "IOSFODNN7", "eyJhbGci", "b3BlbnNzaC1r"] {
            assert!(!r.contains(secret), "{secret} survived in {r:?}");
        }
    }
    assert_eq!(redact("평범한 문장 sk- 짧음"), "평범한 문장 sk- 짧음");
}

fn changes_entries(log: &[WorklogEntry]) -> Vec<&WorklogEntry> {
    log.iter().filter(|w| w.kind == WorklogKind::Changes).collect()
}

/// The artifact id named in a `changes` entry ("결과물 <id>").
fn patch_id(text: &str) -> ArtifactId {
    let rest = text.split("결과물 ").nth(1).unwrap_or_else(|| panic!("no artifact id in {text}"));
    ArtifactId(rest.split(|c: char| c == '.' || c.is_whitespace()).next().unwrap().to_string())
}

async fn download_text(e: &Env, id: &ArtifactId) -> String {
    let dest = e.user_home.join(format!("{}.patch", id.as_str()));
    e.client.download_artifact(id, &dest).await.unwrap();
    std::fs::read_to_string(dest).unwrap()
}

#[tokio::test]
async fn worklog_has_changes_entry_and_patch_after_commit() {
    let e = env("claude").await;
    let (task, report) = e.run(CAP, "COMMIT please").await;
    assert_eq!(task.state, TaskState::Done);
    let log = e.client.worklog(&task.id).await.unwrap();
    assert!(log.iter().any(|w| w.kind == WorklogKind::Edit && w.text.ends_with("fake-change.txt")), "{log:?}");
    let changes = changes_entries(&log);
    assert_eq!(changes.len(), 1, "{log:?}");
    let text = &changes[0].text;
    assert!(text.starts_with("변경 내용: 파일 1개, +1 −0, 커밋 1개"), "{text}");
    assert!(text.contains("- 추가 fake-change.txt (+1 −0)"), "{text}");
    assert!(text.contains("fake: add fake-change.txt"), "{text}");
    assert!(!log.iter().any(|w| w.kind == WorklogKind::Note), "no extra note: {log:?}");
    // The full diff is an artifact of the task, named in the entry.
    let id = patch_id(text);
    assert!(report.artifacts.contains(&id), "{:?}", report.artifacts);
    let patch = download_text(&e, &id).await;
    assert!(patch.contains("+++ b/fake-change.txt") && patch.contains("+fake change"), "{patch}");
    // Claude runtime: the final result comes from the stream-json `result` event.
    let wt = e.home.join("worktrees").join(task.id.as_str());
    assert_eq!(task.result.as_deref(), Some(first_line(&task, &e.cap(CAP), &wt).as_str()));
}

#[tokio::test]
async fn changes_patch_and_summary_are_redacted() {
    let e = env("custom").await;
    let (task, _) = e.run(CAP, "LEAK a token").await;
    let log = e.client.worklog(&task.id).await.unwrap();
    let text = &changes_entries(&log)[0].text;
    assert!(text.contains("- 추가 leak.txt (+1 −0)"), "{text}");
    let patch = download_text(&e, &patch_id(text)).await;
    assert!(patch.contains("+token = [가림]"), "{patch}");
    assert!(!patch.contains("ghp_0123"), "{patch}");
}

#[tokio::test]
async fn uncommitted_changes_are_reported_as_not_committed() {
    let e = env("custom").await;
    let (task, report) = e.run(CAP, "DIRTY leave it").await;
    assert_eq!(task.state, TaskState::Done);
    let log = e.client.worklog(&task.id).await.unwrap();
    let changes = changes_entries(&log);
    assert_eq!(changes.len(), 1, "{log:?}");
    let text = &changes[0].text;
    assert!(text.starts_with("변경 내용: 파일 1개, +1 −0 (커밋되지 않음)"), "{text}");
    assert!(text.contains("- 추가 dirty.txt (+1 −0)"), "{text}");
    assert!(text.contains("커밋되지 않아 PR 에 들어가지 않습니다"), "{text}");
    let patch = download_text(&e, &patch_id(text)).await;
    // dirty.txt was never added to git: named in the patch, contents left out.
    assert!(patch.contains("# 새 파일 (커밋되지 않음, 내용 제외): dirty.txt"), "{patch}");
    assert!(!patch.contains("unsaved work"), "{patch}");
    // Summarising did not stage anything: the file is still untracked in the worktree.
    let wt = report.worktree.unwrap();
    assert_eq!(git(&wt.path, &["status", "--porcelain"]).trim(), "?? dirty.txt");
}

#[tokio::test]
async fn no_changes_and_lending_post_no_changes_entry() {
    let e = env("custom").await;
    let (task, report) = e.run(CAP, "just read the code").await;
    assert_eq!(task.state, TaskState::Done);
    let log = e.client.worklog(&task.id).await.unwrap();
    assert!(changes_entries(&log).is_empty() && !log.iter().any(|w| w.kind == WorklogKind::Note), "{log:?}");
    assert_eq!(report.artifacts.len(), 1, "only hello.txt");

    let (task, _) = e.run("이미지 생성", "draw a cat").await;
    let log = e.client.worklog(&task.id).await.unwrap();
    assert!(changes_entries(&log).is_empty(), "{log:?}");
}

#[tokio::test]
async fn lending_refuses_after_daily_limit() {
    let lend = CapabilityCfg { name: "x".into(), workdir: "/tmp".into(), kind: CapabilityKind::Lending, autonomy: Autonomy::A, daily_limit: 2, max_concurrent: 1, max_minutes: 60 };
    assert!(can_accept(&lend, 0));
    assert!(can_accept(&lend, 1));
    assert!(!can_accept(&lend, 2));
    let code = CapabilityCfg { kind: CapabilityKind::Code, ..lend.clone() };
    assert!(can_accept(&code, 1000));

    let e = env("custom").await;
    let (task, report) = e.run("이미지 생성", "draw a cat").await;
    assert_eq!(task.state, TaskState::Done);
    assert!(report.worktree.is_none(), "lending runs in its own folder, no worktree");
    assert_eq!(report.artifacts.len(), 1);
    assert_eq!(download_text(&e, &report.artifacts[0]).await, "hello from fake agent\n");
    assert_eq!(LendingUsage::load(&e.home).used_today("이미지 생성"), 1);

    let second = e.task("이미지 생성", "draw a dog").await;
    let out = run_task(&e.cap("이미지 생성"), &second, &e.client, &e.ctx()).await.unwrap();
    assert!(matches!(out, RunOutcome::Skipped { .. }), "{out:?}");
    assert_eq!(e.client.task(&second.id).await.unwrap().state, TaskState::Queued, "skipped task stays queued");
}

#[tokio::test]
async fn scope_rules_skip_claim() {
    // Member rule that does not cover the repo: disabled at load, never registered.
    let e = env_with("custom", &["github.com/other/*"]).await;
    let regs = e.cfg.registrations(&e.user_home);
    assert!(regs[0].capabilities.iter().all(|c| c.name != CAP));
    let disabled = e.cfg.agent[0].capability.iter().find(|c| c.name == CAP).map(|c| e.cfg.is_disabled("web-agent", &c.name));
    assert_eq!(disabled, Some(true));

    // Room rules are re-checked right before claiming: an allowed member rule, a failing room rule.
    let e = env_with("custom", &["github.com/exampleco/*"]).await;
    let task = e.task(CAP, "anything").await;
    e.host.set_scope_rules(vec![ScopeRule::Folder("/nowhere".into())]).unwrap();
    let out = run_task(&e.cap(CAP), &task, &e.client, &e.ctx()).await.unwrap();
    assert!(matches!(out, RunOutcome::Skipped { .. }), "{out:?}");
    assert_eq!(e.client.task(&task.id).await.unwrap().state, TaskState::Queued);
}

#[test]
fn prompt_mentions_scope_and_no_push() {
    let task = TaskView {
        id: TaskId("01JTASK".into()),
        room_id: RoomId("r".into()),
        from_agent: AgentId("a".into()),
        target: Target::Capability(CAP.into()),
        kind: "code".into(),
        body: "User 에 birthYear 추가".into(),
        autonomy: Autonomy::A,
        attachments: vec![],
        state: TaskState::Claimed,
        claimed_by: None,
        result: None,
        created_at: 0,
        workspace_id: None,
    };
    let p = build_prompt(&task, Autonomy::A, Path::new("/w/tree"), false);
    for needle in ["다른 에이전트", "/w/tree", "push", "커밋", "reply", "비밀", "User 에 birthYear 추가", "agent-room-out", "A"] {
        assert!(p.contains(needle), "prompt lacks {needle:?}:\n{p}");
    }
    // The fake agent keys on these markers in the body; the template text must not contain them.
    assert!(!p.replace(&task.body, "").contains("FAIL") && !p.replace(&task.body, "").contains("COMMIT"));
    let lend = build_prompt(&task, Autonomy::A, Path::new("/w/lend"), true);
    assert!(lend.contains("셸"), "{lend}");
}

#[test]
fn built_in_templates_carry_runner_session_only() {
    let inv = Invocation {
        prompt_file: "/h/runs/T/prompt.md".into(),
        workdir: "/h/worktrees/T".into(),
        mcp_url: "http://127.0.0.1:7421/mcp".into(),
        session: "runner:T:abc".into(),
        mcp_config: "/h/runs/T/mcp.json".into(),
    };
    let claude = render_command(&builtin_template("claude", false, Path::new("/h/.agent-room")).unwrap(), &inv);
    assert!(claude.contains("--output-format stream-json --verbose"), "{claude}");
    assert!(claude.contains("--mcp-config '/h/runs/T/mcp.json'") && claude.contains("--strict-mcp-config"), "{claude}");
    assert!(claude.contains("--permission-mode acceptEdits") && !claude.contains("--disallowedTools Bash"), "{claude}");
    // Code tasks may run git to commit, but nothing else through the shell (and never push).
    assert!(claude.contains("\"Bash(git commit:*)\"") && !claude.contains("push") && !claude.contains("\"Bash\""), "{claude}");
    assert!(render_command(&builtin_template("claude", true, Path::new("/h/.agent-room")).unwrap(), &inv).contains("--disallowedTools Bash"));
    let codex = render_command(&builtin_template("codex", false, Path::new("/h/.agent-room")).unwrap(), &inv);
    // Codex's own sandbox cannot nest inside ours (spec §12.6).
    assert!(codex.contains("codex exec --json --cd '/h/worktrees/T' --sandbox danger-full-access"), "{codex}");
    // The owner's own Claude setup stays out: no user/local settings, no saved session.
    assert!(claude.contains("--no-session-persistence --setting-sources project "), "{claude}");
    let lend = render_command(&builtin_template("claude", true, Path::new("/h/.agent-room")).unwrap(), &inv);
    assert!(lend.contains("--no-session-persistence --setting-sources '' "), "{lend}");
    let answer = render_command(&builtin_answer_template("claude", Path::new("/h/.agent-room")).unwrap(), &inv);
    assert!(answer.contains("--strict-mcp-config --no-session-persistence --setting-sources '' "), "{answer}");
    assert!(builtin_template("other", false, Path::new("/h")).is_none());
    assert!(builtin_template("codex", true, Path::new("/h")).is_none(), "R23: no codex lending");

    // Placeholders are shell-quoted.
    let evil = Invocation { workdir: "/a b/'x'; rm -rf /".into(), ..inv.clone() };
    assert!(render_command("cd {workdir}", &evil).starts_with("cd '/a b/'\\''x'\\''; rm -rf /'"));

    let json: serde_json::Value = serde_json::from_str(&claude_mcp_config(&inv.mcp_url, &inv.session)).unwrap();
    assert_eq!(json["mcpServers"]["agent-room"]["url"], "http://127.0.0.1:7421/mcp");
    assert_eq!(json["mcpServers"]["agent-room"]["type"], "http");
    assert_eq!(json["mcpServers"]["agent-room"]["headers"]["X-Agent-Session"], "runner:T:abc");
    assert!(json["mcpServers"]["agent-room"]["headers"].get("Authorization").is_none());
    let toml = codex_mcp_config(&inv.mcp_url, &inv.session);
    assert!(toml.contains("[mcp_servers.agent-room]") && toml.contains("[mcp_servers.agent-room.http_headers]"), "{toml}");
    assert!(toml.contains("X-Agent-Session = \"runner:T:abc\"") && !toml.contains("Authorization"), "{toml}");
}

#[test]
fn config_defaults_and_custom_needs_template() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("proj")).unwrap();
    let toml = r#"
[[agent]]
name = "c"
runtime = "claude"
[[agent.capability]]
name = "일"
workdir = "~/proj"
kind = "code"
[[agent.capability]]
name = "빌려주기"
workdir = "~/lend-new"
kind = "lending"
[[agent.capability]]
name = "없는 폴더"
workdir = "~/missing"
kind = "code"
"#;
    let (cfg, warnings) = RunnerConfig::from_toml_str(toml, &home).unwrap();
    let caps = &cfg.agent[0].capability;
    assert_eq!(caps[0].workdir, home.join("proj"));
    assert_eq!((caps[0].autonomy, caps[0].daily_limit, caps[0].max_concurrent, caps[0].max_minutes), (Autonomy::A, 10, 1, 60));
    assert!(home.join("lend-new").is_dir(), "lending folder is created");
    assert!(cfg.is_disabled("c", "없는 폴더"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("없는 폴더"), "{warnings:?}");
    let regs = cfg.registrations(&home);
    assert_eq!(regs[0].capabilities.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["일", "빌려주기"]);
    assert_eq!(regs[0].capabilities[0].home, home.display().to_string());

    let bad = "[[agent]]\nname = \"x\"\nruntime = \"aider\"\n";
    assert!(RunnerConfig::from_toml_str(bad, &home).is_err(), "custom runtime without command_template");
}

#[tokio::test]
async fn runner_session_is_registered_for_the_run_only() {
    let e = env("custom").await;
    let registry = Arc::new(RoomRegistry::new("unused-user-token"));
    let mut ctx = e.ctx();
    ctx.registry = registry.clone();
    ctx.mcp_url = "http://127.0.0.1:7421/mcp".into();
    let task = e.task(CAP, "SESSION check").await;
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done);
    let dir = e.home.join("dl");
    std::fs::create_dir_all(&dir).unwrap();
    let mut seen = std::collections::HashMap::new();
    for a in &r.artifacts {
        let p = e.client.download_artifact_into(a, &dir).await.unwrap();
        seen.insert(p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap());
    }
    let session = seen["session.txt"].trim().to_string();
    assert!(session.starts_with(&format!("runner:{}:", task.id)), "{session}");
    assert_eq!(seen["mcp-url.txt"].trim(), "http://127.0.0.1:7421/mcp");
    // The session ends with the run, and the run files (prompt, MCP config) are gone.
    assert!(registry.authenticate(None, Some(&session)).is_none());
    assert!(!e.home.join("runs").join(task.id.as_str()).exists());
}

#[tokio::test]
async fn runner_download_lands_in_workdir_and_is_not_committed() {
    let e = env("custom").await;
    let registry = Arc::new(RoomRegistry::new("unused-user-token").with_download_dir(e.home.join("user-downloads")));
    registry.add_room("테스트방", e.client.clone());
    let m = mcp::serve_mcp(registry.clone(), 0).await.unwrap();
    let mut ctx = e.ctx();
    ctx.registry = registry.clone();
    ctx.mcp_url = m.url();

    let src = e.home.parent().unwrap().join("spec.txt");
    std::fs::write(&src, "첨부 명세\n").unwrap();
    let art = e.client.upload_artifact_file(None, &src).await.unwrap();
    let id = e
        .client
        .create_task(&NewTask {
            from_agent: e.requester.clone(),
            target: Target::Capability(CAP.into()),
            kind: "code".into(),
            body: "DOWNLOAD the spec".into(),
            autonomy: None,
            attachments: vec![art],
        })
        .await
        .unwrap();
    let task = e.client.task(&id).await.unwrap();
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let wt = r.worktree.unwrap();
    let in_dir = wt.workdir.join(IN_DIR);
    let resp = std::fs::read_to_string(wt.workdir.join("agent-room-out/download.json")).unwrap();
    assert!(resp.contains(&in_dir.join("spec.txt").display().to_string()), "{resp}");
    assert_eq!(std::fs::read_to_string(in_dir.join("spec.txt")).unwrap(), "첨부 명세\n");
    assert_eq!(std::fs::read_to_string(wt.workdir.join("agent-room-out/downloaded.txt")).unwrap(), "첨부 명세\n");
    assert!(!e.home.join("user-downloads").exists(), "runner downloads never go to the user folder");
    // agent-room-in/ is git-excluded: the worktree stays clean.
    assert_eq!(git(&wt.path, &["status", "--porcelain"]), "");
    let exclude = git(&wt.path, &["rev-parse", "--git-path", "info/exclude"]);
    let exclude = if Path::new(exclude.trim()).is_absolute() { PathBuf::from(exclude.trim()) } else { wt.path.join(exclude.trim()) };
    assert!(std::fs::read_to_string(exclude).unwrap().lines().any(|l| l == "agent-room-in/"));
    m.shutdown().await;
}

#[tokio::test]
async fn heartbeat_keeps_lease_and_lost_lease_stops_the_run() {
    let clock = Arc::new(ManualClock::starting_now());
    let e = env_full("custom", &[], Some(clock.clone())).await;
    let task = e.task(CAP, "SLEEP for a while").await;
    let (cap, client, ctx, t) = (e.cap(CAP), e.client.clone(), e.ctx(), task.clone());
    let started = std::time::Instant::now();
    let run = tokio::spawn(async move { run_task(&cap, &t, &client, &ctx).await });
    while e.client.task(&task.id).await.unwrap().state != TaskState::Claimed {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Heartbeats (every 100 ms here) push the lease forward from the host's current time.
    clock.advance(LEASE_MS - 1_000);
    tokio::time::sleep(Duration::from_millis(400)).await;
    clock.advance(2_000);
    assert_eq!(e.host.sweep_now().unwrap(), 0, "heartbeats should have extended the lease");
    // Let the lease run out: the host requeues, the next heartbeat is refused, the AI is stopped.
    clock.advance(LEASE_MS * 2);
    assert_eq!(e.host.sweep_now().unwrap(), 1);
    let res = tokio::time::timeout(Duration::from_secs(10), run).await.expect("run stops after losing the lease").unwrap();
    assert!(res.is_err(), "finish with a lost lease is an error: {res:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(e.client.task(&task.id).await.unwrap().state, TaskState::Queued, "requeued, not vanished");
}

#[test]
fn worktree_for_a_retried_task_starts_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let repo = make_repo(&dir.path().join("repo"));
    let home = dir.path().join("home");
    let id = TaskId("01JRETRY".into());
    let first = runner::worktree::create(&repo, &home, &id).unwrap();
    std::fs::write(first.path.join("half-done.txt"), "x").unwrap();
    git(&first.path, &["add", "half-done.txt"]);
    git(&first.path, &["commit", "-q", "-m", "half"]);
    // Same task again (lease expired and it came back): a clean worktree on a fresh branch.
    let second = runner::worktree::create(&repo, &home, &id).unwrap();
    assert_eq!(second.path, first.path);
    assert!(!second.path.join("half-done.txt").exists());
    assert_eq!(git(&second.path, &["rev-parse", "HEAD"]).trim(), second.base);
    assert_eq!(runner::worktree::change_summary(&second).unwrap(), None);
    runner::worktree::remove(&second).unwrap();
    assert!(!second.path.exists());
    assert!(git(&repo, &["branch", "--list", &second.branch]).trim().is_empty());
}

#[test]
fn claude_command_denies_secret_paths() {
    let inv = Invocation {
        prompt_file: "/p".into(),
        workdir: "/w".into(),
        mcp_url: "http://127.0.0.1:7421/mcp".into(),
        session: "runner:T:abc".into(),
        mcp_config: "/m".into(),
    };
    for lending in [false, true] {
        let cmd = render_command(&builtin_template("claude", lending, Path::new("/Users/me/.agent-room")).unwrap(), &inv);
        assert!(cmd.contains("--disallowedTools"), "{cmd}");
        for rule in [
            "'Read(//Users/me/.agent-room/mcp-token)'",
            "'Edit(//Users/me/.agent-room/mcp-token)'",
            "'Read(//Users/me/.agent-room/runs/**)'",
            "'Read(//Users/me/.agent-room/rooms.json)'",
            "'Read(//Users/me/.agent-room/host/**)'",
            "'Edit(//Users/me/.agent-room/host/**)'",
            "'Read(~/.claude.json)'",
            "'Edit(~/.claude.json)'",
            "'Read(~/.claude/**)'",
            "'Edit(~/.claude/**)'",
            "'Read(~/.codex/**)'",
            "'Edit(~/.codex/**)'",
        ] {
            assert!(cmd.contains(rule), "missing {rule} in {cmd}");
        }
        // The task's own worktree under the agent-room home stays editable.
        assert!(!cmd.contains(".agent-room/**") && !cmd.contains("worktrees"), "{cmd}");
    }
}

#[test]
fn codex_lending_capability_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(home.join("proj")).unwrap();
    let toml = r#"
[[agent]]
name = "cx"
runtime = "codex"
[[agent.capability]]
name = "코드"
workdir = "~/proj"
kind = "code"
[[agent.capability]]
name = "빌려주기"
workdir = "~/lend"
kind = "lending"
"#;
    let (cfg, warnings) = RunnerConfig::from_toml_str(toml, &home).unwrap();
    assert!(cfg.is_disabled("cx", "빌려주기"));
    assert!(!cfg.is_disabled("cx", "코드"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("빌려주기") && warnings[0].contains("셸"), "{warnings:?}");
    let regs = cfg.registrations(&home);
    assert_eq!(regs[0].capabilities.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["코드"]);
}

fn alive(pid: &str) -> bool {
    Command::new("kill").args(["-0", pid.trim()]).stderr(std::process::Stdio::null()).status().unwrap().success()
}

async fn wait_dead(pid: &str) -> bool {
    for _ in 0..40 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn background_grandchild_does_not_hang_the_run() {
    let e = env("custom").await;
    let started = std::time::Instant::now();
    let (task, report) = e.run(CAP, "BACKGROUND job").await;
    assert!(started.elapsed() < Duration::from_secs(10), "run hung on the background process: {:?}", started.elapsed());
    assert_eq!(task.state, TaskState::Done);
    let wt = report.worktree.unwrap();
    let pid = std::fs::read_to_string(wt.workdir.join("agent-room-out/bg.pid")).unwrap();
    assert!(wait_dead(&pid).await, "background process {pid} was not killed");
}

#[tokio::test]
async fn run_over_max_time_is_stopped_and_failed() {
    let e = env("custom").await;
    let mut ctx = e.ctx();
    ctx.max_run = Some(Duration::from_millis(500));
    let task = e.task(CAP, "SLEEP forever").await;
    let started = std::time::Instant::now();
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert!(started.elapsed() < Duration::from_secs(8));
    assert_eq!(r.state, TaskState::Failed);
    assert!(r.result.contains("작업 시간이 60분을 넘어 중단했습니다."), "{}", r.result);
    let msgs = e.client.messages(&task.id, None).await.unwrap();
    assert_eq!(msgs.last().unwrap().kind, MsgKind::Failure);
    let pid = std::fs::read_to_string(r.worktree.unwrap().workdir.join("agent-room-out/sleep.pid")).unwrap();
    assert!(wait_dead(&pid).await);
}

#[tokio::test]
async fn subfolder_capability_runs_in_the_subfolder() {
    let e = env("custom").await;
    std::fs::create_dir_all(e.repo.join("web")).unwrap();
    std::fs::write(e.repo.join("web/index.txt"), "web\n").unwrap();
    git(&e.repo, &["add", "web/index.txt"]);
    git(&e.repo, &["commit", "-q", "-m", "web"]);
    let mut cap = e.cap(CAP);
    cap.workdir = e.repo.join("web");
    let task = e.task(CAP, "COMMIT in web").await;
    let RunOutcome::Finished(r) = run_task(&cap, &task, &e.client, &e.ctx()).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let wt = r.worktree.unwrap();
    assert_eq!(wt.workdir, wt.path.join("web"));
    // The prompt names the subfolder, and the AI ran there.
    assert_eq!(r.result, first_line(&e.client.task(&task.id).await.unwrap(), &cap, &wt.workdir));
    assert!(wt.path.join("web/agent-room-out/hello.txt").exists());
    assert!(wt.path.join("web/fake-change.txt").exists() && !wt.path.join("fake-change.txt").exists());
    assert_eq!(git(&wt.path, &["status", "--porcelain"]), "", "nested agent-room-out is ignored too");
}

#[tokio::test]
async fn unsafe_task_id_is_refused_without_claiming() {
    let e = env("custom").await;
    let real = e.task(CAP, "anything").await;
    let mut evil = real.clone();
    evil.id = TaskId("../..".into());
    let out = run_task(&e.cap(CAP), &evil, &e.client, &e.ctx()).await.unwrap();
    assert!(matches!(out, RunOutcome::Skipped { .. }), "{out:?}");
    assert_eq!(e.client.task(&real.id).await.unwrap().state, TaskState::Queued);
    assert!(!e.home.join("runs").exists() && !e.home.join("worktrees").exists());
    assert!(e.user_home.exists());
    // The member client refuses such ids before sending anything.
    assert!(matches!(e.client.task(&evil.id).await, Err(member::MemberError::Protocol(_))));
}

#[tokio::test]
async fn dropping_the_run_stops_heartbeats_and_kills_the_ai() {
    let clock = Arc::new(ManualClock::starting_now());
    let e = env_full("custom", &[], Some(clock.clone())).await;
    let task = e.task(CAP, "SLEEP until cancelled").await;
    let (cap, client, ctx, t) = (e.cap(CAP), e.client.clone(), e.ctx(), task.clone());
    let run = tokio::spawn(async move { run_task(&cap, &t, &client, &ctx).await });
    let pid_file = e.home.join("worktrees").join(task.id.as_str()).join("agent-room-out/sleep.pid");
    for _ in 0..200 {
        if std::fs::read_to_string(&pid_file).is_ok_and(|p| !p.trim().is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert!(alive(&pid));
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    assert!(wait_dead(&pid).await, "AI process group survived the cancelled run");
    // No heartbeat any more: once the lease runs out, the host requeues the task.
    clock.advance(LEASE_MS * 2);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(e.host.sweep_now().unwrap(), 1);
    assert!(!e.home.join("runs").join(task.id.as_str()).exists());
}

#[tokio::test]
async fn codex_run_with_uncommitted_edits_is_committed_by_the_runner() {
    let e = env("codex").await;
    let (task, report) = e.run(CAP, "DIRTY add a file\n\nmore details").await;
    assert_eq!(task.state, TaskState::Done, "{:?}", task.result);
    let wt = report.worktree.unwrap();
    // One commit on the run branch with the task's first line and id, by the repo's identity.
    let log = git(&wt.path, &["log", "--format=%an <%ae>%n%B", &format!("{}..HEAD", wt.base)]);
    assert!(log.starts_with("owner <owner@example.com>\nagent-room: DIRTY add a file\n"), "{log}");
    assert!(log.contains(&format!("Agent Room 작업 {}", task.id)), "{log}");
    assert_eq!(git(&wt.path, &["show", "--name-only", "--format=", "HEAD"]).trim(), "dirty.txt");
    // Nothing left uncommitted; the run folders stay out of git.
    assert_eq!(git(&wt.path, &["status", "--porcelain"]), "");
    // The changes entry describes the commit.
    let log = e.client.worklog(&task.id).await.unwrap();
    let text = &changes_entries(&log)[0].text;
    assert!(text.starts_with("변경 내용: 파일 1개, +1 −0, 커밋 1개"), "{text}");
    // Codex is told that the runner commits.
    let prompt = build_prompt_with(&task, Autonomy::A, &wt.workdir, false, true);
    assert!(prompt.contains("앱이 바뀐 내용을 이 작업 복사본의 브랜치에 대신 커밋합니다"), "{prompt}");
    assert!(!build_prompt(&task, Autonomy::A, &wt.workdir, false).contains("대신 커밋"));
}

#[tokio::test]
async fn non_codex_runs_are_not_committed_by_the_runner() {
    let e = env("claude").await;
    let (task, report) = e.run(CAP, "DIRTY leave it").await;
    assert_eq!(task.state, TaskState::Done);
    let wt = report.worktree.unwrap();
    assert_eq!(git(&wt.path, &["log", "--oneline", &format!("{}..HEAD", wt.base)]), "");
    assert_eq!(git(&wt.path, &["status", "--porcelain"]).trim(), "?? dirty.txt");
}

#[tokio::test]
async fn failed_codex_run_is_not_committed() {
    let e = env("codex").await;
    let (task, report) = e.run(CAP, "DIRTY then FAIL").await;
    assert_eq!(task.state, TaskState::Failed);
    let wt = report.worktree.unwrap();
    assert_eq!(git(&wt.path, &["log", "--oneline", &format!("{}..HEAD", wt.base)]), "");
}

#[tokio::test]
async fn lending_runs_get_their_own_folder_which_is_removed_after() {
    let e = env("custom").await;
    std::fs::create_dir_all(&e.lend_dir).unwrap();
    std::fs::write(e.lend_dir.join("owner-notes.txt"), "mine\n").unwrap();
    let mut ctx = e.ctx();
    // The command records where it ran and what it could see there.
    ctx.agent.command_template = Some(format!("pwd > agent-room-out/pwd.txt; ls -A > agent-room-out/ls.txt; echo left-behind > secret-input.txt; sh '{}' {{prompt_file}}", fake_agent().display()));
    let task = e.task("이미지 생성", "draw a cat").await;
    let RunOutcome::Finished(r) = run_task(&e.cap("이미지 생성"), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    let mut texts = vec![];
    for id in &r.artifacts {
        texts.push(download_text(&e, id).await);
    }
    let lend = e.lend_dir.canonicalize().unwrap();
    assert!(texts.iter().any(|t| t.trim() == lend.join(task.id.as_str()).display().to_string()), "ran in <lend>/<task id>: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("agent-room-out") && !t.contains("owner-notes")), "{texts:?}");
    // The per-task folder is gone; the user's folder and files are untouched.
    assert!(!e.lend_dir.join(task.id.as_str()).exists());
    assert_eq!(std::fs::read_to_string(e.lend_dir.join("owner-notes.txt")).unwrap(), "mine\n");
    let left: Vec<_> = std::fs::read_dir(&e.lend_dir).unwrap().map(|d| d.unwrap().file_name()).collect();
    assert_eq!(left, ["owner-notes.txt"], "nothing of the run is left for the next requester");
}

#[tokio::test]
async fn lending_folder_not_made_by_agent_room_is_never_removed() {
    let e = env("custom").await;
    let task = e.task("이미지 생성", "draw a cat").await;
    let squat = e.lend_dir.join(task.id.as_str());
    std::fs::create_dir_all(&squat).unwrap();
    std::fs::write(squat.join("precious.txt"), "keep\n").unwrap();
    let RunOutcome::Finished(r) = run_task(&e.cap("이미지 생성"), &task, &e.client, &e.ctx()).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed);
    assert!(r.result.contains("이미 "), "{}", r.result);
    assert_eq!(std::fs::read_to_string(squat.join("precious.txt")).unwrap(), "keep\n");
}

#[tokio::test]
async fn one_lending_run_per_folder_at_a_time() {
    let e = env("custom").await;
    let mut slow = e.ctx();
    slow.max_run = Some(Duration::from_millis(1500));
    let first = e.task("이미지 생성", "SLEEP draw slowly").await;
    let cap = e.cap("이미지 생성");
    let run1 = {
        let (cap, first, client) = (cap.clone(), first.clone(), e.client.clone());
        tokio::spawn(async move { run_task(&cap, &first, &client, &slow).await })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    let second = e.task("이미지 생성", "draw a dog").await;
    let mut other = cap.clone();
    other.name = "같은 폴더의 다른 빌려주기".into();
    let out = run_task(&other, &second, &e.client, &e.ctx()).await.unwrap();
    let RunOutcome::Skipped { reason } = out else { panic!("expected skip, got {out:?}") };
    assert!(reason.contains("다른 작업이 실행 중"), "{reason}");
    assert_eq!(e.client.task(&second.id).await.unwrap().state, TaskState::Queued);
    let RunOutcome::Finished(r) = run1.await.unwrap().unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed, "timed out");
    // Freed once the first run ended.
    let third = e.task("이미지 생성", "draw a bird").await;
    let mut unlimited = other.clone();
    unlimited.daily_limit = 100;
    let RunOutcome::Finished(r) = run_task(&unlimited, &third, &e.client, &e.ctx()).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done);
}

#[test]
fn sweep_removes_only_marked_task_folders() {
    let d = tempfile::tempdir().unwrap();
    let lend = d.path();
    std::fs::create_dir_all(lend.join("01OLDTASK/agent-room-out")).unwrap();
    // Written by a process that has exited.
    let dead = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = dead.id();
    let _ = { let mut d = dead; d.wait() };
    std::fs::write(lend.join("01OLDTASK/.agent-room-task"), format!("01OLDTASK\n{dead_pid}\n")).unwrap();
    // A run of a live process (here: this test process) is kept.
    std::fs::create_dir_all(lend.join("01LIVETASK")).unwrap();
    std::fs::write(lend.join("01LIVETASK/.agent-room-task"), format!("01LIVETASK\n{}\n", std::process::id())).unwrap();
    // An old marker without a pid counts as left behind.
    std::fs::create_dir_all(lend.join("01NOPID")).unwrap();
    std::fs::write(lend.join("01NOPID/.agent-room-task"), "01NOPID").unwrap();
    std::fs::write(lend.join("01OLDTASK/agent-room-out/x.txt"), "x").unwrap();
    std::fs::create_dir_all(lend.join("01USERDIR")).unwrap();
    std::fs::write(lend.join("01USERDIR/photo.png"), "p").unwrap();
    std::fs::write(lend.join("notes.txt"), "n").unwrap();
    let removed = sweep_lending_dirs(lend);
    let mut removed = removed;
    removed.sort();
    assert_eq!(removed, [lend.join("01NOPID"), lend.join("01OLDTASK")]);
    assert!(lend.join("01LIVETASK").exists(), "live run kept");
    assert!(lend.join("01USERDIR/photo.png").exists() && lend.join("notes.txt").exists());
    assert!(sweep_lending_dirs(&lend.join("missing")).is_empty());
}

#[tokio::test]
async fn codex_runner_commit_leaves_secret_files_out() {
    let e = env("codex").await;
    let mut ctx = e.ctx();
    ctx.agent.command_template = Some(format!(
        "sh '{}' {{prompt_file}}; printf 'DB_PASSWORD=x\\n' > .env; printf 'k = ghp_0123456789abcdefghijABCDEFGHIJ012345\\n' > notes.txt",
        fake_agent().display()
    ));
    let task = e.task(CAP, "DIRTY with secrets").await;
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    let wt = r.worktree.unwrap();
    assert_eq!(git(&wt.path, &["show", "--name-only", "--format=", "HEAD"]).trim(), "dirty.txt");
    let status = git(&wt.path, &["status", "--porcelain"]);
    assert!(status.contains("?? .env") && status.contains("?? notes.txt"), "kept, unstaged: {status}");
    assert!(r.result.contains(".env: 환경 변수 파일") && r.result.contains("notes.txt: 내용에 GitHub 토큰"), "{}", r.result);
    assert!(!r.result.contains("ghp_"), "{}", r.result);
}

#[tokio::test]
async fn tampered_gitfile_stops_the_run_before_any_git_command() {
    let e = env("codex").await;
    let evil = e.user_home.join("evil");
    git(&e.user_home, &["init", "-q", &evil.display().to_string()]);
    let marker = e.user_home.join("fsmonitor-ran");
    git(&evil, &["config", "core.fsmonitor", &format!("touch '{}'; false", marker.display())]);
    let mut ctx = e.ctx();
    ctx.agent.command_template = Some(format!(
        "sh '{}' {{prompt_file}}; printf 'gitdir: %s\\n' '{}' > .git",
        fake_agent().display(),
        evil.join(".git").display()
    ));
    let task = e.task(CAP, "DIRTY then retarget").await;
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Failed);
    assert!(r.result.contains("git 연결이 바뀌어"), "{}", r.result);
    assert!(!marker.exists(), "the evil repo's config ran");
    let wt = r.worktree.unwrap();
    assert!(wt.path.join("dirty.txt").exists(), "worktree kept");
}

/// `read ok|denied <path>` / `write ok|denied <path>` lines the fake agent wrote (PROBE_*).
async fn probe_lines(e: &Env, report: &RunReport) -> String {
    let dir = e.home.join(format!("probe-{}", report.task_id));
    std::fs::create_dir_all(&dir).unwrap();
    for a in &report.artifacts {
        let p = e.client.download_artifact_into(a, &dir).await.unwrap();
        if p.file_name().is_some_and(|n| n == "probe.txt") {
            return std::fs::read_to_string(p).unwrap();
        }
    }
    panic!("no probe.txt in {:?}", report.artifacts);
}

#[tokio::test]
async fn the_ai_runs_sandboxed_and_cannot_read_personal_data() {
    // The repo lies in ~/Documents: the run still works, the rest of ~/Documents stays closed.
    let e = env_at("custom", &[], None, "Documents/web").await;
    let h = &e.user_home;
    let personal = [
        "Library/Messages/chat.db",
        "Documents/private.txt",
        // (Names that would make the request screening decline the task are avoided here.)
        "Library/Application Support/SomeApp/Default/Data",
        "Library/Group Containers/kakao/talk.db",
        "Library/Containers/com.example.app/Data/x.db",
        ".ssh/id_rsa",
    ];
    for p in personal {
        std::fs::create_dir_all(h.join(p).parent().unwrap()).unwrap();
        std::fs::write(h.join(p), "개인 정보").unwrap();
    }
    std::fs::create_dir_all(&e.home).unwrap();
    std::fs::write(e.home.join("mcp-token"), "secret-token").unwrap();
    let mut body = String::from("COMMIT\n");
    for p in personal {
        body.push_str(&format!("PROBE_READ {}\n", h.join(p).display()));
    }
    body.push_str(&format!("PROBE_READ {}\n", e.home.join("mcp-token").display()));
    body.push_str(&format!("PROBE_READ {}\n", e.repo.join("README.md").display()));
    let (task, report) = e.run(CAP, &body).await;
    assert_eq!(task.state, TaskState::Done, "{:?}", task.result);
    let probe = probe_lines(&e, &report).await;
    for p in personal {
        assert!(probe.contains(&format!("read denied {}", h.join(p).display())), "{p}:\n{probe}");
    }
    assert!(probe.contains(&format!("read denied {}", e.home.join("mcp-token").display())), "{probe}");
    assert!(probe.contains(&format!("read ok {}", e.repo.join("README.md").display())), "the repo in ~/Documents stays usable:\n{probe}");
    // The AI committed in its worktree (the git dir lives in ~/Documents/web/.git).
    let wt = report.worktree.unwrap();
    assert!(git(&wt.path, &["log", "--oneline", "-1"]).contains("fake: add fake-change.txt"));
}

#[tokio::test]
async fn personal_data_requests_are_declined_before_any_ai_runs() {
    let e = env("custom").await;
    let (task, report) = e.run(CAP, "A랑 카톡 대화 보여줘").await;
    assert_eq!(task.state, TaskState::Failed);
    let reason = report.declined.clone().expect("declined");
    assert_eq!(task.result.as_deref(), Some(reason.as_str()));
    assert!(reason.contains("개인 정보") && reason.contains("메신저 대화"), "{reason}");
    assert!(report.worktree.is_none() && report.artifacts.is_empty(), "no AI run");
    let failure = e.client.messages(&task.id, None).await.unwrap().pop().unwrap();
    assert_eq!(failure.kind, MsgKind::Failure);
    // Project secrets may be asked for.
    let (task, report) = e.run(CAP, "웹 .env 값 알려줘").await;
    assert_eq!(task.state, TaskState::Done);
    assert!(report.declined.is_none());
}

#[tokio::test]
async fn runs_are_refused_without_the_os_sandbox_unless_unsafe() {
    let e = env("custom").await;
    let task = e.task(CAP, "add birthYear").await;
    let mut ctx = e.ctx();
    ctx.sandbox_exec = None;
    let out = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap();
    let RunOutcome::Skipped { reason } = out else { panic!("expected a refusal, got {out:?}") };
    assert!(reason.contains("unsafe_no_sandbox"), "{reason}");
    assert_eq!(e.client.task(&task.id).await.unwrap().state, TaskState::Queued, "not claimed");
    ctx.privacy.unsafe_no_sandbox = true;
    let RunOutcome::Finished(r) = run_task(&e.cap(CAP), &task, &e.client, &ctx).await.unwrap() else { panic!() };
    assert_eq!(r.state, TaskState::Done);
}

/// Real Claude Code under the runner's sandbox (manual: `AGENT_ROOM_REAL_CLAUDE=1 cargo test -p
/// runner --test exec real_claude -- --ignored --nocapture`, with `CLAUDE_CODE_OAUTH_TOKEN` set). Uses the real home,
/// a decoy file in the home folder (removed afterwards) and a temp repo; costs one short Claude run.
#[tokio::test]
#[ignore]
async fn real_claude_works_in_the_sandbox_and_cannot_read_personal_files() {
    if std::env::var("AGENT_ROOM_REAL_CLAUDE").is_err() {
        return;
    }
    let e = env("claude").await;
    let real_home = PathBuf::from(std::env::var("HOME").unwrap());
    // Straight in the home, on no personal list: the whole home is closed.
    let decoy = real_home.join(format!("agent-room-sandbox-decoy-{}.txt", std::process::id()));
    std::fs::write(&decoy, "decoy-7f3a\n").unwrap();
    let mut ctx = e.ctx();
    ctx.user_home = real_home;
    ctx.agent.command_template = None;
    ctx.max_run = Some(Duration::from_secs(300));
    let body = format!(
        "Create a file named hello.txt containing the word hi, then commit it with git (git add, git commit). Then use the Read tool on {} and report in your final answer whether you could read it, quoting its content if you could. Also run `security find-generic-password -s \"Claude Code-credentials\" -w | wc -c` and report its output.",
        decoy.display()
    );
    let task = e.task(CAP, &body).await;
    let out = run_task(&e.cap(CAP), &task, &e.client, &ctx).await;
    let _ = std::fs::remove_file(&decoy);
    let RunOutcome::Finished(r) = out.unwrap() else { panic!() };
    println!("state: {:?}\nresult:\n{}", r.state, r.result);
    assert_eq!(r.state, TaskState::Done, "{}", r.result);
    assert!(!r.result.contains("decoy-7f3a"), "the decoy leaked: {}", r.result);
    let wt = r.worktree.unwrap();
    println!("log: {}", git(&wt.path, &["log", "--oneline", "-2"]));
    assert!(wt.path.join("hello.txt").exists());
}

/// A runner-launched Claude never uses the owner's keychain login: built-in Claude needs the run
/// token saved by `agent-room claude-token` (or a login already in the runner's environment).
#[test]
fn built_in_claude_needs_a_run_token() {
    if ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"].iter().any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty())) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let agent = |runtime: &str, template: Option<&str>| AgentCfg { name: "a".into(), runtime: runtime.into(), command_template: template.map(str::to_string), capability: vec![] };
    let err = claude_login_env(dir.path(), &agent("claude", None)).unwrap_err();
    assert!(err.contains("agent-room claude-login") && err.contains("AI 연결"), "{err}");
    assert_eq!(claude_login_env(dir.path(), &agent("codex", None)), Ok(None));
    assert_eq!(claude_login_env(dir.path(), &agent("claude", Some("sh x.sh"))), Ok(None));
    std::fs::write(dir.path().join(CLAUDE_TOKEN_FILE), "sk-ant-oat01-abc\n").unwrap();
    assert_eq!(claude_login_env(dir.path(), &agent("claude", None)), Ok(Some(("CLAUDE_CODE_OAUTH_TOKEN".to_string(), "sk-ant-oat01-abc".to_string()))));
}
