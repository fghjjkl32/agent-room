//! Hosted rooms manager on loopback (Task 4).

use appcore::hosted::{next_port, HostedRooms, NetCfg};
use member::{MemberError, MemoryTokenStore, TokenStore};
use proto::{Autonomy, Invite};
use std::path::Path;
use std::sync::Arc;

fn loopback() -> NetCfg {
    NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None }
}

fn index(home: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(home.join("hosted.json")).unwrap()).unwrap()
}

#[tokio::test]
async fn create_writes_index_and_issues_invite() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, invite) = rooms.create("개발팀", Autonomy::A, &["~/development/web".to_string()]).await.unwrap();
    assert_eq!(invite.room_name, "개발팀");
    assert!(Invite::decode(&invite.encode()).is_ok());
    assert!(rooms.is_host(&id));
    assert_eq!(rooms.count(), 1);
    let idx = index(home.path());
    let entries = idx.as_array().unwrap();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert!(e["dir"].as_str().unwrap().starts_with("room-"), "{e}");
    assert_eq!(e["name"], "개발팀");
    assert_eq!(e["room_max"], "A");
    assert_eq!(e["port"].as_u64().unwrap(), u64::from(invite.port));
    assert!(home.path().join("hosted").join(e["dir"].as_str().unwrap()).join("host.db").exists());
    let rules = rooms.with(&id, |h| h.scope_rules().unwrap()).unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rooms.with(&id, |h| h.room_id().clone()).unwrap(), id);
    let not_mine = rooms.with(&proto::RoomId("other".into()), |_| ()).unwrap_err();
    assert_eq!(not_mine.message, "이 PC 가 방장인 방이 아닙니다.");
    rooms.shutdown_all().await;
    assert_eq!(rooms.count(), 0);
}

#[tokio::test]
async fn reopen_all_restores_same_room_id_and_name() {
    let home = tempfile::tempdir().unwrap();
    let first = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, _) = first.create("디자인팀", Autonomy::B, &[]).await.unwrap();
    first.shutdown_all().await;

    let again = HostedRooms::new(home.path().to_path_buf(), loopback());
    let reopened = again.reopen_all().await;
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0].0, "디자인팀");
    assert_eq!(reopened[0].1.as_ref().unwrap(), &id);
    assert_eq!(again.with(&id, |h| (h.room_name().to_string(), h.room_max())).unwrap(), ("디자인팀".to_string(), Autonomy::B));
    // Already open rooms are not opened twice.
    assert!(again.reopen_all().await.is_empty());
    assert_eq!(again.count(), 1);
    again.shutdown_all().await;
}

#[tokio::test]
async fn set_scope_rejects_unreadable_rule() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, _) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let e = rooms.set_scope(&id, &["not a rule".to_string()]).unwrap_err();
    assert!(e.message.contains("읽을 수 없습니다"), "{}", e.message);
    let set = rooms.set_scope(&id, &["github.com/exampleco/*".to_string(), "~/development".to_string()]).unwrap();
    assert_eq!(set, vec!["github.com/exampleco/*".to_string(), "~/development".to_string()]);
    assert!(rooms.create("팀2", Autonomy::A, &["not a rule".to_string()]).await.is_err());
    assert_eq!(rooms.count(), 1);
    rooms.shutdown_all().await;
}

#[tokio::test]
async fn approve_and_reject_pending_member() {
    let home = tempfile::tempdir().unwrap();
    let member_home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, invite) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let a = cli::join_room(member_home.path(), &invite.encode(), "가", true, tokens.clone(), None).await.unwrap();
    let invite2 = rooms.with(&id, |h| h.create_invite()).unwrap();
    let b = cli::join_room(member_home.path(), &invite2.encode(), "나", true, tokens.clone(), None).await.unwrap();
    let pending = rooms.with(&id, |h| h.pending_members().unwrap()).unwrap();
    assert_eq!(pending.len(), 2);
    rooms.approve(&id, a.member_id()).unwrap();
    rooms.reject(&id, b.member_id()).unwrap();
    assert!(a.wait_approved().await.is_ok());
    assert!(matches!(b.wait_approved().await, Err(MemberError::JoinRejected)));
    let members = rooms.with(&id, |h| h.members().unwrap()).unwrap();
    let approved: Vec<_> = members.iter().filter(|m| m.status == "approved").map(|m| m.name.as_str()).collect();
    assert_eq!(approved, vec!["가"]);
    rooms.shutdown_all().await;
}

#[test]
fn ports_skip_mcp_port() {
    assert_eq!(next_port(7420, &[]), 7420);
    assert_eq!(next_port(7420, &[7420]), 7422);
    assert_eq!(next_port(7421, &[]), 7422);
    assert_eq!(next_port(7420, &[7420, 7422, 7423]), 7424);
}

#[tokio::test]
async fn reopen_falls_back_when_port_taken() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, invite) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    rooms.shutdown_all().await;
    let old = invite.port;
    let _squatter = std::net::TcpListener::bind(("127.0.0.1", old)).unwrap();

    let again = HostedRooms::new(home.path().to_path_buf(), loopback());
    let reopened = again.reopen_all().await;
    assert_eq!(reopened[0].1.as_ref().unwrap(), &id);
    let new_port = again.with(&id, |h| h.addr.port()).unwrap();
    assert_ne!(new_port, old);
    assert_eq!(index(home.path())[0]["port"].as_u64().unwrap(), u64::from(new_port));
    again.shutdown_all().await;
}

#[tokio::test]
async fn create_room_without_lan_ip_errors() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), NetCfg { allow_loopback: false, mdns: false, first_port: 0, ifaces: Some(vec![]) });
    let e = rooms.create("팀", Autonomy::A, &[]).await.unwrap_err();
    assert!(e.message.contains("사설 IPv4"), "{}", e.message);
    assert_eq!(rooms.count(), 0);
    assert!(!home.path().join("hosted.json").exists());
}

#[tokio::test]
async fn reopen_on_new_port_updates_own_saved_room() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (id, invite) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    appcore::join::self_join(home.path(), &rooms, &id, "내 PC", tokens).await.unwrap();
    rooms.shutdown_all().await;
    let _squatter = std::net::TcpListener::bind(("127.0.0.1", invite.port)).unwrap();

    let again = HostedRooms::new(home.path().to_path_buf(), loopback());
    assert!(again.reopen_all().await[0].1.is_ok());
    let new_port = again.with(&id, |h| h.addr.port()).unwrap();
    assert_ne!(new_port, invite.port);
    let saved = member::load_saved_rooms(home.path()).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].port, new_port);
    again.shutdown_all().await;
}

#[tokio::test]
async fn concurrent_reopen_all_opens_each_room_once() {
    let home = tempfile::tempdir().unwrap();
    let first = HostedRooms::new(home.path().to_path_buf(), loopback());
    first.create("팀", Autonomy::A, &[]).await.unwrap();
    first.shutdown_all().await;

    let again = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (a, b) = tokio::join!(again.reopen_all(), again.reopen_all());
    let all: Vec<_> = a.into_iter().chain(b).collect();
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].1.is_ok());
    assert_eq!(again.count(), 1);
    again.shutdown_all().await;
}
