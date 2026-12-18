//! Running one task (spec §7.4): pre-claim scope and limit checks, claim with a lease, heartbeat,
//! worktree or lending folder, prompt, AI process with a runner-only MCP session, live worklog,
//! artifacts, finish. A task that was claimed always ends `Done` or `Failed` on the host.

use crate::changes;
use crate::config::{repo_of, AgentCfg, CapabilityCfg, CapabilityKind};
use crate::lending::LendingUsage;
use crate::prompt::{build_prompt, IN_DIR, OUT_DIR};
use crate::worklog::{final_message, parse_line, redact, reported_error};
use crate::worktree::{self, Worktree};
use anyhow::{anyhow, Context, Result};
use mcp::{runner_session_header, RoomRegistry, RunnerSide};
use member::RoomClient;
use proto::{scope_allows, AgentId, ArtifactId, ScopeRule, TaskId, TaskState, TaskView, WorklogEntry, WorklogKind};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::watch;

/// How long to wait for the AI process to be reaped after it was killed on timeout.
const KILL_WAIT: Duration = Duration::from_secs(5);

/// Values substituted into a command template. Every placeholder is shell-quoted.
///
/// | placeholder | value |
/// |---|---|
/// | `{prompt_file}` | file holding the prompt (outside the worktree) |
/// | `{workdir}` | folder the AI works in (worktree or lending folder; also the process cwd) |
/// | `{mcp_url}` | local MCP URL |
/// | `{session}` | `X-Agent-Session` value, `runner:<task_id>:<secret>` |
/// | `{mcp_config}` | generated Claude MCP config file (JSON) carrying the two above |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub prompt_file: String,
    pub workdir: String,
    pub mcp_url: String,
    pub session: String,
    pub mcp_config: String,
}

/// Git commands a code-task Claude may run without asking (it must commit; it must not push).
const CLAUDE_GIT_TOOLS: &str = r#"--allowedTools "Bash(git add:*)" "Bash(git commit:*)" "Bash(git status:*)" "Bash(git diff:*)" "Bash(git log:*)""#;

/// Claude permission deny rules keeping a runner-launched Claude away from the user's MCP bearer
/// token and other Agent Room / AI client secrets (R24). Syntax per Claude Code permissions docs:
/// `//abs/path` is absolute, `~/path` is home-relative, and `Edit(...)` rules cover every
/// file-editing tool (Write, NotebookEdit), `Read(...)` covers Grep/Glob best-effort.
/// The whole agent-room home cannot be denied: the task's own worktree lives under
/// `<home>/worktrees/`, and deny always beats allow. So the secret-bearing entries are listed
/// (`host/**`: the room host's TLS private key, database and stored artifacts). The home must be
/// absolute for these rules to match (the CLI makes `--home` absolute at startup).
pub fn claude_deny_rules(agent_room_home: &Path) -> Vec<String> {
    let home = agent_room_home.display().to_string();
    let home = home.trim_end_matches('/');
    let mut paths: Vec<String> = ["mcp-token", "rooms.json", "runner.toml", "lending-usage.json", "tokens/**", "runs/**", "host/**"]
        .iter()
        .map(|p| format!("/{home}/{p}"))
        .collect();
    paths.extend(["~/.claude.json", "~/.claude/**", "~/.codex/**"].map(String::from));
    paths.iter().flat_map(|p| [format!("Read({p})"), format!("Edit({p})")]).collect()
}

/// Built-in command for `claude` / `codex`; `None` for other runtimes (they need a template) and
/// for codex lending (R23: codex cannot run without a shell, so v1 refuses it at config load).
/// `agent_room_home` feeds the Claude deny rules.
pub fn builtin_template(runtime: &str, lending: bool, agent_room_home: &Path) -> Option<String> {
    let deny = claude_deny_rules(agent_room_home).iter().map(|r| shell_quote(r)).collect::<Vec<_>>().join(" ");
    match (runtime, lending) {
        ("claude", false) => Some(format!(
            r#"claude -p "$(cat {{prompt_file}})" --output-format stream-json --verbose --mcp-config {{mcp_config}} --strict-mcp-config {CLAUDE_GIT_TOOLS} --disallowedTools {deny} --permission-mode acceptEdits"#
        )),
        ("claude", true) => Some(format!(
            r#"claude -p "$(cat {{prompt_file}})" --output-format stream-json --verbose --mcp-config {{mcp_config}} --strict-mcp-config --permission-mode acceptEdits --disallowedTools Bash {deny}"#
        )),
        // MCP comes from the generated CODEX_HOME (see `codex_mcp_config`). Residual risk (R24):
        // codex has a shell and no per-path read deny, so it can still read
        // `<agent-room home>/mcp-token`; the workspace-write sandbox only limits writes.
        ("codex", false) => Some(r#"codex exec --json --cd {workdir} --sandbox workspace-write "$(cat {prompt_file})""#.into()),
        _ => None,
    }
}

/// Whether a runtime has a built-in command (code tasks).
pub fn has_builtin_template(runtime: &str) -> bool {
    matches!(runtime, "claude" | "codex")
}

/// POSIX single-quoting.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Substitutes placeholders in one pass (substituted text is never rescanned).
pub fn render_command(template: &str, inv: &Invocation) -> String {
    let mut out = String::with_capacity(template.len() + 128);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let value = [
            ("{prompt_file}", &inv.prompt_file),
            ("{workdir}", &inv.workdir),
            ("{mcp_url}", &inv.mcp_url),
            ("{session}", &inv.session),
            ("{mcp_config}", &inv.mcp_config),
        ]
        .into_iter()
        .find(|(p, _)| tail.starts_with(p));
        match value {
            Some((p, v)) => {
                out.push_str(&shell_quote(v));
                rest = &tail[p.len()..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Claude `--mcp-config` JSON: only the runner session header, never the user's bearer token.
pub fn claude_mcp_config(mcp_url: &str, session: &str) -> String {
    serde_json::json!({
        "mcpServers": { "agent-room": { "type": "http", "url": mcp_url, "headers": { "X-Agent-Session": session } } }
    })
    .to_string()
}

/// Codex `config.toml` for a generated `CODEX_HOME` (streamable HTTP server with a static header;
/// syntax per codex `[mcp_servers.<name>]` / `http_headers`, Dec 2026).
pub fn codex_mcp_config(mcp_url: &str, session: &str) -> String {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    format!("[mcp_servers.agent-room]\nurl = {}\n\n[mcp_servers.agent-room.http_headers]\nX-Agent-Session = {}\n", q(mcp_url), q(session))
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Step run after a successful code task and before `finish` (Task 10: push + PR). Returns the
/// final result body (e.g. with the PR URL appended); an error fails the task with its message.
pub trait PostRun: Send + Sync {
    fn after_run<'a>(&'a self, task: &'a TaskView, worktree: &'a Worktree, result: &'a str) -> BoxFuture<'a, Result<String>>;
}

/// Everything `run_task` needs besides the capability, the task and the room client.
#[derive(Clone)]
pub struct RunContext {
    /// Agent Room home (`~/.agent-room` or `AGENT_ROOM_HOME`): worktrees, run files, usage file.
    pub home: PathBuf,
    /// The user's home directory (`~` in scope rules, codex auth lookup).
    pub user_home: PathBuf,
    /// Local MCP registry, to register the run's runner session.
    pub registry: Arc<RoomRegistry>,
    /// Local MCP URL (`McpHandle::url()`).
    pub mcp_url: String,
    /// The agent this capability belongs to (runtime, command template).
    pub agent: AgentCfg,
    /// That agent's id in this room.
    pub agent_id: AgentId,
    /// Member scope rules (`RunnerConfig::access_rules`).
    pub access: Vec<ScopeRule>,
    /// Default 30 s.
    pub heartbeat_interval: Duration,
    /// Default 5 s.
    pub worklog_interval: Duration,
    /// Overrides the capability's `max_minutes` (tests).
    pub max_run: Option<Duration>,
    pub post_run: Option<Arc<dyn PostRun>>,
}

impl RunContext {
    pub fn new(home: PathBuf, registry: Arc<RoomRegistry>, mcp_url: String, agent: AgentCfg, agent_id: AgentId) -> RunContext {
        let user_home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        RunContext {
            home,
            user_home,
            registry,
            mcp_url,
            agent,
            agent_id,
            access: vec![],
            heartbeat_interval: Duration::from_secs(30),
            worklog_interval: Duration::from_secs(5),
            max_run: None,
            post_run: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub task_id: TaskId,
    /// `Done` or `Failed`, as finished on the host.
    pub state: TaskState,
    /// The body sent with `finish` (already redacted).
    pub result: String,
    pub artifacts: Vec<ArtifactId>,
    /// Code tasks: the kept worktree (Task 10 removes it after the PR).
    pub worktree: Option<Worktree>,
    /// The AI process exit code, if it ran and exited normally.
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// Not claimed (scope, daily limit, or someone else got it); the task stays queued.
    Skipped { reason: String },
    Finished(RunReport),
}

/// Why this capability may not take a task right now (scope rules, spec §12.5).
pub async fn scope_block(cap: &CapabilityCfg, client: &RoomClient, ctx: &RunContext) -> Option<String> {
    let Ok(workdir) = cap.workdir.canonicalize() else {
        return Some(format!("작업 폴더 {} 를 찾을 수 없습니다.", cap.workdir.display()));
    };
    let repo = repo_of(&workdir);
    if !scope_allows(&ctx.access, &workdir, repo.as_deref(), &ctx.user_home) {
        return Some(format!("작업 폴더 {} 가 내 작업 범위 밖입니다.", workdir.display()));
    }
    match client.room().await {
        Ok(room) if !scope_allows(&room.scope_rules, &workdir, repo.as_deref(), &ctx.user_home) => {
            Some(format!("작업 폴더 {} 가 방 작업 범위 밖입니다.", workdir.display()))
        }
        Ok(_) => None,
        Err(e) => Some(format!("방 작업 범위를 확인하지 못했습니다: {e}")),
    }
}

/// Claims and runs one task. `Skipped` means nothing was claimed. Once claimed, the task is
/// always finished: `Failed` with a reason for any error (worktree, spawn, nonzero exit, ...).
/// Returns `Err` only when the final `finish` call itself fails (e.g. the lease was lost and the
/// host already requeued the task).
pub async fn run_task(cap: &CapabilityCfg, task: &TaskView, client: &RoomClient, ctx: &RunContext) -> Result<RunOutcome> {
    // The id becomes a folder name, a branch name and a recursive-delete target.
    if !proto::is_safe_id(task.id.as_str()) {
        return Ok(RunOutcome::Skipped { reason: format!("작업 id {:?} 가 올바르지 않아 가져오지 않았습니다.", task.id.as_str()) });
    }
    if let Some(reason) = scope_block(cap, client, ctx).await {
        return Ok(RunOutcome::Skipped { reason });
    }
    let lending = cap.kind == CapabilityKind::Lending;
    if lending && !LendingUsage::try_take(&ctx.home, cap).context("빌려주기 사용량 파일을 쓰지 못했습니다")? {
        return Ok(RunOutcome::Skipped { reason: format!("'{}' 은 오늘 빌려주기 한도({}건)를 다 썼습니다.", cap.name, cap.daily_limit) });
    }
    let lease = match client.claim(&task.id, &ctx.agent_id).await {
        Ok(c) => c.lease_id,
        Err(e) => {
            if lending {
                let _ = LendingUsage::give_back(&ctx.home, &cap.name);
            }
            return Ok(RunOutcome::Skipped { reason: format!("요청을 가져오지 못했습니다: {e}") });
        }
    };

    let (lost_tx, lost_rx) = watch::channel(false);
    // Aborted when dropped, so a cancelled `run_task` future stops renewing the lease.
    let heartbeat = AbortOnDrop(tokio::spawn(heartbeat_loop(client.clone(), task.id.clone(), lease.clone(), ctx.heartbeat_interval, lost_tx)));

    let mut worktree = None;
    let run = execute(cap, task, client, ctx, lost_rx, &mut worktree).await;
    let (mut state, mut body, artifacts, exit_code) = match run {
        Ok(x) => (x.state, x.body, x.artifacts, x.exit_code),
        Err(e) => (TaskState::Failed, format!("작업을 처리하지 못했습니다: {e:#}"), vec![], None),
    };
    if state == TaskState::Done {
        if let (Some(hook), Some(wt)) = (&ctx.post_run, &worktree) {
            match hook.after_run(task, wt, &body).await {
                Ok(b) => body = b,
                Err(e) => {
                    state = TaskState::Failed;
                    body = format!("{e:#}");
                }
            }
        }
    }
    drop(heartbeat);
    let body = redact(&body);
    client.finish(&task.id, state, &body, &lease).await.context("작업 완료를 방 서버에 알리지 못했습니다")?;
    Ok(RunOutcome::Finished(RunReport { task_id: task.id.clone(), state, result: body, artifacts, worktree, exit_code }))
}

async fn heartbeat_loop(client: RoomClient, task: TaskId, lease: String, every: Duration, lost: watch::Sender<bool>) {
    loop {
        tokio::time::sleep(every).await;
        if let Err(e) = client.heartbeat(&task, &lease).await {
            if matches!(e.code(), Some("stale_lease" | "not_claimed" | "not_claimer")) {
                let _ = lost.send(true);
                return;
            }
            // Network hiccup: try again next tick; the lease outlives a few missed beats.
        }
    }
}

struct Executed {
    state: TaskState,
    body: String,
    artifacts: Vec<ArtifactId>,
    exit_code: Option<i32>,
}

/// Unregisters the runner session however the run ends.
pub(crate) struct SessionGuard<'a> {
    pub(crate) registry: &'a RoomRegistry,
    pub(crate) secret: String,
}

impl Drop for SessionGuard<'_> {
    fn drop(&mut self) {
        self.registry.unregister_runner_session(&self.secret);
    }
}

/// Aborts a spawned task when dropped.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs `sh -c command` in its own process group with the output discarded, bounded by `max_run`.
/// Shares the group handling of `execute` (TERM then KILL of everything left in the group, kill on
/// drop and on timeout) for runs that only matter through their side effects (the answer run).
pub(crate) async fn run_shell(command: &str, cwd: &Path, envs: &[(&str, String)], max_run: Duration) -> Result<()> {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(command).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().context("AI 를 실행하지 못했습니다")?;
    let mut group = GroupGuard(if cfg!(unix) { child.id() } else { None });
    tokio::select! {
        s = child.wait() => drop(s.context("AI 프로세스를 기다리지 못했습니다")?),
        _ = tokio::time::sleep(max_run) => {
            group.kill();
            let _ = child.start_kill();
            match tokio::time::timeout(KILL_WAIT, child.wait()).await {
                Ok(s) => drop(s.context("AI 프로세스를 기다리지 못했습니다")?),
                Err(_) => return Err(anyhow!("AI 를 멈추려 했지만 프로세스가 {}초 안에 끝나지 않았습니다.", KILL_WAIT.as_secs())),
            }
        }
    }
    group.term();
    tokio::time::sleep(Duration::from_millis(50)).await;
    group.kill();
    Ok(())
}

/// Sends a signal to a whole process group (the AI runs in its own group).
fn signal_group(pgid: u32, sig: &str) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args([format!("-{sig}"), format!("-{pgid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    let _ = (pgid, sig);
}

/// Kills the AI's process group when dropped: normal end, timeout, lost lease, an early error or
/// a cancelled `run_task` future. `kill_on_drop` alone would only reach `sh`.
struct GroupGuard(Option<u32>);

impl GroupGuard {
    fn term(&self) {
        if let Some(p) = self.0 {
            signal_group(p, "TERM");
        }
    }
    fn kill(&mut self) {
        if let Some(p) = self.0.take() {
            signal_group(p, "KILL");
        }
    }
}

impl Drop for GroupGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

/// What the stdout/stderr readers found; shared so it survives the readers being cut off.
#[derive(Default)]
struct Output {
    final_msg: Option<String>,
    reported_failure: bool,
    stderr_tail: std::collections::VecDeque<String>,
}

/// How long to wait for stdout/stderr to close after the AI exits and its group was signalled.
const READER_GRACE: Duration = Duration::from_secs(3);

/// Run files (prompt, MCP config, CODEX_HOME) live outside the worktree and are removed after.
pub(crate) struct RunFiles(pub(crate) PathBuf);

impl Drop for RunFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).with_context(|| format!("{} 를 쓰지 못했습니다", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// A `CODEX_HOME` holding only our MCP server, with the user's codex login linked in.
pub(crate) fn prepare_codex_home(dir: &Path, user_home: &Path, inv: &Invocation) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    write_private(&dir.join("config.toml"), &codex_mcp_config(&inv.mcp_url, &inv.session))?;
    let real = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| user_home.join(".codex"));
    let auth = real.join("auth.json");
    if auth.exists() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&auth, dir.join("auth.json"))?;
        #[cfg(not(unix))]
        std::fs::copy(&auth, dir.join("auth.json"))?;
    }
    Ok(())
}

async fn execute(
    cap: &CapabilityCfg,
    task: &TaskView,
    client: &RoomClient,
    ctx: &RunContext,
    mut lost: watch::Receiver<bool>,
    worktree_out: &mut Option<Worktree>,
) -> Result<Executed> {
    let lending = cap.kind == CapabilityKind::Lending;
    let runtime = ctx.agent.runtime.as_str();
    let files = RunFiles(ctx.home.join("runs").join(task.id.as_str()));
    std::fs::create_dir_all(&files.0).with_context(|| format!("{} 를 만들지 못했습니다", files.0.display()))?;

    let run_dir = if lending {
        std::fs::create_dir_all(&cap.workdir).with_context(|| format!("{} 를 만들지 못했습니다", cap.workdir.display()))?;
        cap.workdir.clone()
    } else {
        let wt = worktree::create(&cap.workdir, &ctx.home, &task.id).map_err(|e| anyhow!("작업 복사본(git worktree)을 만들지 못했습니다: {e:#}"))?;
        let dir = wt.workdir.clone();
        *worktree_out = Some(wt);
        dir
    };
    let out_dir = run_dir.join(OUT_DIR);
    let in_dir = run_dir.join(IN_DIR);
    if lending {
        // The lending folder is reused: start each task with empty output and download folders.
        let _ = std::fs::remove_dir_all(&out_dir);
        let _ = std::fs::remove_dir_all(&in_dir);
    }
    std::fs::create_dir_all(&out_dir)?;
    std::fs::create_dir_all(&in_dir)?;

    let prompt = build_prompt(task, task.autonomy.min(cap.autonomy), &run_dir, lending);
    let prompt_file = files.0.join("prompt.md");
    write_private(&prompt_file, &prompt)?;

    // Downloads land inside the workdir (`agent-room-in/`, git-excluded), where the AI may read.
    let secret = ctx.registry.register_runner_session_in(&task.id, RunnerSide::Claimer, Some(in_dir.clone()));
    let _session = SessionGuard { registry: &ctx.registry, secret: secret.clone() };
    let session = runner_session_header(&task.id, &secret);
    let mcp_config = files.0.join("mcp.json");
    write_private(&mcp_config, &claude_mcp_config(&ctx.mcp_url, &session))?;
    let inv = Invocation {
        prompt_file: prompt_file.display().to_string(),
        workdir: run_dir.display().to_string(),
        mcp_url: ctx.mcp_url.clone(),
        session: session.clone(),
        mcp_config: mcp_config.display().to_string(),
    };
    let template = ctx
        .agent
        .command_template
        .clone()
        .or_else(|| builtin_template(runtime, lending, &ctx.home))
        .with_context(|| format!("runtime '{runtime}' 에 실행 명령(command_template)이 없습니다"))?;
    let command = render_command(&template, &inv);

    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg(&command)
        .current_dir(&run_dir)
        .env("AGENT_ROOM_TASK_ID", task.id.as_str())
        .env("AGENT_ROOM_MCP_URL", &ctx.mcp_url)
        .env("AGENT_ROOM_SESSION", &session)
        .env("AGENT_ROOM_OUT", &out_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if runtime == "codex" {
        let codex_home = files.0.join("codex-home");
        prepare_codex_home(&codex_home, &ctx.user_home, &inv)?;
        cmd.env("CODEX_HOME", &codex_home);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().context("AI 를 실행하지 못했습니다")?;
    let mut group = GroupGuard(if cfg!(unix) { child.id() } else { None });

    // Live worklog: parse stdout, redact, flush every `worklog_interval`.
    let pending: Arc<Mutex<Vec<WorklogEntry>>> = Arc::default();
    // Stopped by signal, never aborted mid-post: an aborted post would drop the batch it took.
    let (stop_flush, mut flush_stopped) = watch::channel(false);
    let mut flusher = {
        let (pending, client, id, every) = (pending.clone(), client.clone(), task.id.clone(), ctx.worklog_interval);
        AbortOnDrop(tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(every) => flush(&pending, &client, &id).await,
                    _ = flush_stopped.changed() => return,
                }
            }
        }))
    };
    let output: Arc<Mutex<Output>> = Arc::default();
    let stdout = child.stdout.take().context("stdout")?;
    let mut reader = {
        let (pending, output, runtime) = (pending.clone(), output.clone(), runtime.to_string());
        AbortOnDrop(tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let entries = parse_line(&runtime, &line);
                if !entries.is_empty() {
                    pending.lock().unwrap().extend(entries.into_iter().map(|mut e| {
                        e.text = redact(&e.text);
                        e
                    }));
                }
                let mut out = output.lock().unwrap();
                if let Some(m) = final_message(&runtime, std::slice::from_ref(&line)) {
                    out.final_msg = Some(m);
                }
                out.reported_failure |= reported_error(&runtime, std::slice::from_ref(&line));
            }
        }))
    };
    let stderr = child.stderr.take().context("stderr")?;
    let mut err_reader = {
        let output = output.clone();
        AbortOnDrop(tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let tail = &mut output.lock().unwrap().stderr_tail;
                if tail.len() == 20 {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }))
    };

    let max_run = ctx.max_run.unwrap_or(Duration::from_secs(u64::from(cap.max_minutes) * 60));
    let mut timed_out = false;
    let status = tokio::select! {
        s = child.wait() => s.context("AI 프로세스를 기다리지 못했습니다")?,
        _ = async { let _ = lost.wait_for(|l| *l).await; } => {
            group.kill();
            return Err(anyhow!("방 서버가 이 작업의 점유를 풀었습니다 (작업 중 신호가 끊김). AI 실행을 멈췄습니다."));
        }
        _ = tokio::time::sleep(max_run) => {
            timed_out = true;
            group.kill();
            // The group kill misses a child that left the group; kill it directly and never wait unboundedly.
            let _ = child.start_kill();
            match tokio::time::timeout(KILL_WAIT, child.wait()).await {
                Ok(s) => s.context("AI 프로세스를 기다리지 못했습니다")?,
                Err(_) => return Err(anyhow!("작업 시간이 지나 AI 를 멈추려 했지만 프로세스가 {}초 안에 끝나지 않았습니다.", KILL_WAIT.as_secs())),
            }
        }
    };
    // Whatever the AI left running in its group (a dev server, `cmd &`) still holds the pipes:
    // ask it to stop, give the readers a moment, then kill the group and stop waiting.
    group.term();
    let _ = tokio::time::timeout(READER_GRACE, async {
        let _ = (&mut reader.0).await;
        let _ = (&mut err_reader.0).await;
    })
    .await;
    group.kill();
    drop((reader, err_reader));
    let (final_msg, reported_failure, stderr_tail) = {
        let mut o = output.lock().unwrap();
        (o.final_msg.take(), o.reported_failure, std::mem::take(&mut o.stderr_tail).into_iter().collect::<Vec<_>>().join("\n"))
    };
    let _ = stop_flush.send(true);
    let _ = (&mut flusher.0).await;

    // The AI's own entries go first, in their own batch, so the `changes` entry below cannot make
    // a host that does not know it yet reject them too.
    flush(&pending, client, &task.id).await;
    let mut patch_artifact = None;
    if let Some(wt) = worktree_out.as_ref() {
        let (entry, patch) = changes_entry(client, &task.id, wt).await;
        patch_artifact = patch;
        if let Some(entry) = entry {
            if client.post_worklog(&task.id, std::slice::from_ref(&entry)).await.is_err() {
                // An older host rejects the new kind: keep the text as a note.
                pending.lock().unwrap().push(WorklogEntry { kind: WorklogKind::Note, ..entry });
            }
        }
    }
    flush(&pending, client, &task.id).await;

    let (mut artifacts, upload_errors) = upload_outputs(client, &task.id, &out_dir).await;
    artifacts.extend(patch_artifact);

    let exit_code = status.code();
    let (state, mut body) = if timed_out {
        (TaskState::Failed, format!("작업 시간이 {}분을 넘어 중단했습니다.", cap.max_minutes))
    } else if status.success() && !reported_failure {
        (TaskState::Done, final_msg.unwrap_or_else(|| "작업을 마쳤습니다. (AI 가 최종 답변을 남기지 않았습니다.)".into()))
    } else {
        let code = exit_code.map_or_else(|| "신호로 종료".to_string(), |c| format!("종료 코드 {c}"));
        let mut b = format!("AI 실행이 실패했습니다 ({code}).");
        if let Some(m) = final_msg.filter(|m| !m.trim().is_empty()) {
            b.push_str(&format!("\n\nAI 의 마지막 답변:\n{m}"));
        }
        if !stderr_tail.trim().is_empty() {
            b.push_str(&format!("\n\n오류 출력(마지막 부분):\n{stderr_tail}"));
        }
        (TaskState::Failed, b)
    };
    if !upload_errors.is_empty() {
        body.push_str(&format!("\n\n결과물을 올리지 못했습니다:\n{}", upload_errors.join("\n")));
    }
    Ok(Executed { state, body, artifacts, exit_code })
}

/// The `changes` worklog entry for a code run (spec §12.4.1) and the id of the uploaded patch.
/// `None` entry when the run changed nothing.
async fn changes_entry(client: &RoomClient, task: &TaskId, wt: &Worktree) -> (Option<WorklogEntry>, Option<ArtifactId>) {
    let wt_owned = wt.clone();
    let collected = tokio::task::spawn_blocking(move || changes::collect(&wt_owned)).await.unwrap_or_else(|e| Err(anyhow!("{e}")));
    let c = match collected {
        Ok(Some(c)) => c,
        Ok(None) => return (None, None),
        Err(e) => {
            let text = redact(&format!("변경 내용을 확인하지 못했습니다: {e:#}"));
            return (Some(WorklogEntry { at: now_ms(), kind: WorklogKind::Note, text }), None);
        }
    };
    let (bytes, truncated) = changes::patch_bytes(&c.patch);
    let (patch, id) = match client.upload_artifact(Some(task), &changes::patch_file_name(task), bytes).await {
        Ok(id) => (changes::PatchRef::Uploaded { id: id.clone(), truncated }, Some(id)),
        Err(e) => (changes::PatchRef::Failed(redact(&e.to_string())), None),
    };
    (Some(WorklogEntry { at: now_ms(), kind: WorklogKind::Changes, text: changes::summary_text(&c, &patch) }), id)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

async fn flush(pending: &Mutex<Vec<WorklogEntry>>, client: &RoomClient, task: &TaskId) {
    let batch = std::mem::take(&mut *pending.lock().unwrap());
    if batch.is_empty() {
        return;
    }
    if client.post_worklog(task, &batch).await.is_err() {
        // Keep them for the next tick (put back in front, order preserved).
        let mut p = pending.lock().unwrap();
        let newer = std::mem::replace(&mut *p, batch);
        p.extend(newer);
    }
}

/// Regular files under the output folder, uploaded with the task id. Symlinks are skipped so an
/// AI cannot point one at a file outside its folder.
async fn upload_outputs(client: &RoomClient, task: &TaskId, out_dir: &Path) -> (Vec<ArtifactId>, Vec<String>) {
    let mut files = Vec::new();
    collect_files(out_dir, &mut files);
    files.sort();
    let (mut ids, mut errors) = (Vec::new(), Vec::new());
    for f in files {
        match client.upload_artifact_file(Some(task), &f).await {
            Ok(id) => ids.push(id),
            Err(e) => errors.push(format!("{}: {e}", f.strip_prefix(out_dir).unwrap_or(&f).display())),
        }
    }
    (ids, errors)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
        if meta.is_dir() {
            collect_files(&e.path(), out);
        } else if meta.is_file() {
            out.push(e.path());
        }
    }
}
