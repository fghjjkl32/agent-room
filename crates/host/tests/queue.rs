mod common;

use common::*;
use futures_util::StreamExt;
use host::ManualClock;
use proto::{Event, FinishRequest, NewTask, Target, TaskState};
use std::sync::Arc;
use std::time::Duration;

async fn next_event(ws: &mut common::Ws) -> Event {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").unwrap().unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

#[tokio::test]
async fn concurrent_claims_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼1").await;
    let (_, t3) = join_member(&h, &c, "일꾼2").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w1 = register_agent(&h, &c, &t2, "w1", vec![cap("web", "/w/web", None)]).await;
    let w2 = register_agent(&h, &c, &t3, "w2", vec![cap("web", "/w/web2", None)]).await;
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Capability("web".into()))).await;
    let (a, b) = tokio::join!(claim(&h, &c, &t2, &id, &w1), claim(&h, &c, &t3, &id, &w2));
    let mut codes = [a.status().as_u16(), b.status().as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409]);
    let view = get_task(&h, &c, &t1, &id).await;
    assert_eq!(view.state, TaskState::Claimed);
    assert!(view.claimed_by == Some(w1) || view.claimed_by == Some(w2));
    h.shutdown().await;
}

#[tokio::test]
async fn expired_lease_requeues() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::starting_now());
    let h = start_with_clock(dir.path(), clock.clone()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    let mut ws = ws_connect(&h, &t2).await.unwrap();
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Capability("web".into()))).await;
    assert_eq!(next_event(&mut ws).await, Event::TaskAvailable { task_id: id.clone() });
    let lease = claim_lease(&h, &c, &t2, &id, &w).await;
    assert_eq!(next_event(&mut ws).await, Event::TaskStateChanged { task_id: id.clone(), state: TaskState::Claimed });

    // A heartbeat extends the lease: 100 s + 100 s later it is still held.
    clock.advance(100_000);
    let r = heartbeat(&h, &c, &t2, &id, &lease).await;
    assert_eq!(r.status(), 200);
    clock.advance(100_000);
    assert_eq!(h.sweep_now().unwrap(), 0);
    assert_eq!(get_task(&h, &c, &t1, &id).await.state, TaskState::Claimed);

    clock.advance(21_000);
    assert_eq!(h.sweep_now().unwrap(), 1);
    let view = get_task(&h, &c, &t1, &id).await;
    assert_eq!(view.state, TaskState::Queued);
    assert_eq!(view.claimed_by, None);
    assert_eq!(next_event(&mut ws).await, Event::TaskStateChanged { task_id: id.clone(), state: TaskState::Queued });
    assert_eq!(next_event(&mut ws).await, Event::TaskAvailable { task_id: id.clone() });
    // The worker no longer owns it: heartbeat/finish are refused.
    let r = heartbeat(&h, &c, &t2, &id, &lease).await;
    assert_eq!(r.status(), 409);
    h.shutdown().await;
}

#[tokio::test]
async fn stale_lease_cannot_finish_reclaimed_task() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::starting_now());
    let h = start_with_clock(dir.path(), clock.clone()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Agent(w.clone()))).await;
    let old = claim_lease(&h, &c, &t2, &id, &w).await;
    clock.advance(121_000);
    assert_eq!(h.sweep_now().unwrap(), 1);
    let new = claim_lease(&h, &c, &t2, &id, &w).await;
    assert_ne!(old, new);

    let r = finish(&h, &c, &t2, &id, TaskState::Done, "late", &old).await;
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<serde_json::Value>().await.unwrap()["error"], "stale_lease");
    assert_eq!(heartbeat(&h, &c, &t2, &id, &old).await.status(), 409);
    let v = get_task(&h, &c, &t1, &id).await;
    assert_eq!((v.state, v.claimed_by), (TaskState::Claimed, Some(w)));
    assert_eq!(finish(&h, &c, &t2, &id, TaskState::Done, "ok", &new).await.status(), 200);
    h.shutdown().await;
}

#[tokio::test]
async fn restart_requeues_stale_claims() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::starting_now());
    let h = start_with_clock(dir.path(), clock.clone()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Capability("web".into()))).await;
    assert_eq!(claim(&h, &c, &t2, &id, &w).await.status(), 200);
    let fp = h.fingerprint;
    h.shutdown().await;

    clock.advance(121_000);
    let h = start_with_clock(dir.path(), clock.clone()).await;
    assert_eq!(h.fingerprint, fp);
    let c = pinned_client(h.fingerprint);
    assert_eq!(get_task(&h, &c, &t1, &id).await.state, TaskState::Queued);
    h.shutdown().await;
}

#[tokio::test]
async fn direct_task_waits_for_offline_agent() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "대상").await;
    let (_, t3) = join_member(&h, &c, "구경꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let target = register_agent(&h, &c, &t2, "target", vec![cap("web", "/w/web", None)]).await;
    let mut bystander = ws_connect(&h, &t3).await.unwrap();
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Agent(target.clone()))).await;
    assert_eq!(get_task(&h, &c, &t1, &id).await.state, TaskState::Queued);
    h.sweep_now().unwrap();
    assert_eq!(get_task(&h, &c, &t1, &id).await.state, TaskState::Queued);

    let mut ws = ws_connect(&h, &t2).await.unwrap();
    assert_eq!(next_event(&mut ws).await, Event::TaskAvailable { task_id: id.clone() });
    // A member that is not the target never hears about it.
    h.set_scope_rules(vec![]).unwrap();
    assert_eq!(next_event(&mut bystander).await, Event::ScopeChanged);
    // Someone else's agent cannot take a direct task.
    let other = register_agent(&h, &c, &t3, "other", vec![]).await;
    let r = claim(&h, &c, &t3, &id, &other).await;
    assert_eq!(r.status(), 403);
    assert_eq!(claim(&h, &c, &t2, &id, &target).await.status(), 200);
    h.shutdown().await;
}

#[tokio::test]
async fn capability_task_goes_only_to_members_with_that_capability() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "웹").await;
    let (_, t3) = join_member(&h, &c, "다른").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    register_agent(&h, &c, &t3, "o", vec![cap("api", "/w/api", None)]).await;
    let mut ws2 = ws_connect(&h, &t2).await.unwrap();
    let mut ws3 = ws_connect(&h, &t3).await.unwrap();
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Capability("web".into()))).await;
    assert_eq!(next_event(&mut ws2).await, Event::TaskAvailable { task_id: id });
    h.set_scope_rules(vec![]).unwrap();
    assert_eq!(next_event(&mut ws3).await, Event::ScopeChanged);
    h.shutdown().await;
}

#[tokio::test]
async fn runner_session_cannot_create_task() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let r = c
        .post(url(&h, "/v1/tasks"))
        .bearer_auth(&t1)
        .header("X-Agent-Session", "runner-abc")
        .json(&new_task(&req, Target::Capability("web".into())))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v["error"], "runner_cannot_request");
    h.shutdown().await;
}

#[tokio::test]
async fn autonomy_b_rejected_in_v1() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    for a in [proto::Autonomy::B, proto::Autonomy::C] {
        let t = NewTask { autonomy: Some(a), ..new_task(&req, Target::Capability("web".into())) };
        let r = c.post(url(&h, "/v1/tasks")).bearer_auth(&t1).json(&t).send().await.unwrap();
        assert_eq!(r.status(), 422);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["error"], "autonomy_not_supported");
    }
    let t = NewTask { autonomy: Some(proto::Autonomy::A), ..new_task(&req, Target::Capability("web".into())) };
    let id = create_task(&h, &c, &t1, &t).await;
    assert_eq!(get_task(&h, &c, &t1, &id).await.autonomy, proto::Autonomy::A);
    h.shutdown().await;
}

#[tokio::test]
async fn create_rejects_foreign_requester_agent() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "a").await;
    let (_, t2) = join_member(&h, &c, "b").await;
    register_agent(&h, &c, &t1, "a1", vec![]).await;
    let b1 = register_agent(&h, &c, &t2, "b1", vec![]).await;
    let r = c.post(url(&h, "/v1/tasks")).bearer_auth(&t1).json(&new_task(&b1, Target::Capability("x".into()))).send().await.unwrap();
    assert_eq!(r.status(), 403);
    assert_eq!(c.get(url(&h, "/v1/tasks/nope")).bearer_auth(&t1).send().await.unwrap().status(), 404);
    h.shutdown().await;
}

#[tokio::test]
async fn claim_rejected_when_capability_out_of_scope() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Capability("web".into()))).await;
    h.set_scope_rules(vec![proto::ScopeRule::Folder("/elsewhere".into())]).unwrap();
    let r = claim(&h, &c, &t2, &id, &w).await;
    assert_eq!(r.status(), 403);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v["error"], "out_of_scope");
    assert_eq!(get_task(&h, &c, &t1, &id).await.state, TaskState::Queued);
    // An agent without that capability at all is refused too, and unknown tasks are 404.
    let (_, t3) = join_member(&h, &c, "다른").await;
    let o = register_agent(&h, &c, &t3, "o", vec![]).await;
    assert_eq!(claim(&h, &c, &t3, &id, &o).await.status(), 403);
    let nope = proto::TaskId("nope".into());
    assert_eq!(claim(&h, &c, &t3, &nope, &o).await.status(), 404);
    h.shutdown().await;
}

#[tokio::test]
async fn finish_keeps_failed_tasks_visible_and_only_claimer_may_finish() {
    let dir = tempfile::tempdir().unwrap();
    let h = start(dir.path()).await;
    let c = pinned_client(h.fingerprint);
    let (_, t1) = join_member(&h, &c, "요청자").await;
    let (_, t2) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t1, "req", vec![]).await;
    let w = register_agent(&h, &c, &t2, "w", vec![cap("web", "/w/web", None)]).await;
    let id = create_task(&h, &c, &t1, &new_task(&req, Target::Agent(w.clone()))).await;
    let lease = std::sync::Mutex::new(String::new());
    let fin = |state, body: &str| FinishRequest { state, body: body.into(), lease_id: lease.lock().unwrap().clone() };
    let post = |tok: &str, f: FinishRequest| {
        let c = c.clone();
        let u = url(&h, &format!("/v1/tasks/{id}/finish"));
        let tok = tok.to_string();
        async move { c.post(u).bearer_auth(tok).json(&f).send().await.unwrap().status().as_u16() }
    };
    assert_eq!(post(&t2, fin(TaskState::Done, "x")).await, 409, "not claimed yet");
    *lease.lock().unwrap() = claim_lease(&h, &c, &t2, &id, &w).await;
    assert_eq!(post(&t1, fin(TaskState::Done, "x")).await, 403, "not the claimer");
    assert_eq!(post(&t2, fin(TaskState::Queued, "x")).await, 400);
    assert_eq!(post(&t2, fin(TaskState::Failed, "boom")).await, 200);
    let v = get_task(&h, &c, &t1, &id).await;
    assert_eq!((v.state, v.result.as_deref()), (TaskState::Failed, Some("boom")));
    assert_eq!(post(&t2, fin(TaskState::Done, "again")).await, 409);
    h.shutdown().await;
}
