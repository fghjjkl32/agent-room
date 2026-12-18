//! Creating, joining and leaving rooms from the app (Task 11 commands).

use appcore::hosted::NetCfg;
use appcore::serve_sup::ServeSupervisor;
use appcore::{App, AppConfig};
use cli::ServeOptions;
use member::{MemoryTokenStore, TokenStore};
use proto::RoomId;
use runner::StaticCreds;
use std::path::Path;
use std::sync::Arc;

fn app(home: &Path) -> App {
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let (h, t) = (home.to_path_buf(), tokens.clone());
    // Never started in these tests.
    let serve = ServeSupervisor::new(Box::new(move || ServeOptions::new(h.clone(), t.clone(), Arc::new(StaticCreds { github: None, bitbucket: None }))));
    App::new(AppConfig { home: home.to_path_buf(), tokens, net: NetCfg { allow_loopback: true, mdns: false, first_port: 0, ifaces: None }, download_dir: home.join("받은 파일"), human_needed: None }, serve)
}

#[tokio::test]
async fn create_room_self_joins_and_leave_forgets() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path());
    let created = a.create_room(" 웹팀 ", "A", &[]).await.unwrap();
    assert!(created.room.is_host);
    assert_eq!(created.room.name, "웹팀");
    assert!(!created.invite.is_empty());
    let id = RoomId(created.room.room_id.clone());
    // The self-join is approved at once and saved like any other join.
    assert!(member::load_saved_rooms(dir.path()).unwrap().iter().any(|r| r.room_id == id));
    assert_eq!(a.create_room("  ", "A", &[]).await.unwrap_err().message, "이름을 적어 주세요.");
    assert!(a.create_room("x", "Z", &[]).await.is_err());

    a.leave_room(&id).await.unwrap();
    assert!(member::load_saved_rooms(dir.path()).unwrap().is_empty());
    assert_eq!(a.leave_room(&id).await.unwrap_err().message, "이 PC 가 참여한 방이 아닙니다.");
    // Still hosted after leaving.
    assert!(a.hosted.is_host(&id));
    a.hosted.shutdown_all().await;
}
