//! runner.toml editing, the Claude run token and the MCP text (Task 8).

use appcore::settings::{claude_token_saved, load_settings, mcp_text, save_claude_token, save_settings};
use appcore::{AgentSettings, AgentSettingsAgent, CapabilitySettings};

const HAND_EDITED: &str = r#"# 손으로 고친 설정
[access]
allow = ["~/work"] # 내 작업 범위

[privacy]
extra_deny = ["~/x"]

[[agent]]
name = "web"
runtime = "claude"
unknown_key = 1

[[agent.capability]]
name = "web-fix"
workdir = "~/missing"
kind = "code"
"#;

fn dirs() -> (tempfile::TempDir, tempfile::TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

#[test]
fn roundtrip_preserves_privacy_and_reports_warnings() {
    let (home, user) = dirs();
    let user_home = user.path().canonicalize().unwrap();
    std::fs::write(home.path().join("runner.toml"), HAND_EDITED).unwrap();

    let (settings, warnings) = load_settings(home.path(), &user_home).unwrap();
    assert!(warnings.iter().any(|w| w.contains("작업 폴더")), "{warnings:?}");
    assert_eq!(settings.allow, vec!["~/work"]);
    assert!(settings.privacy.contains("extra_deny"), "{}", settings.privacy);
    let cap = &settings.agents[0].capabilities[0];
    assert_eq!((cap.workdir.as_str(), cap.kind.as_str(), cap.autonomy.as_str()), ("~/missing", "code", "A"));
    assert_eq!((cap.daily_limit, cap.max_concurrent, cap.max_minutes), (10, 1, 60));

    // The screen sends privacy back changed: it must be ignored.
    let mut edited = settings.clone();
    edited.privacy = String::new();
    edited.agents[0].capabilities[0].max_minutes = 30;
    let saved = save_settings(home.path(), &user_home, &edited).unwrap();
    assert!(saved.warnings.iter().any(|w| w.contains("작업 폴더")), "{:?}", saved.warnings);

    let text = std::fs::read_to_string(home.path().join("runner.toml")).unwrap();
    assert!(text.contains(r#"extra_deny = ["~/x"]"#), "{text}");
    assert!(text.contains(r#"workdir = "~/missing""#) && text.contains("max_minutes = 30"), "{text}");
    assert_eq!(std::fs::read_to_string(home.path().join("runner.toml.bak")).unwrap(), HAND_EDITED);
    let (again, _) = load_settings(home.path(), &user_home).unwrap();
    assert_eq!(again.agents, edited.agents);
}

#[test]
fn save_rejects_unknown_runtime_without_template() {
    let (home, user) = dirs();
    std::fs::write(home.path().join("runner.toml"), HAND_EDITED).unwrap();
    let settings = AgentSettings {
        allow: vec![],
        privacy: String::new(),
        agents: vec![AgentSettingsAgent {
            name: "odd".into(),
            runtime: "mystery".into(),
            command_template: None,
            capabilities: vec![CapabilitySettings { name: "x".into(), workdir: "~".into(), kind: "code".into(), autonomy: "A".into(), daily_limit: 10, max_concurrent: 1, max_minutes: 60 }],
        }],
    };
    let err = save_settings(home.path(), user.path(), &settings).unwrap_err();
    assert!(err.message.contains("command_template"), "{}", err.message);
    assert_eq!(std::fs::read_to_string(home.path().join("runner.toml")).unwrap(), HAND_EDITED);
    assert!(!home.path().join("runner.toml.bak").exists());
}

#[test]
fn missing_file_is_empty_settings() {
    let (home, user) = dirs();
    let (settings, warnings) = load_settings(home.path(), user.path()).unwrap();
    assert_eq!(settings, AgentSettings::default());
    assert!(warnings.is_empty());
}

#[test]
fn mcp_text_contains_claude_mcp_add() {
    let (home, _) = dirs();
    let text = mcp_text(home.path()).unwrap();
    assert!(text.contains("claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp"), "{text}");
    let token = std::fs::read_to_string(home.path().join("mcp-token")).unwrap();
    assert!(text.contains(token.trim()));
}

#[test]
fn claude_token_is_trimmed_before_saving() {
    let (home, _) = dirs();
    assert!(!claude_token_saved(home.path()));
    save_claude_token(home.path(), "  sk-ant-oat-abc \n").unwrap();
    assert!(claude_token_saved(home.path()));
    assert_eq!(std::fs::read_to_string(home.path().join(runner::CLAUDE_TOKEN_FILE)).unwrap(), "sk-ant-oat-abc\n");
    assert!(save_claude_token(home.path(), "   ").is_err());
}

#[test]
fn detected_ai_commands_match_the_runners_lookup() {
    let found = appcore::settings::detect_ai_commands();
    assert_eq!(found.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), vec!["claude", "codex"]);
    for d in &found {
        assert_eq!(d.path, runner::resolve_ai_command(&d.name).map(|p| p.display().to_string()));
        assert!(d.path.as_deref().is_none_or(|p| p.starts_with('/')), "{:?}", d.path);
    }
}
