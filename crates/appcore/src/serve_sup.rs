//! Keeps one `cli::serve` running for all joined rooms and restarts it after a join or leave
//! (spec addendum §2.2, R6). Its output lines are kept for the settings screen's run log.

use crate::AppError;
use cli::{Output, ServeHandle, ServeOptions};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How many output lines [`ServeSupervisor::recent_lines`] keeps.
pub const LINES_KEPT: usize = 200;

/// Builds fresh options for each start (production: `KeychainCreds`, the real home, and an
/// `output` that forwards lines to the screen as `serve-line`).
pub type OptsFactory = Box<dyn Fn() -> ServeOptions + Send + Sync>;

/// One `serve` at a time; start, restart and stop are serialised.
pub struct ServeSupervisor {
    factory: OptsFactory,
    handle: tokio::sync::Mutex<Option<ServeHandle>>,
    running: AtomicBool,
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl ServeSupervisor {
    pub fn new(opts_factory: OptsFactory) -> Self {
        ServeSupervisor { factory: opts_factory, handle: tokio::sync::Mutex::new(None), running: AtomicBool::new(false), lines: Arc::default() }
    }

    /// Starts `serve` unless it already runs. Every output line is kept and then passed to the
    /// factory's `output`.
    pub async fn start(&self) -> Result<(), AppError> {
        let mut slot = self.handle.lock().await;
        if slot.is_none() {
            *slot = Some(self.spawn().await?);
            self.running.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Stops `serve` and starts it again, so rooms joined or left meanwhile are picked up.
    pub async fn restart(&self) -> Result<(), AppError> {
        let mut slot = self.handle.lock().await;
        if let Some(h) = slot.take() {
            self.running.store(false, Ordering::SeqCst);
            h.shutdown().await;
        }
        *slot = Some(self.spawn().await?);
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub async fn stop(&self) {
        let mut slot = self.handle.lock().await;
        if let Some(h) = slot.take() {
            self.running.store(false, Ordering::SeqCst);
            h.shutdown().await;
        }
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// The bearer token of the running local MCP, if `serve` runs.
    pub async fn mcp_token(&self) -> Option<String> {
        self.handle.lock().await.as_ref().map(|h| h.mcp_token().to_string())
    }

    /// The last [`LINES_KEPT`] output lines, oldest first.
    pub fn recent_lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().iter().cloned().collect()
    }

    /// Adds lines to the kept output only (the app's own notes about `serve`).
    pub fn line_sink(&self) -> Output {
        let lines = self.lines.clone();
        Arc::new(move |l: &str| keep(&lines, l))
    }

    async fn spawn(&self) -> Result<ServeHandle, AppError> {
        let mut opts = (self.factory)();
        let forward = opts.output.clone();
        let lines = self.lines.clone();
        opts.output = Arc::new(move |l: &str| {
            keep(&lines, l);
            forward(l);
        });
        Ok(cli::serve(opts).await?)
    }
}

fn keep(lines: &Mutex<VecDeque<String>>, l: &str) {
    let mut lines = lines.lock().unwrap();
    if lines.len() == LINES_KEPT {
        lines.pop_front();
    }
    lines.push_back(l.to_string());
}
