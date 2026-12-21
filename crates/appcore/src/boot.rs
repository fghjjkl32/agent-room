//! Building the app as it runs on a person's PC: the CLI's home and token store, LAN hosting,
//! the keychain for git host credentials and `~/AgentRoom/받은 파일/` for downloads.

use crate::hosted::NetCfg;
use crate::serve_sup::ServeSupervisor;
use crate::{App, AppConfig, AppError};
use cli::{Output, ServeOptions};
use std::sync::Arc;

/// The production app. `output` receives every `serve` line (the shell forwards them as
/// `serve-line`).
pub fn production_app(output: Output) -> Result<App, AppError> {
    let home = cli::absolute_home(&member::agent_room_home(None)).map_err(|e| AppError::msg(format!("Agent Room 저장 폴더를 찾지 못했습니다: {e}")))?;
    if let Some(w) = member::secure_new_home(&home) {
        output(&w);
    }
    let tokens = cli::token_store(&home);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let (h, t) = (home.clone(), tokens.clone());
    let serve = ServeSupervisor::new(Box::new(move || {
        let mut opts = ServeOptions::new(h.clone(), t.clone(), Arc::new(runner::KeychainCreds));
        opts.output = output.clone();
        opts.human_needed = Some(tx.clone());
        opts
    }));
    let download_dir = cli::user_home().join("AgentRoom").join("받은 파일");
    Ok(App::new(AppConfig { home, tokens, net: NetCfg::default(), download_dir, human_needed: Some(rx) }, serve))
}

/// `~`, for agent settings (scope rules and `~` paths).
pub fn user_home() -> std::path::PathBuf {
    cli::user_home()
}
