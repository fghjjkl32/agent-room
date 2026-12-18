//! Keeps one `cli::serve` running for all joined rooms and restarts it after a join or leave
//! (spec addendum §2.2, R6). Its output lines are kept for the settings screen's run log.
//!
//! `cli::ServeHandle` cannot tell whether `serve` is still alive, so a watchdog checks that its
//! local MCP still accepts connections and clears [`ServeSupervisor::running`] when it stops.

use crate::AppError;
use cli::{Output, ServeHandle, ServeOptions};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::AbortHandle;

/// How many output lines [`ServeSupervisor::recent_lines`] keeps.
pub const LINES_KEPT: usize = 200;

/// Builds fresh options for each start (production: `KeychainCreds`, the real home, and an
/// `output` that forwards lines to the screen as `serve-line`).
pub type OptsFactory = Box<dyn Fn() -> ServeOptions + Send + Sync>;

/// How often the watchdog checks that `serve`'s local MCP still answers.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// How long one check may take.
const WATCH_CONNECT: Duration = Duration::from_secs(2);
const STOPPED_LINE: &str = "serve 가 스스로 멈췄습니다. 다시 시작해 주세요.";

/// The running `serve` and its watchdog.
struct Run {
    handle: ServeHandle,
    watch: AbortHandle,
}

impl Run {
    async fn shutdown(self) {
        self.watch.abort();
        self.handle.shutdown().await;
    }
}

/// One `serve` at a time; start, restart and stop are serialised.
pub struct ServeSupervisor {
    factory: OptsFactory,
    handle: tokio::sync::Mutex<Option<Run>>,
    running: Arc<AtomicBool>,
    /// Bumped on every start and stop, so a watchdog of an older run never touches `running`.
    generation: Arc<AtomicU64>,
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl ServeSupervisor {
    pub fn new(opts_factory: OptsFactory) -> Self {
        ServeSupervisor { factory: opts_factory, handle: tokio::sync::Mutex::new(None), running: Arc::default(), generation: Arc::default(), lines: Arc::default() }
    }

    /// Starts `serve` unless it already runs (a `serve` that stopped by itself is replaced).
    /// Every output line is kept and then passed to the factory's `output`.
    pub async fn start(&self) -> Result<(), AppError> {
        let mut slot = self.handle.lock().await;
        if slot.is_some() && self.running() {
            return Ok(());
        }
        if let Some(old) = slot.take() {
            old.shutdown().await;
        }
        *slot = Some(self.spawn().await?);
        Ok(())
    }

    /// Stops `serve` and starts it again, so rooms joined or left meanwhile are picked up.
    pub async fn restart(&self) -> Result<(), AppError> {
        let mut slot = self.handle.lock().await;
        if let Some(old) = slot.take() {
            self.mark_stopped();
            old.shutdown().await;
        }
        *slot = Some(self.spawn().await?);
        Ok(())
    }

    pub async fn stop(&self) {
        let mut slot = self.handle.lock().await;
        if let Some(old) = slot.take() {
            self.mark_stopped();
            old.shutdown().await;
        }
    }

    /// Whether `serve` runs now: false after [`stop`](Self::stop) and also once it stopped by
    /// itself (noticed within a few seconds).
    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// The bearer token of the running local MCP, if `serve` runs.
    pub async fn mcp_token(&self) -> Option<String> {
        let slot = self.handle.lock().await;
        slot.as_ref().filter(|_| self.running()).map(|r| r.handle.mcp_token().to_string())
    }

    fn mark_stopped(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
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

    async fn spawn(&self) -> Result<Run, AppError> {
        let mut opts = (self.factory)();
        let forward = opts.output.clone();
        let lines = self.lines.clone();
        let output: Output = Arc::new(move |l: &str| {
            keep(&lines, l);
            forward(l);
        });
        opts.output = output.clone();
        let handle = cli::serve(opts).await?;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.running.store(true, Ordering::SeqCst);
        let addr = mcp_addr(&handle.mcp_url());
        let (running, current) = (self.running.clone(), self.generation.clone());
        let watch = tokio::spawn(async move {
            let Some(addr) = addr else { return };
            watch(&addr, WATCH_EVERY).await;
            if current.load(Ordering::SeqCst) == generation {
                running.store(false, Ordering::SeqCst);
                output(STOPPED_LINE);
            }
        })
        .abort_handle();
        Ok(Run { handle, watch })
    }
}

/// `host:port` of an `http://host:port/...` URL.
fn mcp_addr(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let addr = rest.split('/').next()?;
    (!addr.is_empty()).then(|| addr.to_string())
}

/// Returns once `addr` stops accepting connections.
async fn watch(addr: &str, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let alive = matches!(tokio::time::timeout(WATCH_CONNECT, tokio::net::TcpStream::connect(addr)).await, Ok(Ok(_)));
        if !alive {
            return;
        }
    }
}

fn keep(lines: &Mutex<VecDeque<String>>, l: &str) {
    let mut lines = lines.lock().unwrap();
    if lines.len() == LINES_KEPT {
        lines.pop_front();
    }
    lines.push_back(l.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_addr_from_url() {
        assert_eq!(mcp_addr("http://127.0.0.1:4321/mcp").as_deref(), Some("127.0.0.1:4321"));
        assert_eq!(mcp_addr("http://[::1]:80").as_deref(), Some("[::1]:80"));
        assert_eq!(mcp_addr(""), None);
    }

    #[tokio::test]
    async fn watch_returns_once_listener_is_gone() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let w = tokio::spawn(async move { watch(&addr, Duration::from_millis(20)).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!w.is_finished(), "still listening");
        drop(listener);
        tokio::time::timeout(Duration::from_secs(5), w).await.expect("watch noticed the stop").unwrap();
    }
}
