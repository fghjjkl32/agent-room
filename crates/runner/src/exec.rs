//! Running one task (spec §7.4): pre-claim scope and limit checks, claim with a lease, heartbeat,
//! worktree or lending folder, prompt, AI process with a runner-only MCP session, live worklog,
//! artifacts, finish. A task that was claimed always ends `Done` or `Failed` on the host.

use crate::changes;
use crate::config::{repo_of, AgentCfg, CapabilityCfg, CapabilityKind, PrivacyCfg};
use crate::lending::LendingUsage;
use crate::prompt::{build_prompt_with, IN_DIR, OUT_DIR};
use crate::sandbox::{self, SandboxSpec};
use crate::worklog::{final_message, parse_line, redact, reported_error, PathScrub};
use crate::worktree::{self, Worktree};
use anyhow::{anyhow, Context, Result};
use mcp::{runner_session_header, RoomRegistry, RunnerSide};
use member::{MemberError, RoomClient};
use proto::{scope_allows, AgentId, ArtifactId, ScopeRule, TaskId, TaskState, TaskView, WorklogEntry, WorklogKind};
use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::watch;

/// Shared-workspace runs flush their worklog at least this often (decision 16, R15).
const WORKSPACE_WORKLOG_MAX: Duration = Duration::from_secs(2);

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
    let mut paths: Vec<String> = ["mcp-token", "rooms.json", "runner.toml", "lending-usage.json", "claude-token", "tokens/**", "runs/**", "host/**"]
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
        // Code runs keep the repo's own settings (`project`: its CLAUDE.md and rules) but never the
        // owner's user or local settings; lending runs load none.
        ("claude", false) => Some(format!(
            r#"claude -p "$(cat {{prompt_file}})" --output-format stream-json --verbose --mcp-config {{mcp_config}} --strict-mcp-config {CLAUDE_ISOLATION} project {CLAUDE_GIT_TOOLS} --disallowedTools {deny} --permission-mode acceptEdits"#
        )),
        ("claude", true) => Some(format!(
            r#"claude -p "$(cat {{prompt_file}})" --output-format stream-json --verbose --mcp-config {{mcp_config}} --strict-mcp-config {CLAUDE_ISOLATION} '' --permission-mode acceptEdits --disallowedTools Bash {deny}"#
        )),
        // MCP comes from the generated CODEX_HOME (see `codex_mcp_config`). Codex's own Seatbelt
        // sandbox cannot start inside ours (macOS refuses a nested `sandbox_apply`), so it runs
        // with its sandbox off and our profile (`sandbox`) is the wall: no personal data, no
        // Agent Room secrets, writes only in the run's folders.
        ("codex", false) => Some(r#"codex exec --json --cd {workdir} --sandbox danger-full-access "$(cat {prompt_file})""#.into()),
        _ => None,
    }
}

/// Claude flags that keep the owner's own Claude setup out of a run (verified with Claude Code
/// 2.1.352, spec §12.6): no saved session on disk, and `--setting-sources` followed by the sources
/// to load (the template appends `project` or `''`). `--strict-mcp-config` (in the templates)
/// already drops the owner's MCP servers and claude.ai connectors; `ENABLE_CLAUDEAI_MCP_SERVERS`
/// (see [`AI_ENV`]) turns the connectors off as well.
pub const CLAUDE_ISOLATION: &str = "--no-session-persistence --setting-sources";

/// Environment for every AI process: claude.ai connectors off (Claude Code docs: same effect as
/// `disableClaudeAiConnectors`), and commits unsigned (signing keys live in `~/.gnupg` / `~/.ssh`,
/// which the sandbox closes) via git's `GIT_CONFIG_COUNT` variables.
pub const AI_ENV: [(&str, &str); 4] = [("ENABLE_CLAUDEAI_MCP_SERVERS", "false"), ("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "commit.gpgsign"), ("GIT_CONFIG_VALUE_0", "false")];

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
    /// Waits between `finish` attempts when the host cannot be reached or answers 5xx/408/429.
    /// Default 8, 16, 32, 64 s (5 attempts over about 2 minutes).
    pub finish_retry: Vec<Duration>,
    /// `[privacy]` of runner.toml.
    pub privacy: PrivacyCfg,
    /// `sandbox-exec`, or `None` where it is missing (then runs are refused unless
    /// `privacy.unsafe_no_sandbox`). Default: [`sandbox::available`].
    pub sandbox_exec: Option<PathBuf>,
    /// Notified to make the heartbeat beat now instead of at its next tick (shared workspaces:
    /// the owner stopped the item, and the next beat answers `stale_lease`). Default `None`.
    /// Wake it with `notify_one` (it keeps a permit when the heartbeat is not waiting at that
    /// moment), never `notify_waiters` (lost when the heartbeat is mid-request).
    pub heartbeat_wake: Option<Arc<tokio::sync::Notify>>,
}

impl RunContext {
    pub fn new(home: PathBuf, registry: Arc<RoomRegistry>, mcp_url: String, agent: AgentCfg, agent_id: AgentId) -> RunContext {
        let user_home = proto::user_home();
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
            finish_retry: [8, 16, 32, 64].map(Duration::from_secs).to_vec(),
            privacy: PrivacyCfg::default(),
            sandbox_exec: sandbox::available(),
            heartbeat_wake: None,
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
    /// Set when the request was declined without running an AI (it asked for the owner's
    /// personal data, spec §12.6): the reason, also sent to the requester.
    pub declined: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // one value per run; boxing buys nothing here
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

/// Checks every run needs before a task is claimed: a safe task id, the scope rules, the OS
/// sandbox and a Claude login. `Some(reason)` means the task must not be claimed now.
pub async fn preflight(cap: &CapabilityCfg, task: &TaskView, client: &RoomClient, ctx: &RunContext) -> Option<String> {
    // The id becomes a folder name, a branch name and a recursive-delete target.
    if !proto::is_safe_id(task.id.as_str()) {
        return Some(format!("작업 id {:?} 가 올바르지 않아 가져오지 않았습니다.", task.id.as_str()));
    }
    if let Some(reason) = scope_block(cap, client, ctx).await {
        return Some(reason);
    }
    if let Some(reason) = no_sandbox(ctx.sandbox_exec.as_deref(), &ctx.privacy) {
        return Some(reason);
    }
    claude_login_env(&ctx.home, &ctx.agent).err()
}

/// Where `execute` runs the AI.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // one value per run (Windows paths are larger: the lint fires there)
pub enum RunDir {
    /// A fresh worktree per code task (or a lending folder), made by `execute`.
    PerTask,
    /// A shared workspace's worktree, opened and reset by the caller and never created or removed
    /// here; the runner commits what the AI left with `commit_message` (R11).
    Workspace { wt: Worktree, prompt: String, commit_message: String },
}

/// Claims and runs one task. `Skipped` means nothing was claimed. Once claimed, the task is
/// always finished: `Failed` with a reason for any error (worktree, spawn, nonzero exit, ...).
/// Returns `Err` only when the final `finish` call itself fails (e.g. the lease was lost and the
/// host already requeued the task).
pub async fn run_task(cap: &CapabilityCfg, task: &TaskView, client: &RoomClient, ctx: &RunContext) -> Result<RunOutcome> {
    if let Some(reason) = preflight(cap, task, client, ctx).await {
        return Ok(RunOutcome::Skipped { reason });
    }
    // A request for the owner's personal data is declined before any AI sees it.
    if let Some(reason) = crate::screen::decline_reason(&task.body) {
        return decline(task, client, ctx, reason).await;
    }
    let lending = cap.kind == CapabilityKind::Lending;
    // One lending run per lending folder at a time (spec §7.6), held until the run is finished.
    let _slot = if lending {
        match LendingSlot::take(&cap.workdir) {
            Some(s) => Some(s),
            None => return Ok(RunOutcome::Skipped { reason: format!("빌려주기 폴더 {} 에서 다른 작업이 실행 중이라 기다립니다.", cap.workdir.display()) }),
        }
    } else {
        None
    };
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
    let heartbeat = spawn_heartbeat(client, task, &lease, ctx, lost_tx);

    let mut worktree = None;
    let run = execute(cap, task, client, ctx, lost_rx, RunDir::PerTask, &mut worktree).await;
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
    let body = redact(&body);
    // The heartbeat keeps the lease alive while `finish` is retried; otherwise a host that was
    // briefly unreachable would requeue the task and the whole run would happen again.
    let finished = finish_with_retry(&ctx.finish_retry, || client.finish(&task.id, state, &body, &lease)).await;
    let finished = match finished {
        Err(e) if e.code() == Some("not_claimed") || e.code() == Some("stale_lease") => {
            // An earlier attempt may have reached the host even though its answer was lost.
            match client.task(&task.id).await {
                Ok(t) if t.state == state && t.result.as_deref() == Some(body.as_str()) => Ok(()),
                _ => Err(e),
            }
        }
        other => other,
    };
    drop(heartbeat);
    finished.context("작업 완료를 방 서버에 알리지 못했습니다")?;
    Ok(RunOutcome::Finished(RunReport { task_id: task.id.clone(), state, result: body, artifacts, worktree, exit_code, declined: None }))
}

/// Why a Windows PC never runs a colleague's request (spec: fail closed on Windows).
pub const WINDOWS_SEND_ONLY: &str = "이 Windows PC 는 동료의 요청을 실행하지 않습니다. Windows 에는 아직 AI 가 PC 주인의 개인 정보(메신저, 메일, 브라우저, 자격 증명 관리자, 개인 문서)를 읽지 못하게 막는 운영체제 격리가 없어서, 방에 요청을 보내고 결과를 받는 것만 할 수 있습니다. 동료의 일을 받으려면 macOS PC 를 쓰세요.";

/// [`WINDOWS_SEND_ONLY`], noting that `[privacy] unsafe_no_sandbox` was set and is ignored.
pub fn windows_refusal(unsafe_no_sandbox: bool) -> String {
    if unsafe_no_sandbox {
        format!("{WINDOWS_SEND_ONLY} runner.toml 의 [privacy] unsafe_no_sandbox = true 는 Windows 에서 적용하지 않습니다.")
    } else {
        WINDOWS_SEND_ONLY.to_string()
    }
}

/// Why no AI may run on this PC right now (fail closed): always on Windows (even with
/// `[privacy] unsafe_no_sandbox`); elsewhere when `sandbox-exec` is missing and the owner did not
/// choose `unsafe_no_sandbox`.
pub fn no_sandbox(sandbox_exec: Option<&Path>, privacy: &PrivacyCfg) -> Option<String> {
    if cfg!(windows) {
        return Some(windows_refusal(privacy.unsafe_no_sandbox));
    }
    (sandbox_exec.is_none() && !privacy.unsafe_no_sandbox).then(|| {
        "이 PC 에서는 AI 를 운영체제 격리(macOS sandbox-exec) 안에서 실행할 수 없어 작업을 받지 않습니다. 개인 정보 보호 없이 실행하려면 runner.toml 의 [privacy] 에 unsafe_no_sandbox = true 를 적어야 합니다 (권장하지 않음).".to_string()
    })
}

/// Claims the task and finishes it `Failed` with `reason` (no AI runs, no folder is made).
pub(crate) async fn decline(task: &TaskView, client: &RoomClient, ctx: &RunContext, reason: String) -> Result<RunOutcome> {
    let lease = match client.claim(&task.id, &ctx.agent_id).await {
        Ok(c) => c.lease_id,
        Err(e) => return Ok(RunOutcome::Skipped { reason: format!("요청을 가져오지 못했습니다: {e}") }),
    };
    finish_with_retry(&ctx.finish_retry, || client.finish(&task.id, TaskState::Failed, &reason, &lease)).await.context("작업 완료를 방 서버에 알리지 못했습니다")?;
    Ok(RunOutcome::Finished(RunReport { task_id: task.id.clone(), state: TaskState::Failed, result: reason.clone(), artifacts: vec![], worktree: None, exit_code: None, declined: Some(reason) }))
}

/// `sandbox-exec -f <profile> sh -c <command>`, or plain `sh -c` when the owner chose to run
/// without the sandbox. The profile is written next to the run's other files.
pub(crate) fn ai_command(command: &str, sandbox_exec: Option<&Path>, profile: &str, profile_file: &Path, envs: &[(String, String)]) -> Result<tokio::process::Command> {
    let mut cmd = match sandbox_exec {
        Some(exe) => {
            write_private(profile_file, profile)?;
            let mut c = tokio::process::Command::new(exe);
            c.arg("-f").arg(profile_file).arg("sh");
            c
        }
        None => tokio::process::Command::new("sh"),
    };
    cmd.arg("-c").arg(command);
    for (k, v) in AI_ENV {
        cmd.env(k, v);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    Ok(cmd)
}

/// Where `sh` finds the command `name`: `command -v` in the same shell and environment (this
/// process's `PATH`) that [`ai_command`] starts the AI with, so the answer matches what a run
/// will execute. `None` when it is not found or is not a file (a shell builtin or function).
/// On Windows (no `sh`): [`find_command`] over `PATH` and `PATHEXT`.
pub fn resolve_ai_command(name: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        return find_command(name, std::env::split_paths(&path), &std::env::var("PATHEXT").unwrap_or_default());
    }
    let out = std::process::Command::new("sh").arg("-c").arg(r#"command -v -- "$1""#).arg("sh").arg(name).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let path = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim_end_matches('\n'));
    (out.status.success() && path.is_absolute() && path.is_file()).then_some(path)
}

/// Windows command search: the first `dir\name` + extension (`pathext`, `;`-separated, default
/// `.COM;.EXE;.BAT;.CMD`) that is a file, folder by folder; a `name` that already ends in one of
/// those extensions is tried as it is first. Relative folders and names with a path are skipped.
pub fn find_command(name: &str, dirs: impl IntoIterator<Item = PathBuf>, pathext: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return None;
    }
    let pathext = if pathext.trim().is_empty() { ".COM;.EXE;.BAT;.CMD" } else { pathext };
    let exts: Vec<String> = pathext.split(';').map(|e| e.trim().to_ascii_lowercase()).filter(|e| e.starts_with('.') && e.len() > 1).collect();
    let lower = name.to_ascii_lowercase();
    let mut names: Vec<String> = Vec::new();
    if exts.iter().any(|e| lower.ends_with(e.as_str())) {
        names.push(name.to_string());
    }
    names.extend(exts.iter().map(|e| format!("{name}{e}")));
    dirs.into_iter()
        .map(|d| PathBuf::from(d.to_string_lossy().trim().trim_matches('"')))
        .filter(|d| d.is_absolute())
        .find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.is_file()))
}

/// Where a runner-launched Claude gets its login (spec §12.6): never from the owner's keychain or
/// `~/.claude` (they also hold MCP tokens and a login that reaches claude.ai connectors), but from
/// a token made with `claude setup-token` (inference only), saved by `agent-room claude-token`.
pub const CLAUDE_TOKEN_FILE: &str = "claude-token";

/// Korean instructions shown when no Claude login is available for runs.
pub const MISSING_CLAUDE_LOGIN: &str = "AI 실행용 Claude 로그인 토큰이 없어 Claude 작업을 받지 않습니다. 개인 정보 보호를 위해 러너가 실행하는 Claude 는 내 키체인 로그인을 쓰지 않습니다. 터미널에서 `agent-room claude-login` 을 실행해 브라우저로 로그인하면 토큰이 저장됩니다. 앱에서는 `내 에이전트 설정 → AI 연결` 에서 연결 프롬프트를 복사해 쓰던 AI 에게 맡길 수 있습니다.";

/// The login environment for an agent's AI: `Ok(Some(..))` sets `CLAUDE_CODE_OAUTH_TOKEN` from
/// `<home>/claude-token`; `Ok(None)` when nothing is needed (not Claude, a login already in the
/// environment, or a custom command); `Err` (Korean) for built-in Claude without any login.
pub fn claude_login_env(agent_room_home: &Path, agent: &AgentCfg) -> std::result::Result<Option<(String, String)>, String> {
    if agent.runtime != "claude" {
        return Ok(None);
    }
    let inherited = ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"].iter().any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()));
    if inherited {
        return Ok(None);
    }
    if let Some(t) = std::fs::read_to_string(agent_room_home.join(CLAUDE_TOKEN_FILE)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        return Ok(Some(("CLAUDE_CODE_OAUTH_TOKEN".into(), t)));
    }
    if agent.command_template.is_some() {
        return Ok(None);
    }
    Err(MISSING_CLAUDE_LOGIN.to_string())
}

/// What a code run may write in the owner's repo: its worktree's own git dir, new objects, and the
/// ref and reflog of its own branch (never hooks or config). Also the folders it reads.
fn git_access(wt: &Worktree) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let common = wt.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]).map(PathBuf::from).unwrap_or_else(|_| wt.git_dir.join("../.."));
    let common = common.canonicalize().unwrap_or(common);
    let top = worktree::git(&wt.source, &["rev-parse", "--show-toplevel"]).map(PathBuf::from).unwrap_or_else(|_| wt.source.clone());
    let refname = format!("refs/heads/{}", wt.branch);
    let files = vec![
        common.join(&refname),
        common.join(format!("{refname}.lock")),
        common.join("logs").join(&refname),
        common.join("logs").join(format!("{refname}.lock")),
    ];
    (vec![wt.git_dir.clone(), common.join("objects")], vec![top, common], files)
}

/// The lease heartbeat of a claimed task, aborted when the returned guard is dropped (so a
/// cancelled run stops renewing the lease). Sets `lost` when the host took the task back.
pub(crate) fn spawn_heartbeat(client: &RoomClient, task: &TaskView, lease: &str, ctx: &RunContext, lost: watch::Sender<bool>) -> AbortOnDrop<()> {
    AbortOnDrop(tokio::spawn(heartbeat_loop(client.clone(), task.id.clone(), lease.to_string(), ctx.heartbeat_interval, ctx.heartbeat_wake.clone(), lost)))
}

async fn heartbeat_loop(client: RoomClient, task: TaskId, lease: String, every: Duration, wake: Option<Arc<tokio::sync::Notify>>, lost: watch::Sender<bool>) {
    loop {
        match &wake {
            Some(w) => tokio::select! {
                _ = tokio::time::sleep(every) => {}
                _ = w.notified() => {}
            },
            None => tokio::time::sleep(every).await,
        }
        if let Err(e) = client.heartbeat(&task, &lease).await {
            if matches!(e.code(), Some("stale_lease" | "not_claimed" | "not_claimer")) {
                let _ = lost.send(true);
                return;
            }
            // Network hiccup: try again next tick; the lease outlives a few missed beats.
        }
    }
}

/// Whether a failed host call is worth repeating: the host was unreachable, or answered 5xx,
/// 408 or 429. Any other answer (409 `stale_lease`, 4xx) is final.
pub(crate) fn transient(e: &MemberError) -> bool {
    match e {
        MemberError::ConnectFailed(_) | MemberError::Protocol(_) => true,
        MemberError::Api { status, .. } => *status >= 500 || *status == 408 || *status == 429,
        _ => false,
    }
}

/// Calls `f` until it succeeds, fails for good, or every wait in `delays` was used
/// (`delays.len() + 1` attempts).
pub(crate) async fn finish_with_retry<F, Fut>(delays: &[Duration], mut f: F) -> std::result::Result<(), MemberError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<(), MemberError>>,
{
    let mut waits = delays.iter();
    loop {
        match f().await {
            Ok(()) => return Ok(()),
            Err(e) if transient(&e) => match waits.next() {
                Some(d) => tokio::time::sleep(*d).await,
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
}

/// Process-wide set of lending folders with a run in progress.
static LENDING_BUSY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// The right to run in one lending folder; released on drop.
struct LendingSlot(PathBuf);

impl LendingSlot {
    fn take(folder: &Path) -> Option<LendingSlot> {
        let key = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let inserted = LENDING_BUSY.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone());
        // Built only when taken: dropping a slot unlocks the set again.
        if inserted {
            Some(LendingSlot(key))
        } else {
            None
        }
    }
}

impl Drop for LendingSlot {
    fn drop(&mut self) {
        LENDING_BUSY.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Marks a per-task lending folder as made by Agent Room (so a leftover one may be replaced).
const LENDING_MARKER: &str = ".agent-room-task";

/// `<lending folder>/<task id>/`, made fresh for one lending run and removed when it ends, so
/// nothing one requester's run wrote is there for the next one. The user's lending folder itself
/// is never removed.
struct LendingRunDir(PathBuf);

impl LendingRunDir {
    fn create(folder: &Path, task: &TaskId) -> Result<LendingRunDir> {
        std::fs::create_dir_all(folder).with_context(|| format!("{} 를 만들지 못했습니다", folder.display()))?;
        let dir = folder.join(task.as_str());
        if std::fs::symlink_metadata(&dir).is_ok() {
            // Left by an earlier attempt at the same task: replace it only if Agent Room made it.
            if !dir.is_dir() || std::fs::symlink_metadata(&dir)?.file_type().is_symlink() || !dir.join(LENDING_MARKER).is_file() {
                return Err(anyhow!("빌려주기 폴더에 이미 {} 가 있어 작업 폴더로 쓸 수 없습니다. 이 폴더를 옮기거나 지운 뒤 다시 시도해 주세요.", dir.display()));
            }
            std::fs::remove_dir_all(&dir).with_context(|| format!("이전 작업 폴더 {} 를 지우지 못했습니다", dir.display()))?;
        }
        std::fs::create_dir(&dir).with_context(|| format!("{} 를 만들지 못했습니다", dir.display()))?;
        std::fs::write(dir.join(LENDING_MARKER), format!("{task}\n{}\n", std::process::id())).with_context(|| format!("{} 를 쓰지 못했습니다", dir.display()))?;
        Ok(LendingRunDir(dir))
    }
}

/// Whether the process that wrote a lending marker (`<task id>\n<pid>\n`) is still running. An
/// unreadable marker or one without a pid counts as not running.
fn marker_owner_alive(marker: &Path) -> bool {
    let Some(pid) = std::fs::read_to_string(marker).ok().and_then(|t| t.lines().nth(1).and_then(|l| l.trim().parse::<u32>().ok())) else {
        return false;
    };
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Removes per-task lending folders left behind (e.g. the app was stopped mid-run): only folders
/// named like a task id that carry Agent Room's marker, never symlinks or the user's own files,
/// and never a folder whose marker names a process that is still running (another `serve` using
/// the same lending folder). Returns what was removed. Call before any lending run starts.
pub fn sweep_lending_dirs(folder: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(rd) = std::fs::read_dir(folder) else { return removed };
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name();
        let ours = name.to_str().is_some_and(proto::is_safe_id)
            && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
            && std::fs::symlink_metadata(path.join(LENDING_MARKER)).is_ok_and(|m| m.is_file())
            && !marker_owner_alive(&path.join(LENDING_MARKER));
        if ours && std::fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

impl Drop for LendingRunDir {
    fn drop(&mut self) {
        // Created by this run; `remove_dir_all` removes a symlink itself, never its target.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Executed {
    pub(crate) state: TaskState,
    pub(crate) body: String,
    pub(crate) artifacts: Vec<ArtifactId>,
    pub(crate) exit_code: Option<i32>,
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
pub(crate) struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs `cmd` (from [`ai_command`]) in its own process group with the output discarded, bounded by `max_run`.
/// A non-zero exit or running out of time is an error (Korean text).
/// Shares the group handling of `execute` (TERM then KILL of everything left in the group, kill on
/// drop and on timeout) for runs that only matter through their side effects (the answer run).
pub(crate) async fn run_shell(mut cmd: tokio::process::Command, cwd: &Path, envs: &[(&str, String)], max_run: Duration) -> Result<()> {
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().context("AI 를 실행하지 못했습니다")?;
    let mut group = GroupGuard(if cfg!(unix) { child.id() } else { None });
    let status = tokio::select! {
        s = child.wait() => Some(s.context("AI 프로세스를 기다리지 못했습니다")?),
        _ = tokio::time::sleep(max_run) => {
            group.kill();
            let _ = child.start_kill();
            match tokio::time::timeout(KILL_WAIT, child.wait()).await {
                Ok(s) => drop(s.context("AI 프로세스를 기다리지 못했습니다")?),
                Err(_) => return Err(anyhow!("AI 를 멈추려 했지만 프로세스가 {}초 안에 끝나지 않았습니다.", KILL_WAIT.as_secs())),
            }
            None
        }
    };
    group.term();
    tokio::time::sleep(Duration::from_millis(50)).await;
    group.kill();
    match status {
        None => Err(anyhow!("AI 가 제한 시간({}초) 안에 끝나지 않아 멈췄습니다.", max_run.as_secs())),
        Some(s) if !s.success() => {
            let code = s.code().map_or_else(|| "신호로 종료".to_string(), |c| format!("종료 코드 {c}"));
            let hint = if s.code() == Some(127) { " 실행 명령을 찾지 못했을 수 있습니다 (AI 가 설치되어 있는지 확인해 주세요)." } else { "" };
            Err(anyhow!("AI 실행이 실패했습니다 ({code}).{hint}"))
        }
        Some(_) => Ok(()),
    }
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

/// Runs the AI on one claimed task in the folder `dir` names. `PerTask` makes a worktree (or a
/// lending folder) and hands the worktree back in `worktree_out`; `Workspace` uses the given
/// worktree (also put in `worktree_out`), prompt and commit message, always commits what the AI
/// left after a successful run, flushes the worklog at least every 2 s (R15) and leaves the
/// changes report to its caller.
pub(crate) async fn execute(
    cap: &CapabilityCfg,
    task: &TaskView,
    client: &RoomClient,
    ctx: &RunContext,
    mut lost: watch::Receiver<bool>,
    dir: RunDir,
    worktree_out: &mut Option<Worktree>,
) -> Result<Executed> {
    let (workspace, ws_prompt) = match dir {
        RunDir::PerTask => (None, None),
        RunDir::Workspace { wt, prompt, commit_message } => {
            *worktree_out = Some(wt);
            (Some(commit_message), Some(prompt))
        }
    };
    let lending = cap.kind == CapabilityKind::Lending && workspace.is_none();
    let runtime = ctx.agent.runtime.as_str();
    let files = RunFiles(ctx.home.join("runs").join(task.id.as_str()));
    std::fs::create_dir_all(&files.0).with_context(|| format!("{} 를 만들지 못했습니다", files.0.display()))?;

    let mut _lending_dir = None;
    let run_dir = if let (true, Some(wt)) = (workspace.is_some(), worktree_out.as_ref()) {
        wt.workdir.clone()
    } else if lending {
        let d = LendingRunDir::create(&cap.workdir, &task.id)?;
        let dir = d.0.clone();
        _lending_dir = Some(d);
        dir
    } else {
        let wt = worktree::create(&cap.workdir, &ctx.home, &task.id).map_err(|e| anyhow!("작업 복사본(git worktree)을 만들지 못했습니다: {e:#}"))?;
        let dir = wt.workdir.clone();
        *worktree_out = Some(wt);
        dir
    };
    let out_dir = run_dir.join(OUT_DIR);
    let in_dir = run_dir.join(IN_DIR);
    if workspace.is_some() {
        // The shared worktree keeps these git-excluded folders across items: start each item
        // empty, so an item never uploads or reads what an earlier one left.
        for d in [&out_dir, &in_dir] {
            if std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()) {
                std::fs::remove_dir_all(d).with_context(|| format!("{} 를 비우지 못했습니다", d.display()))?;
            } else if std::fs::symlink_metadata(d).is_ok() {
                std::fs::remove_file(d).with_context(|| format!("{} 를 지우지 못했습니다", d.display()))?;
            }
        }
    }
    std::fs::create_dir_all(&out_dir)?;
    std::fs::create_dir_all(&in_dir)?;

    // Codex's workspace-write sandbox cannot write the main repo's `.git`, so it cannot commit in
    // a linked worktree: the runner commits for it after the run.
    let runner_commits = workspace.is_some() || (runtime == "codex" && !lending);
    let prompt = ws_prompt.unwrap_or_else(|| build_prompt_with(task, task.autonomy.min(cap.autonomy), &run_dir, lending, runner_commits));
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

    let mut envs = sandbox::run_env(&files.0).context("실행용 임시 폴더를 만들지 못했습니다")?;
    envs.extend(claude_login_env(&ctx.home, &ctx.agent).map_err(|e| anyhow!(e))?);
    // Self-writing SDKs (Flutter) run from a per-run clone, never from the owner's copy.
    let (sdk_env, sdk_dirs, sdk_note) = if ctx.sandbox_exec.is_some() && sandbox::is_dart_project(&run_dir) { sandbox::clone_sdks(&files.0, &std::env::var("PATH").unwrap_or_default()) } else { (vec![], vec![], None) };
    envs.extend(sdk_env);
    if let Some(note) = sdk_note {
        write_private(&prompt_file, &format!("{prompt}\n\n{note}\n"))?;
    }
    let mut spec = SandboxSpec {
        user_home: ctx.user_home.clone(),
        agent_room_home: ctx.home.clone(),
        read_write: vec![run_dir.clone(), files.0.clone()],
        tmp_dir: Some(files.0.join("tmp")),
        local_ports: sandbox::local_port(&ctx.mcp_url).into_iter().collect(),
        privacy: ctx.privacy.clone(),
        ..SandboxSpec::default()
    };
    spec.read_write.extend(sdk_dirs);
    if let Some(wt) = worktree_out.as_ref() {
        let (rw, ro, refs) = git_access(wt);
        spec.read_write.push(wt.path.clone());
        spec.read_write.extend(rw);
        spec.read_only = ro;
        spec.write_files = refs;
    }
    let mut cmd = ai_command(&command, ctx.sandbox_exec.as_deref(), &sandbox::profile(&spec), &files.0.join("sandbox.sb"), &envs)?;
    cmd.current_dir(&run_dir)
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
    // A workspace item's worklog is on every participant's screen: no absolute paths (I3).
    let scrub: Option<Arc<PathScrub>> = match (&workspace, worktree_out.as_ref()) {
        (Some(_), Some(wt)) => Some(Arc::new(PathScrub::new(&wt.path, &[&ctx.user_home, &ctx.home]))),
        _ => None,
    };
    let mut flusher = {
        let every = if workspace.is_some() { ctx.worklog_interval.min(WORKSPACE_WORKLOG_MAX) } else { ctx.worklog_interval };
        let (pending, client, id, scrub) = (pending.clone(), client.clone(), task.id.clone(), scrub.clone());
        AbortOnDrop(tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(every) => flush(&pending, &client, &id, scrub.as_deref()).await,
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

    // Nothing below runs git in the worktree unless it still belongs to the owner's repo.
    if let Some(wt) = worktree_out.as_ref() {
        if let Err(e) = worktree::verify(wt) {
            flush(&pending, client, &task.id, scrub.as_deref()).await;
            return Err(e);
        }
    }

    let ran_ok = !timed_out && status.success() && !reported_failure;
    let mut commit_note = None;
    let mut commit_failed = false;
    if let (true, true, Some(wt)) = (runner_commits, ran_ok, worktree_out.as_ref()) {
        let (wt, message) = (wt.clone(), workspace.clone().unwrap_or_else(|| runner_commit_message(task)));
        let committed = tokio::task::spawn_blocking(move || worktree::commit_all(&wt, &message)).await.unwrap_or_else(|e| Err(anyhow!("{e}")));
        match committed {
            Ok(o) => {
                if o.committed {
                    pending.lock().unwrap().push(WorklogEntry { at: now_ms(), kind: WorklogKind::Note, text: "AI 가 남긴 변경을 앱이 이 작업 브랜치에 커밋했습니다.".into() });
                }
                if !o.held_back.is_empty() {
                    // Ruling: a shared worktree is cleaned before the next item, so there the
                    // held-back files are gone afterwards; the note says so.
                    let where_ = if workspace.is_some() { "커밋하지 않았습니다. 공동 작업 공간에서는 다음 요청을 시작할 때 지워집니다" } else { "커밋하지 않고 작업 복사본에만 남겼습니다" };
                    let note = format!("비밀 값이 들어 있을 수 있는 새 파일은 {where_}:\n{}", held_list(&o.held_back));
                    pending.lock().unwrap().push(WorklogEntry { at: now_ms(), kind: WorklogKind::Note, text: redact(&note) });
                    commit_note = Some(redact(&note));
                }
            }
            Err(e) => {
                commit_note = Some(redact(&format!("AI 가 남긴 변경을 커밋하지 못했습니다: {e:#}")));
                // In a shared workspace uncommitted work is undone before the next item, so an
                // item whose changes could not be committed has not been done.
                commit_failed = workspace.is_some();
            }
        }
    }

    // The AI's own entries go first, in their own batch, so the `changes` entry below cannot make
    // a host that does not know it yet reject them too.
    flush(&pending, client, &task.id, scrub.as_deref()).await;
    let mut patch_artifact = None;
    if let (None, Some(wt)) = (&workspace, worktree_out.as_ref()) {
        let (entry, patch) = changes_entry(client, &task.id, wt).await;
        patch_artifact = patch;
        if let Some(entry) = entry {
            if client.post_worklog(&task.id, std::slice::from_ref(&entry)).await.is_err() {
                // An older host rejects the new kind: keep the text as a note.
                pending.lock().unwrap().push(WorklogEntry { kind: WorklogKind::Note, ..entry });
            }
        }
    }
    flush(&pending, client, &task.id, scrub.as_deref()).await;

    let (mut artifacts, upload_errors) = upload_outputs(client, &task.id, &out_dir).await;
    artifacts.extend(patch_artifact);

    let exit_code = status.code();
    let (state, mut body) = if commit_failed {
        (TaskState::Failed, "AI 는 작업을 마쳤지만 바뀐 내용을 커밋하지 못해 되돌렸습니다.".to_string())
    } else if timed_out {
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
    if let Some(n) = commit_note {
        body.push_str(&format!("\n\n{n}"));
    }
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

/// `- <path>: <reason>` lines (paths escaped, never contents).
pub(crate) fn held_list(files: &[(String, String)]) -> String {
    files.iter().map(|(p, r)| format!("- {}: {r}", changes::escape_path(p))).collect::<Vec<_>>().join("\n")
}

/// Commit message when the runner commits for the AI: `agent-room: <PR title>` and the task id.
fn runner_commit_message(task: &TaskView) -> String {
    redact(&format!("agent-room: {}\n\nAgent Room 작업 {}", crate::pr::pr_title(task), task.id))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

async fn flush(pending: &Mutex<Vec<WorklogEntry>>, client: &RoomClient, task: &TaskId, scrub: Option<&PathScrub>) {
    let mut batch = std::mem::take(&mut *pending.lock().unwrap());
    if batch.is_empty() {
        return;
    }
    if let Some(scrub) = scrub {
        for e in &mut batch {
            e.text = scrub.apply(&e.text);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn find_command_tries_pathext_folder_by_folder() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(b.join("dir.exe")).unwrap();
        std::fs::write(a.join("claude"), "").unwrap();
        std::fs::write(a.join("claude.cmd"), "").unwrap();
        std::fs::write(b.join("claude.exe"), "").unwrap();
        std::fs::write(b.join("codex.bat"), "").unwrap();
        std::fs::write(b.join("agent-room.exe"), "").unwrap();
        let dirs = || vec![PathBuf::from("relative"), a.clone(), b.clone()];
        // The extensionless npm shell script is not a Windows command; the first folder wins.
        assert_eq!(find_command("claude", dirs(), ".COM;.EXE;.BAT;.CMD"), Some(a.join("claude.cmd")));
        assert_eq!(find_command("claude", dirs(), ".EXE"), Some(b.join("claude.exe")));
        assert_eq!(find_command("codex", dirs(), ""), Some(b.join("codex.bat")));
        assert_eq!(find_command("agent-room.exe", dirs(), ""), Some(b.join("agent-room.exe")));
        assert_eq!(find_command("gemini", dirs(), ""), None);
        assert_eq!(find_command("dir", dirs(), ""), None, "a folder is not a command");
        assert_eq!(find_command("b/codex", dirs(), ""), None);
        assert_eq!(find_command("", dirs(), ""), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_refuses_runs_even_with_unsafe_no_sandbox() {
        let privacy = PrivacyCfg { unsafe_no_sandbox: true, ..PrivacyCfg::default() };
        let why = no_sandbox(None, &privacy).expect("refused");
        assert!(why.starts_with(WINDOWS_SEND_ONLY) && why.contains("unsafe_no_sandbox"), "{why}");
        assert_eq!(no_sandbox(Some(Path::new("C:\\x")), &PrivacyCfg::default()).as_deref(), Some(WINDOWS_SEND_ONLY));
    }

    #[test]
    fn windows_refusal_mentions_an_ignored_unsafe_setting() {
        assert_eq!(windows_refusal(false), WINDOWS_SEND_ONLY);
        let why = windows_refusal(true);
        assert!(why.starts_with(WINDOWS_SEND_ONLY) && why.contains("unsafe_no_sandbox = true") && why.contains("Windows 에서 적용하지 않습니다"), "{why}");
    }

    #[cfg(unix)]
    #[test]
    fn resolve_ai_command_uses_the_shells_path() {
        let sh = resolve_ai_command("sh").expect("sh is on PATH");
        assert!(sh.is_absolute() && sh.is_file(), "{}", sh.display());
        assert_eq!(resolve_ai_command("agent-room-no-such-command-xyz"), None);
        // Builtins are not files a run could start.
        assert_eq!(resolve_ai_command("cd"), None);
        // The name is an argument, never shell text.
        assert_eq!(resolve_ai_command("sh; echo hi"), None);
    }

    fn api(status: u16, code: &str) -> MemberError {
        MemberError::Api { status, code: code.into() }
    }

    async fn attempts(results: Vec<std::result::Result<(), MemberError>>) -> (std::result::Result<(), MemberError>, usize) {
        let n = AtomicUsize::new(0);
        let results = Mutex::new(results.into_iter());
        let delays = [Duration::from_millis(1); 4];
        let out = finish_with_retry(&delays, || {
            n.fetch_add(1, Ordering::SeqCst);
            let next = results.lock().unwrap().next().unwrap_or(Ok(()));
            async move { next }
        })
        .await;
        (out, n.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn finish_is_retried_after_a_network_error_or_5xx() {
        let (out, n) = attempts(vec![Err(MemberError::ConnectFailed("reset".into())), Ok(())]).await;
        assert!(out.is_ok());
        assert_eq!(n, 2);
        let (out, n) = attempts(vec![Err(api(503, "http_503")), Err(api(429, "http_429")), Err(api(408, "http_408")), Ok(())]).await;
        assert!(out.is_ok());
        assert_eq!(n, 4);
    }

    #[tokio::test]
    async fn finish_gives_up_on_a_final_answer_or_after_five_attempts() {
        let (out, n) = attempts(vec![Err(api(409, "stale_lease")), Ok(())]).await;
        assert_eq!(out.unwrap_err().code(), Some("stale_lease"));
        assert_eq!(n, 1);
        let (out, n) = attempts(vec![Err(MemberError::ConnectFailed("x".into())), Err(api(400, "bad_state"))]).await;
        assert_eq!(out.unwrap_err().code(), Some("bad_state"));
        assert_eq!(n, 2);
        let (out, n) = attempts((0..10).map(|_| Err(api(502, "http_502"))).collect()).await;
        assert_eq!(out.unwrap_err().code(), Some("http_502"));
        assert_eq!(n, 5);
    }

    #[test]
    fn default_finish_retry_spans_about_two_minutes() {
        let ctx = RunContext::new("/h".into(), Arc::new(RoomRegistry::new("t")), "u".into(), AgentCfg { name: "a".into(), runtime: "claude".into(), command_template: None, capability: vec![] }, AgentId("x".into()));
        let total: Duration = ctx.finish_retry.iter().sum();
        assert_eq!(ctx.finish_retry.len() + 1, 5);
        assert!(total >= Duration::from_secs(100) && total <= Duration::from_secs(150), "{total:?}");
    }
}
