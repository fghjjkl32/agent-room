//! Join flow with progress events and the host's self-join (Task 5).

use appcore::hosted::{HostedRooms, NetCfg};
use appcore::join::{self_join, Joins, ProgressSink};
use appcore::JoinProgress;
use member::{load_saved_rooms, MemoryTokenStore, TokenStore};
use proto::{Autonomy, MemberId, RoomId};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn loopback() -> NetCfg {
    NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None }
}

fn collector() -> (ProgressSink, Arc<Mutex<Vec<JoinProgress>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    (Arc::new(move |p: JoinProgress| s.lock().unwrap().push(p)), seen)
}

async fn last_stage(seen: &Arc<Mutex<Vec<JoinProgress>>>, want: &str) -> JoinProgress {
    for _ in 0..100 {
        if let Some(p) = seen.lock().unwrap().last().filter(|p| p.stage == want) {
            return p.clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never reached {want}: {:?}", seen.lock().unwrap());
}

fn saved_ids(home: &Path) -> Vec<RoomId> {
    load_saved_rooms(home).unwrap().into_iter().map(|r| r.room_id).collect()
}

struct Fixture {
    _host_home: tempfile::TempDir,
    home: tempfile::TempDir,
    rooms: HostedRooms,
    room: RoomId,
    invite: String,
    joins: Joins,
    tokens: Arc<dyn TokenStore>,
}

async fn fixture() -> Fixture {
    let host_home = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(host_home.path().to_path_buf(), loopback());
    let (room, invite) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let joins = Joins::new(home.path().to_path_buf(), tokens.clone(), true);
    Fixture { _host_home: host_home, home, rooms, room, invite: invite.encode(), joins, tokens }
}

#[tokio::test]
async fn join_emits_waiting_then_approved() {
    let f = fixture().await;
    let (sink, seen) = collector();
    let ticket = f.joins.start(&f.invite, "가", sink).await.unwrap();
    assert_eq!(ticket.room_name, "팀");
    assert_eq!(seen.lock().unwrap()[0].stage, "waiting");
    assert_eq!(seen.lock().unwrap()[0].join_id, ticket.join_id);
    f.rooms.approve(&f.room, &MemberId(ticket.member_id.clone())).unwrap();
    let done = last_stage(&seen, "approved").await;
    assert_eq!(done.join_id, ticket.join_id);
    assert_eq!(saved_ids(f.home.path()), vec![f.room.clone()]);
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn rejected_join_ends_rejected() {
    let f = fixture().await;
    let (sink, seen) = collector();
    let ticket = f.joins.start(&f.invite, "가", sink).await.unwrap();
    f.rooms.reject(&f.room, &MemberId(ticket.member_id)).unwrap();
    let done = last_stage(&seen, "rejected").await;
    assert_eq!(done.message, "방장이 참여를 거절했습니다.");
    assert!(saved_ids(f.home.path()).is_empty());
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn bad_invite_is_immediate_error() {
    let f = fixture().await;
    let (sink, seen) = collector();
    let e = f.joins.start("xyz", "가", sink).await.unwrap_err();
    assert!(e.message.starts_with("초대 코드를 읽을 수 없습니다"), "{}", e.message);
    assert!(seen.lock().unwrap().is_empty());
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn cancel_leaves_no_saved_room() {
    let f = fixture().await;
    let (sink, seen) = collector();
    let ticket = f.joins.start(&f.invite, "가", sink).await.unwrap();
    f.joins.cancel(&ticket.join_id).await;
    f.rooms.approve(&f.room, &MemberId(ticket.member_id)).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(saved_ids(f.home.path()).is_empty());
    let stages: Vec<_> = seen.lock().unwrap().iter().map(|p| p.stage.clone()).collect();
    assert_eq!(stages, vec!["waiting"]);
    // Cancelling an unknown or finished join is harmless.
    f.joins.cancel(&ticket.join_id).await;
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn self_join_is_auto_approved_and_saved() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (room, _) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    self_join(home.path(), &rooms, &room, "내 PC", tokens.clone()).await.unwrap();
    let saved = load_saved_rooms(home.path()).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].room_id, room);
    assert!(tokens.get(&room, &saved[0].member_id).unwrap().is_some());
    let members = rooms.with(&room, |h| h.members().unwrap()).unwrap();
    assert!(members.iter().any(|m| m.name == "내 PC" && m.status == "approved"), "{members:?}");
    let e = self_join(home.path(), &rooms, &RoomId("other".into()), "내 PC", tokens).await.unwrap_err();
    assert_eq!(e.message, "이 PC 가 방장인 방이 아닙니다.");
    rooms.shutdown_all().await;
}

#[tokio::test]
async fn reused_invite_fails() {
    let f = fixture().await;
    let (sink, _seen) = collector();
    f.joins.start(&f.invite, "가", sink.clone()).await.unwrap();
    let e = f.joins.start(&f.invite, "나", sink).await.unwrap_err();
    assert!(e.message.contains("이미 사용된 초대 코드"), "{}", e.message);
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn cancel_after_approval_forgets_saved_room_and_token() {
    let f = fixture().await;
    let (sink, _seen) = collector();
    let ticket = f.joins.start(&f.invite, "가", sink).await.unwrap();
    // The join was approved and saved, but its outcome was not reported yet.
    let member = MemberId(ticket.member_id.clone());
    let saved = member::SavedRoom {
        room_id: f.room.clone(),
        room_name: "팀".into(),
        addr: "127.0.0.1".parse().unwrap(),
        port: 1,
        fingerprint: [0; 32],
        member_id: member.clone(),
    };
    member::save_room(f.home.path(), &saved).unwrap();
    f.tokens.set(&f.room, &member, "tok").unwrap();
    f.joins.cancel(&ticket.join_id).await;
    assert!(saved_ids(f.home.path()).is_empty());
    assert!(f.tokens.get(&f.room, &member).unwrap().is_none());
    f.rooms.shutdown_all().await;
}

#[tokio::test]
async fn self_join_twice_creates_one_member() {
    let home = tempfile::tempdir().unwrap();
    let rooms = HostedRooms::new(home.path().to_path_buf(), loopback());
    let (room, _) = rooms.create("팀", Autonomy::A, &[]).await.unwrap();
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    self_join(home.path(), &rooms, &room, "내 PC", tokens.clone()).await.unwrap();
    self_join(home.path(), &rooms, &room, "내 PC", tokens).await.unwrap();
    assert_eq!(load_saved_rooms(home.path()).unwrap().len(), 1);
    let members = rooms.with(&room, |h| h.members().unwrap()).unwrap();
    assert_eq!(members.iter().filter(|m| m.name == "내 PC").count(), 1, "{members:?}");
    rooms.shutdown_all().await;
}
