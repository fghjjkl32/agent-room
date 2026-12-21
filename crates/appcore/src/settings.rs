//! The "내 에이전트" screen: `runner.toml` editing (R15), the Claude run token (R12) and the MCP
//! connection text (spec addendum §5.6).

use crate::{AgentSettings, AgentSettingsAgent, AppError, CapabilitySettings, SaveResult};
use runner::RunnerConfig;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// `runner.toml` as the app edits it. `privacy` is carried through untouched; `workdir` stays as
/// written (with `~`). Unknown keys are dropped on save (the previous file is kept as `.bak`).
#[derive(Serialize, Deserialize, Default, Debug)]
struct RunnerToml {
    #[serde(default)]
    access: AccessToml,
    #[serde(default, skip_serializing_if = "toml::Table::is_empty")]
    privacy: toml::Table,
    #[serde(default)]
    agent: Vec<AgentToml>,
}

#[derive(Serialize, Deserialize, Default, Debug)]
struct AccessToml {
    #[serde(default)]
    allow: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug)]
struct AgentToml {
    #[serde(default)]
    name: String,
    #[serde(default)]
    runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command_template: Option<String>,
    #[serde(default)]
    capability: Vec<CapabilityToml>,
}

#[derive(Serialize, Deserialize, Debug)]
struct CapabilityToml {
    #[serde(default)]
    name: String,
    #[serde(default)]
    workdir: String,
    #[serde(default)]
    kind: String,
    #[serde(default = "default_autonomy")]
    autonomy: String,
    #[serde(default = "default_daily_limit")]
    daily_limit: u32,
    #[serde(default = "default_max_concurrent")]
    max_concurrent: u32,
    #[serde(default = "default_max_minutes")]
    max_minutes: u32,
}

// The runner's defaults (crates/runner/src/config.rs).
fn default_autonomy() -> String {
    "A".into()
}
fn default_daily_limit() -> u32 {
    10
}
fn default_max_concurrent() -> u32 {
    1
}
fn default_max_minutes() -> u32 {
    60
}

fn path_of(home: &Path) -> PathBuf {
    RunnerConfig::default_path(home)
}

fn read_err(e: impl std::fmt::Display) -> AppError {
    AppError::msg(format!("runner.toml을 읽지 못했습니다: {e}"))
}

fn to_settings(t: &RunnerToml) -> Result<AgentSettings, AppError> {
    Ok(AgentSettings {
        allow: t.access.allow.clone(),
        privacy: if t.privacy.is_empty() { String::new() } else { toml::to_string(&t.privacy).map_err(read_err)? },
        agents: t
            .agent
            .iter()
            .map(|a| AgentSettingsAgent {
                name: a.name.clone(),
                runtime: a.runtime.clone(),
                command_template: a.command_template.clone(),
                capabilities: a
                    .capability
                    .iter()
                    .map(|c| CapabilitySettings {
                        name: c.name.clone(),
                        workdir: c.workdir.clone(),
                        kind: c.kind.clone(),
                        autonomy: c.autonomy.clone(),
                        daily_limit: c.daily_limit,
                        max_concurrent: c.max_concurrent,
                        max_minutes: c.max_minutes,
                    })
                    .collect(),
            })
            .collect(),
    })
}

fn from_settings(s: &AgentSettings, privacy: toml::Table) -> RunnerToml {
    RunnerToml {
        access: AccessToml { allow: s.allow.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect() },
        privacy,
        agent: s
            .agents
            .iter()
            .map(|a| AgentToml {
                name: a.name.trim().to_string(),
                runtime: a.runtime.trim().to_string(),
                command_template: a.command_template.clone().filter(|t| !t.trim().is_empty()),
                capability: a
                    .capabilities
                    .iter()
                    .map(|c| CapabilityToml {
                        name: c.name.trim().to_string(),
                        workdir: c.workdir.trim().to_string(),
                        kind: c.kind.clone(),
                        autonomy: c.autonomy.clone(),
                        daily_limit: c.daily_limit,
                        max_concurrent: c.max_concurrent,
                        max_minutes: c.max_minutes,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The settings screen's model and the runner's warnings about it. A missing `runner.toml` is
/// an empty model; a file the runner would refuse still loads, with the reason as a warning.
pub fn load_settings(home: &Path, user_home: &Path) -> Result<(AgentSettings, Vec<String>), AppError> {
    let text = match std::fs::read_to_string(path_of(home)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((AgentSettings::default(), vec![])),
        Err(e) => return Err(read_err(e)),
    };
    let model: RunnerToml = toml::from_str(&text).map_err(read_err)?;
    let warnings = match RunnerConfig::from_toml_str(&text, user_home) {
        Ok((_, w)) => w,
        Err(e) => vec![format!("{e:#}")],
    };
    Ok((to_settings(&model)?, warnings))
}

/// Writes `settings` to `runner.toml` once the runner accepts it, keeping the file's `[privacy]`
/// table as it is and the previous file as `runner.toml.bak`. A refused model changes nothing.
pub fn save_settings(home: &Path, user_home: &Path, settings: &AgentSettings) -> Result<SaveResult, AppError> {
    let path = path_of(home);
    let old = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(read_err(e)),
    };
    // Without the old file's [privacy] the save would drop protections: refuse instead.
    let privacy = match &old {
        Some(t) => toml::from_str::<RunnerToml>(t).map_err(|e| AppError::msg(format!("runner.toml을 지금 읽을 수 없어 저장하지 않았습니다. 저장하면 [privacy] 설정을 지키지 못합니다: {e}")))?.privacy,
        None => toml::Table::new(),
    };
    let text = toml::to_string(&from_settings(settings, privacy)).map_err(|e| AppError::msg(format!("설정을 저장하지 못했습니다: {e}")))?;
    let (_, warnings) = RunnerConfig::from_toml_str(&text, user_home).map_err(|e| AppError::msg(format!("{e:#}")))?;

    let fail = |e: std::io::Error| AppError::msg(format!("runner.toml을 저장하지 못했습니다: {e}"));
    std::fs::create_dir_all(home).map_err(fail)?;
    if let Some(old) = &old {
        std::fs::write(home.join("runner.toml.bak"), old).map_err(fail)?;
    }
    let tmp = home.join("runner.toml.tmp");
    std::fs::write(&tmp, text).map_err(fail)?;
    std::fs::rename(&tmp, &path).map_err(fail)?;
    Ok(SaveResult { warnings })
}

/// Saves the Claude run token like `agent-room claude-token` (surrounding blanks removed).
pub fn save_claude_token(home: &Path, token: &str) -> Result<(), AppError> {
    cli::save_claude_token(home, token.trim())?;
    Ok(())
}

/// Whether a Claude run token is saved.
pub fn claude_token_saved(home: &Path) -> bool {
    cli::claude_token_saved(home)
}

/// The text for connecting an AI client to the local MCP (`agent-room mcp-config`).
pub fn mcp_text(home: &Path) -> Result<String, AppError> {
    let token = mcp::load_or_create_mcp_token(home).map_err(|e| AppError::msg(format!("로컬 MCP 토큰을 만들지 못했습니다: {e}")))?;
    Ok(cli::mcp_config_text(cli::DEFAULT_MCP_PORT, &token))
}

/// Where `claude` and `codex` resolve for runs ([`runner::resolve_ai_command`]: the runner's own
/// shell and `PATH`). Runs `sh` once per command; call off the async threads.
pub fn detect_ai_commands() -> Vec<crate::DetectedCommand> {
    ["claude", "codex"]
        .into_iter()
        .map(|name| crate::DetectedCommand { name: name.into(), path: runner::resolve_ai_command(name).map(|p| p.display().to_string()) })
        .collect()
}
