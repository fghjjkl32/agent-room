mod common;

use common::{join_member, pinned_client, start, url, ws_connect};
use futures_util::StreamExt;
use proto::{AgentInfo, AgentRegistration, AgentStatus, CapabilityInfo, Event, RegisterAgentsResponse, ScopeRule};
use std::time::Duration;

fn cap(name: &str, workdir: &str, repo: Option<&str>) -> CapabilityInfo {
    CapabilityInfo {
        name: name.into(),
        kind: "code".into(),
        workdir: workdir.into(),
        repo: repo.map(Into::into),
        home: "/Users/me".into(),
    }
}

fn reg(name: &str, caps: Vec<CapabilityInfo>) -> Vec<AgentRegistration> {
    vec![AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: caps }]
}

async fn put(c: &reqwest::Client, h: &host::HostHandle, token: &str, body: &[AgentRegistration]) -> RegisterAgentsResponse {
    let r = c.put(url(h, "/v1/agents")).bearer_auth(token).json(body).send().await.unwrap();
    assert_eq!(r.status(), 200);
    r.json().await.unwrap()
}

async fn list(c: &reqwest::Client, h: &host::HostHandle, token: &str) -> Vec<AgentInfo> {
    c.get(url(h, "/v1/agents")).bearer_auth(token).send().await.unwrap().json().await.unwrap()
}

#[tokio::test]
async fn capability_outside_room_scope_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, token) = join_member(&h, &c, "민수").await;
    h.set_scope_rules(vec![ScopeRule::Folder("/work/allowed".into())]).unwrap();
    assert_eq!(h.scope_rules().unwrap(), vec![ScopeRule::Folder("/work/allowed".into())]);

    let resp = put(&c, &h, &token, &reg("민수-claude", vec![cap("web", "/work/allowed/web", None), cap("secret", "/other/x", None)])).await;
    assert_eq!(resp.rejected.len(), 1);
    assert_eq!(resp.rejected[0].agent, "민수-claude");
    assert_eq!(resp.rejected[0].capability, "secret");
    assert_eq!(resp.rejected[0].reason, "out_of_room_scope");

    let agents = list(&c, &h, &token).await;
    assert_eq!(agents.len(), 1);
    let names: Vec<_> = agents[0].capabilities.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["web"]);

    // Rules are visible to members and survive in the store.
    let room: serde_json::Value = c.get(url(&h, "/v1/room")).bearer_auth(&token).send().await.unwrap().json().await.unwrap();
    assert_eq!(room["scope_rules"], serde_json::json!([{"folder": "/work/allowed"}]));
    h.shutdown().await;
}

#[tokio::test]
async fn changing_room_scope_unregisters_capability() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, token) = join_member(&h, &c, "민수").await;
    let mut events = h.subscribe();
    let caps = vec![cap("web", "/w/web", Some("github.com/exampleco/web")), cap("other", "/w/other", Some("github.com/acme/other"))];
    assert!(put(&c, &h, &token, &reg("a1", caps)).await.rejected.is_empty());
    let before = list(&c, &h, &token).await;
    assert_eq!(before[0].capabilities.len(), 2);

    h.set_scope_rules(vec![ScopeRule::Repo("github.com/exampleco/*".into())]).unwrap();
    assert_eq!(events.recv().await.unwrap(), Event::ScopeChanged);
    let after = list(&c, &h, &token).await;
    assert_eq!(after[0].id, before[0].id, "agent keeps its id");
    let names: Vec<_> = after[0].capabilities.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["web"]);

    // Loosening the rules re-admits what the member originally submitted.
    h.set_scope_rules(vec![]).unwrap();
    assert_eq!(list(&c, &h, &token).await[0].capabilities.len(), 2);
    h.shutdown().await;
}

#[tokio::test]
async fn re_registering_replaces_agents_and_keeps_ids_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, token) = join_member(&h, &c, "민수").await;
    let mut both = reg("a1", vec![cap("x", "/w/x", None)]);
    both.extend(reg("a2", vec![]));
    put(&c, &h, &token, &both).await;
    let first = list(&c, &h, &token).await;
    assert_eq!(first.len(), 2);
    put(&c, &h, &token, &reg("a1", vec![cap("y", "/w/y", None)])).await;
    let second = list(&c, &h, &token).await;
    assert_eq!(second.len(), 1);
    let old = first.iter().find(|a| a.name == "a1").unwrap();
    assert_eq!(second[0].id, old.id);
    assert_eq!(second[0].capabilities[0].name, "y");
    // Unauthenticated callers get nothing.
    assert_eq!(c.get(url(&h, "/v1/agents")).send().await.unwrap().status(), 401);
    h.shutdown().await;
}

#[tokio::test]
async fn agent_offline_until_ws_connects() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, token) = join_member(&h, &c, "민수").await;
    put(&c, &h, &token, &reg("a1", vec![])).await;
    assert_eq!(list(&c, &h, &token).await[0].status, AgentStatus::Offline);

    let mut ws = ws_connect(&h, &token).await.unwrap();
    assert_eq!(list(&c, &h, &token).await[0].status, AgentStatus::Online);

    // Bus events reach the connected member as JSON text frames.
    h.set_scope_rules(vec![]).unwrap();
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    let ev: Event = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(ev, Event::ScopeChanged);

    // A second connection (reconnect) keeps the member online after the first closes.
    let ws2 = ws_connect(&h, &token).await.unwrap();
    drop(ws);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(list(&c, &h, &token).await[0].status, AgentStatus::Online);
    drop(ws2);
    let mut offline = false;
    for _ in 0..50 {
        if list(&c, &h, &token).await[0].status == AgentStatus::Offline {
            offline = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(offline, "agent goes offline after the last WS closes");
    h.shutdown().await;
}

#[tokio::test]
async fn ws_requires_bearer_token() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    assert!(ws_connect(&h, "nope").await.is_err());
    h.shutdown().await;
}

#[tokio::test]
async fn agent_busy_while_claim_held() {
    use common::{claim, create_task, new_task, register_agent};
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![]).await;
    let _ws = ws_connect(&h, &t2).await.unwrap();
    let status = |id: proto::AgentId| {
        let (c, h, t) = (c.clone(), &h, t1.clone());
        async move { list(&c, h, &t).await.into_iter().find(|a| a.id == id).unwrap().status }
    };
    assert_eq!(status(w.clone()).await, AgentStatus::Online);
    let id = create_task(&h, &c, &t1, &new_task(&req, proto::Target::Agent(w.clone()))).await;
    assert_eq!(claim(&h, &c, &t2, &id, &w).await.status(), 200);
    assert_eq!(status(w.clone()).await, AgentStatus::Busy);
    let fin = proto::FinishRequest { state: proto::TaskState::Done, body: "ok".into() };
    let r = c.post(url(&h, &format!("/v1/tasks/{id}/finish"))).bearer_auth(&t2).json(&fin).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(status(w).await, AgentStatus::Online);
    h.shutdown().await;
}
