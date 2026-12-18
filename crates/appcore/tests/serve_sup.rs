//! The `serve` supervisor (Task 6).

use appcore::hosted::{HostedRooms, NetCfg};
use appcore::serve_sup::ServeSupervisor;
use cli::ServeOptions;
use member::{FileTokenStore, TokenStore};
use proto::{Autonomy, MemberId};
use runner::StaticCreds;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn factory(home: &Path, user_home: &Path, tokens: Arc<dyn TokenStore>) -> Box<dyn Fn() -> ServeOptions + Send + Sync> {
    let (home, user_home): (PathBuf, PathBuf) = (home.to_path_buf(), user_home.to_path_buf());
    Box::new(move || {
        let mut o = ServeOptions::new(home.clone(), tokens.clone(), Arc::new(StaticCreds { github: None, bitbucket: None }));
        o.user_home = user_home.clone();
        o.mcp_port = 0;
        o.download_dir = Some(home.join("downloads"));
        o.output = Arc::new(|_: &str| {});
        o
    })
}

struct Fixture {
    home: tempfile::TempDir,
    user_home: tempfile::TempDir,
    tokens: Arc<dyn TokenStore>,
}

fn fixture() -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let user_home = tempfile::tempdir().unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(FileTokenStore::new(home.path().join("tokens")));
    Fixture { home, user_home, tokens }
}

impl Fixture {
    fn supervisor(&self) -> ServeSupervisor {
        ServeSupervisor::new(factory(self.home.path(), &self.user_home.path().canonicalize().unwrap(), self.tokens.clone()))
    }
}

#[tokio::test]
async fn start_then_restart_keeps_mcp_token() {
    let f = fixture();
    let sup = f.supervisor();
    assert!(!sup.running());
    sup.start().await.unwrap();
    assert!(sup.running());
    let before = sup.mcp_token().await.unwrap();
    sup.restart().await.unwrap();
    assert!(sup.running());
    assert_eq!(sup.mcp_token().await.unwrap(), before);
    sup.stop().await;
    assert!(!sup.running());
    assert_eq!(sup.mcp_token().await, None);
}

#[tokio::test]
async fn lines_are_buffered() {
    let f = fixture();
    let sup = f.supervisor();
    sup.start().await.unwrap();
    assert!(sup.recent_lines().iter().any(|l| l.starts_with("로컬 MCP:")), "{:?}", sup.recent_lines());
    // App lines go through the same buffer, which keeps only the last 200.
    let sink = sup.line_sink();
    for i in 0..250 {
        sink(&format!("줄 {i}"));
    }
    let lines = sup.recent_lines();
    assert_eq!(lines.len(), 200);
    assert_eq!(lines.last().map(String::as_str), Some("줄 249"));
    sup.stop().await;
}

#[tokio::test]
async fn restart_picks_up_new_saved_room() {
    let f = fixture();
    let host_home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(host_home.path().to_path_buf(), NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None });
    let (room, invite) = rooms.create("서브팀", Autonomy::A, &[]).await.unwrap();

    let sup = f.supervisor();
    sup.start().await.unwrap();
    let pending = cli::join_room(f.home.path(), &invite.encode(), "가", true, f.tokens.clone(), None).await.unwrap();
    rooms.approve(&room, &MemberId(pending.member_id().to_string())).unwrap();
    pending.wait_approved().await.unwrap();

    sup.restart().await.unwrap();
    let want = "방 '서브팀' 에 연결했습니다.";
    for _ in 0..50 {
        if sup.recent_lines().iter().any(|l| l == want) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sup.recent_lines().iter().any(|l| l == want), "{:?}", sup.recent_lines());
    sup.stop().await;
    rooms.shutdown_all().await;
}
