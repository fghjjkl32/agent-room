//! `runner.toml`: which AIs this PC lends out, what they can do and where (spec §7.2, §12.5).
//!
//! ```toml
//! [access]
//! allow = ["~/development/web", "github.com/exampleco/*"]
//!
//! [privacy]                     # optional; see `sandbox` (spec §12.6)
//! extra_deny = ["~/Work/private"]
//! extra_read = ["~/Library/Logs/MyTool"]
//! extra_write = ["~/.npm"]
//! unsafe_no_sandbox = false
//!
//! [[agent]]
//! name = "web-claude"
//! runtime = "claude"            # "claude" | "codex" | anything else (needs command_template)
//! # command_template = "..."    # optional for claude/codex, required otherwise
//!
//! [[agent.capability]]
//! name = "웹 코드 수정"
//! workdir = "~/development/web"
//! kind = "code"                 # "code" | "lending"
//! autonomy = "A"                # default "A"
//! daily_limit = 10              # lending only, default 10
//! max_concurrent = 1            # default 1
//! max_minutes = 60              # default 60; longer runs are stopped and fail
//! ```

use anyhow::{bail, Context, Result};
use proto::{normalize_remote, scope_allows, AgentRegistration, Autonomy, CapabilityInfo, ScopeRule};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// File name inside the agent-room home.
pub const CONFIG_FILE: &str = "runner.toml";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccessCfg {
    /// Member scope rules (spec §12.5); empty = no extra limit.
    #[serde(default)]
    pub allow: Vec<String>,
}

/// `[privacy]`: the OS-level walls around every AI this PC runs (spec §12.6, `sandbox`). The
/// built-in personal-data list can only be extended here, never shortened.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PrivacyCfg {
    /// More folders or files no AI may read or write (`~/…` or absolute).
    #[serde(default)]
    pub extra_deny: Vec<String>,
    /// More home folders developer tools need to read (never a personal location).
    #[serde(default)]
    pub extra_read: Vec<String>,
    /// More folders an AI may write, e.g. package caches like `~/.npm` (never a personal location).
    #[serde(default)]
    pub extra_write: Vec<String>,
    /// Ports on this PC (`127.0.0.1` / `::1`) an AI may connect to, e.g. a local test database.
    /// Every other local port is closed (other apps listen there: adb, Figma, IDEs).
    #[serde(default)]
    pub local_ports: Vec<u16>,
    /// Runs AIs without the OS sandbox when it is unavailable. Unsafe: personal data is then
    /// protected only by the prompt and the request screening.
    #[serde(default)]
    pub unsafe_no_sandbox: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RunnerConfig {
    #[serde(default)]
    pub access: AccessCfg,
    #[serde(default)]
    pub privacy: PrivacyCfg,
    #[serde(default)]
    pub agent: Vec<AgentCfg>,
    /// `(agent, capability)` pairs turned off at load (missing folder or outside `[access]`).
    #[serde(skip)]
    disabled: BTreeSet<(String, String)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentCfg {
    pub name: String,
    /// `claude`, `codex`, or a custom name (then `command_template` is required). Also selects
    /// how stdout is read for the worklog and final answer.
    pub runtime: String,
    /// Overrides the built-in command (placeholders: see `exec::render_command`).
    #[serde(default)]
    pub command_template: Option<String>,
    #[serde(default)]
    pub capability: Vec<CapabilityCfg>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityKind {
    /// Changes a git repository; runs in its own worktree.
    Code,
    /// Lends AI usage; runs in a dedicated folder, no shell, daily limit.
    Lending,
}

impl CapabilityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CapabilityKind::Code => "code",
            CapabilityKind::Lending => "lending",
        }
    }
}

fn default_autonomy() -> Autonomy {
    Autonomy::A
}
fn default_daily_limit() -> u32 {
    10
}
fn default_max_minutes() -> u32 {
    60
}
fn default_max_concurrent() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CapabilityCfg {
    pub name: String,
    /// After loading: `~` expanded and canonicalized (when the folder exists).
    pub workdir: PathBuf,
    pub kind: CapabilityKind,
    #[serde(default = "default_autonomy")]
    pub autonomy: Autonomy,
    #[serde(default = "default_daily_limit")]
    pub daily_limit: u32,
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: u32,
    /// Longest run in minutes; the AI is stopped and the task fails after that (R25).
    #[serde(default = "default_max_minutes")]
    pub max_minutes: u32,
}

/// `~` / `~/x` against `home`; other paths unchanged.
pub fn expand_tilde(p: &Path, home: &Path) -> PathBuf {
    match p.to_str() {
        Some("~") => home.to_path_buf(),
        Some(s) if s.starts_with("~/") => home.join(&s[2..]),
        _ => p.to_path_buf(),
    }
}

/// Normalized `origin` remote of a folder (`host/owner/repo`), if it is in a git repo with one.
pub fn repo_of(dir: &Path) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(["remote", "get-url", "origin"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    normalize_remote(String::from_utf8_lossy(&out.stdout).trim())
}

/// Parses rule strings, returning the rules and a Korean warning per unreadable one.
pub fn parse_rules(raw: &[String]) -> (Vec<ScopeRule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut warnings = Vec::new();
    for r in raw {
        match ScopeRule::parse(r) {
            Some(rule) => rules.push(rule),
            None => warnings.push(format!("[access] 규칙 '{r}' 을 읽을 수 없어 무시합니다. 폴더(~/… 또는 /…)나 저장소(github.com/owner/repo) 형태로 적어 주세요.")),
        }
    }
    (rules, warnings)
}

impl RunnerConfig {
    /// `<home>/runner.toml`.
    pub fn default_path(agent_room_home: &Path) -> PathBuf {
        agent_room_home.join(CONFIG_FILE)
    }

    /// Reads and resolves a config file. Returns the config and Korean warnings (disabled
    /// capabilities, unreadable rules). `user_home` expands `~`.
    pub fn load(path: &Path, user_home: &Path) -> Result<(RunnerConfig, Vec<String>)> {
        let text = std::fs::read_to_string(path).with_context(|| format!("{} 을 읽지 못했습니다", path.display()))?;
        Self::from_toml_str(&text, user_home)
    }

    pub fn from_toml_str(text: &str, user_home: &Path) -> Result<(RunnerConfig, Vec<String>)> {
        let mut cfg: RunnerConfig = toml::from_str(text).context("runner.toml 형식이 올바르지 않습니다")?;
        let (rules, mut warnings) = parse_rules(&cfg.access.allow);
        warnings.extend(crate::sandbox::check_privacy(&cfg.privacy, user_home));
        let mut disabled = BTreeSet::new();
        for agent in &mut cfg.agent {
            if agent.command_template.is_none() && !crate::exec::has_builtin_template(&agent.runtime) {
                bail!("에이전트 '{}' 의 runtime '{}' 은 기본 실행 명령이 없습니다. command_template 을 적어 주세요.", agent.name, agent.runtime);
            }
            for cap in &mut agent.capability {
                if agent.runtime == "codex" && cap.kind == CapabilityKind::Lending {
                    // R23: lending must run without a shell, and codex cannot drop its shell.
                    warnings.push(format!(
                        "'{}' 의 할 줄 아는 일 '{}' 을 껐습니다: Codex 는 셸 없이 실행할 수 없어 사용량 빌려주기에 쓸 수 없습니다. Claude Code 에이전트로 등록해 주세요.",
                        agent.name, cap.name
                    ));
                    disabled.insert((agent.name.clone(), cap.name.clone()));
                    continue;
                }
                let dir = expand_tilde(&cap.workdir, user_home);
                if cap.kind == CapabilityKind::Lending && !dir.exists() {
                    // The dedicated lending folder may be created on first use.
                    let _ = std::fs::create_dir_all(&dir);
                }
                match dir.canonicalize() {
                    Ok(c) => cap.workdir = c,
                    Err(_) => {
                        cap.workdir = dir;
                        warnings.push(format!(
                            "'{}' 의 할 줄 아는 일 '{}' 을 껐습니다: 작업 폴더 {} 를 찾을 수 없습니다.",
                            agent.name,
                            cap.name,
                            cap.workdir.display()
                        ));
                        disabled.insert((agent.name.clone(), cap.name.clone()));
                        continue;
                    }
                }
                if !scope_allows(&rules, &cap.workdir, repo_of(&cap.workdir).as_deref(), user_home) {
                    warnings.push(format!(
                        "'{}' 의 할 줄 아는 일 '{}' 을 껐습니다: 작업 폴더 {} 가 내 작업 범위([access] allow)에 들어 있지 않습니다.",
                        agent.name,
                        cap.name,
                        cap.workdir.display()
                    ));
                    disabled.insert((agent.name.clone(), cap.name.clone()));
                }
            }
        }
        cfg.disabled = disabled;
        Ok((cfg, warnings))
    }

    /// Member scope rules from `[access] allow` (unreadable ones dropped).
    pub fn access_rules(&self) -> Vec<ScopeRule> {
        parse_rules(&self.access.allow).0
    }

    /// Turns every capability off (no OS sandbox on this PC): nothing is registered to take tasks.
    pub fn disable_all(&mut self) {
        for a in &self.agent {
            for c in &a.capability {
                self.disabled.insert((a.name.clone(), c.name.clone()));
            }
        }
    }

    /// Turns off every capability of one agent.
    pub fn disable_agent(&mut self, agent: &str) {
        for a in self.agent.iter().filter(|a| a.name == agent) {
            for c in &a.capability {
                self.disabled.insert((a.name.clone(), c.name.clone()));
            }
        }
    }

    /// Whether a capability was turned off at load.
    pub fn is_disabled(&self, agent: &str, capability: &str) -> bool {
        self.disabled.contains(&(agent.to_string(), capability.to_string()))
    }

    /// What to send to `PUT /v1/agents`: every agent, with only its enabled capabilities.
    pub fn registrations(&self, user_home: &Path) -> Vec<AgentRegistration> {
        self.agent
            .iter()
            .map(|a| AgentRegistration {
                name: a.name.clone(),
                runtime: a.runtime.clone(),
                capabilities: a
                    .capability
                    .iter()
                    .filter(|c| !self.is_disabled(&a.name, &c.name))
                    .map(|c| capability_info(c, user_home))
                    .collect(),
            })
            .collect()
    }
}

/// The capability as the host sees it (canonical workdir, normalized remote, member home).
pub fn capability_info(cap: &CapabilityCfg, user_home: &Path) -> CapabilityInfo {
    let workdir = cap.workdir.canonicalize().unwrap_or_else(|_| cap.workdir.clone());
    CapabilityInfo {
        name: cap.name.clone(),
        kind: cap.kind.as_str().into(),
        repo: repo_of(&workdir),
        workdir: workdir.display().to_string(),
        home: user_home.display().to_string(),
    }
}
