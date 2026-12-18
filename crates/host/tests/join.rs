mod common;

use common::{pinned_client, start, url};
use proto::MemberId;
use serde_json::{json, Value};

async fn join(c: &reqwest::Client, h: &host::HostHandle, secret: &str) -> reqwest::Response {
    c.post(url(h, "/v1/join")).json(&json!({"secret": secret, "member_name": "민수"})).send().await.unwrap()
}

#[tokio::test]
async fn join_requires_approval_then_issues_token() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let mut events = h.subscribe();
    let inv = h.create_invite();
    assert_eq!(inv.port, h.addr.port());
    assert_eq!(inv.fingerprint, h.fingerprint);

    let r = join(&c, &h, &inv.secret).await;
    assert_eq!(r.status(), 202);
    let body: Value = r.json().await.unwrap();
    let member_id = MemberId(body["member_id"].as_str().unwrap().to_string());
    let poll = body["poll_token"].as_str().unwrap().to_string();
    assert!(matches!(events.recv().await.unwrap(), proto::Event::MemberPending { .. }));

    let poll_url = url(&h, &format!("/v1/join/{member_id}?poll_token={poll}"));
    let st: Value = c.get(&poll_url).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["status"], "pending");
    assert!(st.get("token").is_none());

    h.approve(&member_id).unwrap();
    let st: Value = c.get(&poll_url).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["status"], "approved");
    let token = st["token"].as_str().unwrap().to_string();

    let room = c.get(url(&h, "/v1/room")).bearer_auth(&token).send().await.unwrap();
    assert_eq!(room.status(), 200);
    let room: Value = room.json().await.unwrap();
    assert_eq!(room["name"], "테스트방");

    // No or wrong token is rejected.
    assert_eq!(c.get(url(&h, "/v1/room")).send().await.unwrap().status(), 401);
    assert_eq!(c.get(url(&h, "/v1/room")).bearer_auth("nope").send().await.unwrap().status(), 401);
    // Wrong poll token reveals nothing.
    let bad = url(&h, &format!("/v1/join/{member_id}?poll_token=wrong"));
    assert_eq!(c.get(&bad).send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn rejected_member_gets_no_token() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let inv = h.create_invite();
    let body: Value = join(&c, &h, &inv.secret).await.json().await.unwrap();
    let member_id = MemberId(body["member_id"].as_str().unwrap().to_string());
    h.reject(&member_id).unwrap();
    let poll_url = url(&h, &format!("/v1/join/{member_id}?poll_token={}", body["poll_token"].as_str().unwrap()));
    let st: Value = c.get(&poll_url).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["status"], "rejected");
    assert!(st.get("token").is_none());
    assert!(h.approve(&member_id).is_err());
}

#[tokio::test]
async fn invite_is_single_use() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let inv = h.create_invite();
    assert_eq!(join(&c, &h, &inv.secret).await.status(), 202);
    let second = join(&c, &h, &inv.secret).await;
    assert_eq!(second.status(), 410);
    let b: Value = second.json().await.unwrap();
    assert_eq!(b["error"], "invite_used");
}

#[tokio::test]
async fn forged_secret_creates_no_pending_member() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let r = join(&c, &h, "forged").await;
    assert_eq!(r.status(), 403);
    let b: Value = r.json().await.unwrap();
    assert_eq!(b["error"], "invite_invalid");
    let db = rusqlite::Connection::open(dir.path().join("host.db")).unwrap();
    let n: i64 = db.query_row("SELECT COUNT(*) FROM members", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn secrets_and_tokens_are_not_stored_in_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let inv = h.create_invite();
    let body: Value = join(&c, &h, &inv.secret).await.json().await.unwrap();
    let member_id = MemberId(body["member_id"].as_str().unwrap().to_string());
    h.approve(&member_id).unwrap();
    let poll_url = url(&h, &format!("/v1/join/{member_id}?poll_token={}", body["poll_token"].as_str().unwrap()));
    let st: Value = c.get(&poll_url).send().await.unwrap().json().await.unwrap();
    let token = st["token"].as_str().unwrap().to_string();
    // The token is delivered once only.
    let again: Value = c.get(&poll_url).send().await.unwrap().json().await.unwrap();
    assert!(again.get("token").is_none());

    let db = rusqlite::Connection::open(dir.path().join("host.db")).unwrap();
    let dump: String = db
        .query_row(
            "SELECT (SELECT group_concat(code_hash) FROM invites) || (SELECT group_concat(token_hash || poll_hash) FROM members)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!dump.contains(&inv.secret) && !dump.contains(&token));
}

#[tokio::test]
async fn fingerprint_stable_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let h1 = start(dir.path()).await;
    let fp1 = h1.fingerprint;
    h1.shutdown().await;
    let h2 = start(dir.path()).await;
    assert_eq!(fp1, h2.fingerprint);
    // A client pinned to the old fingerprint still connects.
    let c = pinned_client(fp1);
    assert_eq!(c.get(url(&h2, "/v1/room")).send().await.unwrap().status(), 401);
    // A client pinned to anything else does not.
    let other = pinned_client([0u8; 32]);
    assert!(other.get(url(&h2, "/v1/room")).send().await.is_err());
}

#[tokio::test]
async fn invite_carries_advertised_address() {
    let dir = tempfile::tempdir().unwrap();
    let h = common::start_configured(dir.path(), |c| c.advertise_addr = Some("192.168.0.23".parse().unwrap())).await;
    let inv = h.create_invite();
    assert_eq!(inv.addr, "192.168.0.23".parse::<std::net::IpAddr>().unwrap());
    assert_eq!(inv.port, h.addr.port());
    assert_eq!(h.addr.ip(), "127.0.0.1".parse::<std::net::IpAddr>().unwrap(), "still bound where asked");
    h.shutdown().await;
}

#[tokio::test]
async fn shutdown_closes_event_sockets() {
    use futures_util::StreamExt;
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_member, token) = common::join_member(&h, &c, "민수").await;
    let mut ws = common::ws_connect(&h, &token).await.unwrap();
    h.shutdown().await;
    let ended = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "event socket stayed open after shutdown");
}

#[tokio::test]
async fn pending_members_lists_undecided_joins() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let first: Value = join(&c, &h, &h.create_invite().secret).await.json().await.unwrap();
    let second: Value = join(&c, &h, &h.create_invite().secret).await.json().await.unwrap();
    let id = |v: &Value| MemberId(v["member_id"].as_str().unwrap().to_string());
    let pending = h.pending_members().unwrap();
    assert_eq!(pending.iter().map(|(m, n)| (m.clone(), n.as_str())).collect::<Vec<_>>(), vec![(id(&first), "민수"), (id(&second), "민수")]);
    h.approve(&id(&first)).unwrap();
    assert_eq!(h.pending_members().unwrap().len(), 1);
}

#[tokio::test]
async fn reopening_reports_the_stored_room() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    assert_eq!(h.opened, host::RoomOpened::Created);
    let fp = h.fingerprint;
    h.shutdown().await;
    let mut cfg = host::HostConfig::new(dir.path().to_path_buf(), "127.0.0.1:0".parse().unwrap(), "새이름".into());
    cfg.room_max = proto::Autonomy::B;
    let h = host::start_host(cfg).await.unwrap();
    assert_eq!(h.opened, host::RoomOpened::Reopened { requested_name: "새이름".into() });
    assert_eq!(h.room_name(), "테스트방");
    assert_eq!(h.room_max(), proto::Autonomy::B);
    assert_eq!(h.fingerprint, fp);
    h.shutdown().await;
}

#[tokio::test]
async fn members_lists_pending_and_approved_with_online_flag() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (approved, token) = common::join_member(&h, &c, "지수").await;
    let r = join(&c, &h, &h.create_invite().secret).await;
    let body: Value = r.json().await.unwrap();
    let pending = MemberId(body["member_id"].as_str().unwrap().to_string());
    // A rejected member is not listed.
    let r = join(&c, &h, &h.create_invite().secret).await;
    let body: Value = r.json().await.unwrap();
    h.reject(&MemberId(body["member_id"].as_str().unwrap().to_string())).unwrap();

    let list = h.members().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!((&list[0].id, list[0].name.as_str(), list[0].status.as_str(), list[0].online), (&approved, "지수", "approved", false));
    assert_eq!((&list[1].id, list[1].name.as_str(), list[1].status.as_str(), list[1].online), (&pending, "민수", "pending", false));

    let _ws = common::ws_connect(&h, &token).await.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !h.members().unwrap()[0].online {
        assert!(std::time::Instant::now() < deadline, "member never showed online");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let list = h.members().unwrap();
    assert!(list[0].online && !list[1].online, "{list:?}");
}

#[tokio::test]
async fn room_id_matches_room_info() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, token) = common::join_member(&h, &c, "지수").await;
    let room: Value = c.get(url(&h, "/v1/room")).bearer_auth(&token).send().await.unwrap().json().await.unwrap();
    assert_eq!(room["id"].as_str().unwrap(), h.room_id().as_str());
}
