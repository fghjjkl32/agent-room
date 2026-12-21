//! Runner: takes tasks for this PC's agents and runs a local AI on them (spec §7.4, §7.6, §12).

pub mod answer;
pub mod changes;
pub mod config;
pub mod exec;
pub mod git;
pub mod lending;
pub mod pr;
pub mod prompt;
pub mod sandbox;
pub mod screen;
pub mod secrets;
pub mod worklog;
pub mod workspace;
pub mod worktree;

pub use changes::patch_artifact_id;
pub use answer::{answer_question, builtin_answer_template, handle_event, AnswerCfg, AnswerOutcome, AnswerTracker, HumanNeeded, DEFAULT_ANSWER};
pub use config::{capability_info, expand_tilde, parse_rules, repo_of, AccessCfg, AgentCfg, CapabilityCfg, CapabilityKind, PrivacyCfg, RunnerConfig};
pub use exec::{
    builtin_template, claude_deny_rules, claude_mcp_config, has_builtin_template, codex_mcp_config, claude_login_env, no_sandbox, preflight, render_command, resolve_ai_command, run_task, scope_block, shell_quote, sweep_lending_dirs, windows_refusal, Invocation, PostRun,
    RunContext, RunDir, RunOutcome, RunReport, AI_ENV, CLAUDE_ISOLATION, CLAUDE_TOKEN_FILE, MISSING_CLAUDE_LOGIN, WINDOWS_SEND_ONLY,
};
pub use git::{default_branch, detect_host, GitHost};
pub use lending::{can_accept, LendingUsage};
pub use pr::{open_pr, ApiBases, CredsSource, HostCreds, HostKind, KeychainCreds, PrPostRun, StaticCreds, MISSING_CREDS_MESSAGE};
pub use prompt::{build_prompt, build_prompt_with, IN_DIR, OUT_DIR};
pub use worklog::{final_message, parse_events, parse_line, redact};
pub use workspace::{discard_workspace, finish_workspace, run_workspace_item};
pub use worktree::Worktree;
