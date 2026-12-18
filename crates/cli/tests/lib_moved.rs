//! The host/join/log/tasks/claude-token logic lives in the `cli` library so the desktop app can
//! share it with the `agent-room` binary (R3).

use cli::{claude_token_saved, host_bind_ip, join_room, parse_autonomy, save_claude_token, start_room, tasks_text};
use member::{IfaceAddr, MemoryTokenStore, TokenStore};
use proto::Autonomy;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

#[test]
fn parse_autonomy_accepts_abc_case_insensitive() {
    assert_eq!(parse_autonomy("b").unwrap(), Autonomy::B);
    assert_eq!(parse_autonomy(" A ").unwrap(), Autonomy::A);
    assert_eq!(parse_autonomy("c").unwrap(), Autonomy::C);
    let e = parse_autonomy("D").unwrap_err().to_string();
    assert!(e.contains("A, B, C"), "{e}");
}

#[test]
fn save_claude_token_writes_0600_and_rejects_whitespace() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    assert!(!claude_token_saved(&home));
    assert!(save_claude_token(&home, "abc def").is_err());
    assert!(save_claude_token(&home, "").is_err());
    assert!(!claude_token_saved(&home));
    let path = save_claude_token(&home, "tok").unwrap();
    assert_eq!(path, home.join("claude-token"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "tok\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(claude_token_saved(&home));
}

#[test]
fn host_bind_ip_without_private_ip_errors() {
    let cgnat = [IfaceAddr::new(Ipv4Addr::new(100, 64, 0, 1), 10)];
    let e = host_bind_ip(false, &cgnat).unwrap_err().to_string();
    assert!(e.contains("사설 IPv4"), "{e}");
    assert_eq!(host_bind_ip(true, &cgnat).unwrap(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    let lan = [IfaceAddr::new(Ipv4Addr::new(192, 168, 0, 7), 24)];
    assert_eq!(host_bind_ip(false, &lan).unwrap(), IpAddr::V4(Ipv4Addr::new(192, 168, 0, 7)));
}

#[tokio::test]
async fn start_join_approve_on_loopback() {
    let host_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let h = start_room(host_dir.path().to_path_buf(), IpAddr::V4(Ipv4Addr::LOCALHOST), 0, "테스트방".into(), Autonomy::A, vec![], false).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let invite = h.create_invite().encode();
    let pending = join_room(home.path(), &invite, "app", true, tokens, None).await.unwrap();
    h.approve(pending.member_id()).unwrap();
    let client = pending.wait_approved().await.unwrap();
    let text = tasks_text(&client, &|ms| ms.to_string()).await.unwrap();
    assert_eq!(text.trim_end(), "작업이 없습니다.");
    let e = match join_room(home.path(), "not-an-invite", "app", true, Arc::new(MemoryTokenStore::default()), None).await {
        Ok(_) => panic!("a garbage invite was accepted"),
        Err(e) => e.to_string(),
    };
    assert!(e.starts_with("초대 코드를 읽을 수 없습니다: "), "{e}");
    h.shutdown().await;
}
