mod common;

use common::*;
use proto::{
    AnsweredBy, ItemState, Message, MessageId, MsgKind, PostMessage, TaskId, TaskState,
    WorkspaceChanges, WorkspaceId, WorkspaceItem, WorkspaceMessage, WorkspacePhase,
    WorkspaceSnapshot, WorkspaceState, WorkspaceSummary, WsMsgKind,
};
use serde_json::{json, Value};

async fn send(
    fx: &WsFixture,
    method: reqwest::Method,
    token: &str,
    path: &str,
    body: Option<Value>,
) -> reqwest::Response {
    let mut r = fx.c.request(method, url(&fx.host, path)).bearer_auth(token);
    if let Some(b) = body {
        r = r.json(&b);
    }
    r.send().await.unwrap()
}

async fn post(fx: &WsFixture, token: &str, path: &str, body: Value) -> reqwest::Response {
    send(fx, reqwest::Method::POST, token, path, Some(body)).await
}

/// Status and error code of a failed call.
async fn err(r: reqwest::Response) -> (u16, String) {
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    (status, v["error"].as_str().unwrap_or("").to_string())
}

async fn ok(r: reqwest::Response) -> Value {
    let status = r.status();
    let text = r.text().await.unwrap();
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

async fn create_ws(fx: &WsFixture, invitees: &[&Member]) -> WorkspaceId {
    let members: Vec<_> = invitees.iter().map(|m| m.id.clone()).collect();
    let body = json!({"agent_id": fx.agent_id, "capability": "web", "title": "결제 화면", "members": members});
    let snap: WorkspaceSnapshot =
        serde_json::from_value(ok(post(fx, &fx.owner.token, "/v1/workspaces", body).await).await)
            .unwrap();
    snap.id
}

async fn raw(fx: &WsFixture, token: &str, id: &WorkspaceId) -> Vec<u8> {
    let r = send(
        fx,
        reqwest::Method::GET,
        token,
        &format!("/v1/workspaces/{id}"),
        None,
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()["content-type"].to_str().unwrap(),
        "application/json"
    );
    r.bytes().await.unwrap().to_vec()
}

async fn snap(fx: &WsFixture, token: &str, id: &WorkspaceId) -> WorkspaceSnapshot {
    serde_json::from_slice(&raw(fx, token, id).await).unwrap()
}

async fn request(fx: &WsFixture, who: &Member, id: &WorkspaceId, body: &str) -> WorkspaceItem {
    let r = post(
        fx,
        &who.token,
        &format!("/v1/workspaces/{id}/requests"),
        json!({ "body": body }),
    )
    .await;
    serde_json::from_value(ok(r).await).unwrap()
}

async fn ws_post(fx: &WsFixture, who: &Member, id: &WorkspaceId, body: Value) -> reqwest::Response {
    post(
        fx,
        &who.token,
        &format!("/v1/workspaces/{id}/messages"),
        body,
    )
    .await
}

/// Claims the item as the owner's agent and returns the lease.
async fn start_item(fx: &WsFixture, item: &TaskId) -> String {
    claim_lease(&fx.host, &fx.c, &fx.owner.token, item, &fx.agent_id).await
}

/// The owner's agent asks a question in the item's thread; returns the mirrored message id.
async fn ask(fx: &WsFixture, id: &WorkspaceId, item: &TaskId, body: &str) -> MessageId {
    let q = PostMessage {
        from: fx.agent_id.clone(),
        kind: MsgKind::Question,
        body: body.into(),
        needs_human: false,
        answered_by: None,
    };
    let r =
        fx.c.post(url(&fx.host, &format!("/v1/tasks/{item}/messages")))
            .bearer_auth(&fx.owner.token)
            .json(&q)
            .send()
            .await
            .unwrap();
    let posted: Message = r.json().await.unwrap();
    assert!(
        posted.needs_human,
        "workspace questions always need a human"
    );
    let s = snap(fx, &fx.owner.token, id).await;
    s.conversation
        .iter()
        .find(|m| m.kind == WsMsgKind::Question && m.body == body)
        .expect("question mirrored into the conversation")
        .id
        .clone()
}

fn changes(head: &str, after: &TaskId) -> WorkspaceChanges {
    WorkspaceChanges {
        head: head.into(),
        files: vec![],
        files_omitted: 0,
        total_added: 0,
        total_removed: 0,
        commits: vec![],
        patch_artifact_id: None,
        patch_truncated: false,
        patch_error: None,
        after_item: after.clone(),
        at: 5,
    }
}

#[tokio::test]
async fn create_permissions() {
    let fx = ws_setup(4).await;
    let p = &fx.participants;
    let create = |token: String, body: Value| {
        let fx = &fx;
        async move { err(post(fx, &token, "/v1/workspaces", body).await).await }
    };
    let body = |cap: &str, title: &str, members: Vec<&Member>| {
        let ids: Vec<_> = members.iter().map(|m| m.id.clone()).collect();
        json!({"agent_id": fx.agent_id, "capability": cap, "title": title, "members": ids})
    };
    // Another member's agent.
    assert_eq!(
        create(p[0].token.clone(), body("web", "제목", vec![])).await,
        (403, "not_your_agent".into())
    );
    let owner = fx.owner.token.clone();
    assert_eq!(
        create(owner.clone(), body("lend", "제목", vec![])).await,
        (422, "not_code_capability".into())
    );
    assert_eq!(
        create(owner.clone(), body("nope", "제목", vec![])).await,
        (404, "unknown_capability".into())
    );
    assert_eq!(
        create(owner.clone(), body("web", "제목", p.iter().collect())).await,
        (422, "too_many_members".into())
    );
    let pending = join_pending(&fx.host, &fx.c, "대기자").await;
    let b = json!({"agent_id": fx.agent_id, "capability": "web", "title": "제목", "members": [pending]});
    assert_eq!(
        create(owner.clone(), b).await,
        (404, "unknown_member".into())
    );
    assert_eq!(
        create(owner.clone(), body("web", "", vec![])).await,
        (400, "bad_title".into())
    );
    assert_eq!(
        create(owner.clone(), body("web", &"가".repeat(81), vec![])).await,
        (400, "bad_title".into())
    );
    // 80 chars is fine; a second open workspace on the same capability is not.
    let r = post(
        &fx,
        &owner,
        "/v1/workspaces",
        body("web", &"가".repeat(80), vec![&p[0]]),
    )
    .await;
    let s: WorkspaceSnapshot = serde_json::from_value(ok(r).await).unwrap();
    assert_eq!(
        (s.seq, s.state, s.members.len()),
        (1, WorkspaceState::Open, 2)
    );
    assert_eq!(
        create(owner.clone(), body("web", "제목", vec![])).await,
        (409, "workspace_exists".into())
    );
}

#[tokio::test]
async fn list_shows_only_mine() {
    let fx = ws_setup(3).await;
    let p = &fx.participants;
    let id = create_ws(&fx, &[&p[0], &p[1], &p[2]]).await;
    let list = |token: String| {
        let fx = &fx;
        async move {
            let r = send(fx, reqwest::Method::GET, &token, "/v1/workspaces", None).await;
            serde_json::from_value::<Vec<WorkspaceSummary>>(ok(r).await).unwrap()
        }
    };
    assert!(list(fx.outsider.token.clone()).await.is_empty());
    let mine = list(p[1].token.clone()).await;
    assert_eq!(mine.len(), 1);
    assert_eq!(
        (
            mine[0].id.clone(),
            mine[0].member_count,
            mine[0].owner_name.as_str(),
            mine[0].phase,
            mine[0].seq
        ),
        (id.clone(), 4, "주인", WorkspacePhase::Idle, 1)
    );
    let r = send(
        &fx,
        reqwest::Method::GET,
        &fx.outsider.token,
        &format!("/v1/workspaces/{id}"),
        None,
    )
    .await;
    assert_eq!(err(r).await, (404, "unknown_workspace".into()));
}

#[tokio::test]
async fn request_limits() {
    let fx = ws_setup(2).await;
    let p = &fx.participants;
    let id = create_ws(&fx, &[&p[0], &p[1]]).await;
    let path = format!("/v1/workspaces/{id}/requests");
    for n in 0..5 {
        request(&fx, &p[0], &id, &format!("요청 {n}")).await;
    }
    let r = post(&fx, &p[0].token, &path, json!({"body": "여섯째"})).await;
    assert_eq!(err(r).await, (409, "queue_full".into()));
    // Another participant still has room of their own.
    request(&fx, &p[1], &id, "다른 사람").await;
    let r = post(&fx, &p[1].token, &path, json!({"body": "   "})).await;
    assert_eq!(err(r).await, (400, "empty_message".into()));
    let r = post(
        &fx,
        &p[1].token,
        &path,
        json!({"body": "a".repeat(64 * 1024 + 1)}),
    )
    .await;
    assert_eq!(err(r).await, (413, "message_too_large".into()));
    let r = post(&fx, &fx.outsider.token, &path, json!({"body": "몰래"})).await;
    assert_eq!(err(r).await, (404, "unknown_workspace".into()));
    let s = snap(&fx, &p[1].token, &id).await;
    assert_eq!(s.queue.len(), 6);
    assert_eq!(s.phase, WorkspacePhase::Queued);
}

#[tokio::test]
async fn cancel_rights() {
    let fx = ws_setup(2).await;
    let (a, b) = (&fx.participants[0], &fx.participants[1]);
    let id = create_ws(&fx, &[a, b]).await;
    let cancel = |who: &Member, item: &TaskId| {
        let (fx, token, path) = (
            &fx,
            who.token.clone(),
            format!("/v1/workspaces/{id}/requests/{item}/cancel"),
        );
        async move { post(fx, &token, &path, json!({})).await }
    };
    let running = request(&fx, a, &id, "먼저 할 일").await;
    let mine = request(&fx, a, &id, "버튼 색 바꾸기\n자세한 설명").await;
    let theirs = request(&fx, b, &id, "제목 바꾸기").await;
    start_item(&fx, &running.id).await;
    assert_eq!(
        err(cancel(b, &mine.id).await).await,
        (403, "not_your_item".into())
    );
    ok(cancel(a, &mine.id).await).await;
    ok(cancel(&fx.owner, &theirs.id).await).await;
    assert_eq!(
        err(cancel(&fx.owner, &running.id).await).await,
        (409, "not_queued".into())
    );
    assert_eq!(
        err(cancel(a, &mine.id).await).await,
        (409, "not_queued".into())
    );
    let s = snap(&fx, &a.token, &id).await;
    let cancelled = s.history.iter().find(|i| i.id == mine.id).unwrap();
    assert_eq!(cancelled.state, ItemState::Cancelled);
    assert!(cancelled.ended_at.is_some());
    assert!(s
        .conversation
        .iter()
        .any(|m| m.kind == WsMsgKind::System && m.body == "요청이 취소되었습니다: 버튼 색 바꾸기"));
    assert!(s.queue.is_empty());
    let task = get_task(&fx.host, &fx.c, &fx.owner.token, &mine.id).await;
    assert_eq!(
        (task.state, task.result.as_deref()),
        (TaskState::Failed, Some("취소되었습니다."))
    );
}

#[tokio::test]
async fn concurrent_answers_one_wins() {
    let fx = ws_setup(2).await;
    let (a, b) = (&fx.participants[0], &fx.participants[1]);
    let id = create_ws(&fx, &[a, b]).await;
    let item = request(&fx, a, &id, "색 정하기").await;
    start_item(&fx, &item.id).await;
    let q = ask(&fx, &id, &item.id, "어느 색으로 할까요?").await;
    assert_eq!(
        snap(&fx, &a.token, &id).await.phase,
        WorkspacePhase::WaitingAnswer
    );

    let path = url(&fx.host, &format!("/v1/workspaces/{id}/messages"));
    let spawn = |token: String, body: &'static str| {
        let (c, path, q) = (fx.c.clone(), path.clone(), q.clone());
        tokio::spawn(async move {
            let r = c
                .post(path)
                .bearer_auth(token)
                .json(&json!({"body": body, "reply_to": q}))
                .send()
                .await
                .unwrap();
            err(r).await
        })
    };
    let one = spawn(a.token.clone(), "파랑");
    let two = spawn(b.token.clone(), "빨강");
    let mut results = [one.await.unwrap(), two.await.unwrap()];
    results.sort();
    assert_eq!(results[0].0, 200);
    assert_eq!(results[1], (409, "already_answered".into()));

    let thread: Vec<Message> =
        fx.c.get(url(&fx.host, &format!("/v1/tasks/{}/messages", item.id)))
            .bearer_auth(&fx.owner.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    let answers: Vec<_> = thread
        .iter()
        .filter(|m| m.kind == MsgKind::Answer)
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].answered_by, Some(AnsweredBy::Human));
    assert_eq!(answers[0].from, fx.agent_id);

    let s = snap(&fx, &a.token, &id).await;
    assert_eq!(s.phase, WorkspacePhase::Running);
    let question = s.conversation.iter().find(|m| m.id == q).unwrap();
    assert!(question.answered);
    let ws_answers: Vec<_> = s
        .conversation
        .iter()
        .filter(|m| m.kind == WsMsgKind::Answer)
        .collect();
    assert_eq!(ws_answers.len(), 1);
    assert_eq!(ws_answers[0].reply_to.as_ref(), Some(&q));

    let chat: WorkspaceMessage =
        serde_json::from_value(ok(ws_post(&fx, a, &id, json!({"body": "안녕"})).await).await)
            .unwrap();
    assert_eq!(chat.kind, WsMsgKind::Chat);
    let r = ws_post(&fx, b, &id, json!({"body": "답", "reply_to": chat.id})).await;
    assert_eq!(err(r).await, (422, "not_a_question".into()));
    let r = ws_post(
        &fx,
        b,
        &id,
        json!({"body": "답", "reply_to": "no-such-message"}),
    )
    .await;
    assert_eq!(err(r).await, (404, "unknown_message".into()));
}

#[tokio::test]
async fn answer_at_thread_cap_is_paused() {
    let mut fx = ws_setup(1).await;
    // Same fixture, but on a host whose threads pause after two client messages.
    fx.host.shutdown().await;
    fx.host = start_configured(fx.dir.path(), |cfg| cfg.thread_cap = 2).await;
    fx.c = pinned_client(fx.host.fingerprint);
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let item = request(&fx, a, &id, "질문 많은 일").await;
    start_item(&fx, &item.id).await;
    let q1 = ask(&fx, &id, &item.id, "첫 질문").await;
    // The answer is the second client message: it lands and pauses the thread.
    ok(ws_post(&fx, a, &id, json!({"body": "첫 답", "reply_to": q1})).await).await;
    let s = snap(&fx, &a.token, &id).await;
    assert!(s.conversation.iter().any(|m| m.kind == WsMsgKind::System
        && m.body
            == "스레드 메시지 상한에 도달해 작업이 멈췄습니다. 주인이 이어 가기를 누르면 다시 시작합니다."));
    fx.host.resume_thread(&item.id).unwrap();
    let q2 = ask(&fx, &id, &item.id, "둘째 질문").await;
    ok(ws_post(&fx, a, &id, json!({"body": "둘째 답", "reply_to": q2})).await).await;
    let q3_thread =
        fx.c.post(url(&fx.host, &format!("/v1/tasks/{}/messages", item.id)))
            .bearer_auth(&fx.owner.token)
            .json(&PostMessage {
                from: fx.agent_id.clone(),
                kind: MsgKind::Question,
                body: "셋째".into(),
                needs_human: true,
                answered_by: None,
            })
            .send()
            .await
            .unwrap();
    assert_eq!(q3_thread.status(), 423);
    let q2_again = ws_post(&fx, a, &id, json!({"body": "또 답", "reply_to": q2})).await;
    assert_eq!(err(q2_again).await, (409, "already_answered".into()));
}

#[tokio::test]
async fn stop_then_heartbeat_is_stale() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let item = request(&fx, a, &id, "오래 걸리는 일").await;
    let queued = request(&fx, a, &id, "다음 일").await;
    let lease = start_item(&fx, &item.id).await;
    let stop = |who: &Member, item: &TaskId| {
        let (fx, token, path, body) = (
            &fx,
            who.token.clone(),
            format!("/v1/workspaces/{id}/stop"),
            json!({ "item_id": item }),
        );
        async move { post(fx, &token, &path, body).await }
    };
    assert_eq!(
        err(stop(a, &item.id).await).await,
        (403, "owner_only".into())
    );
    assert_eq!(
        err(stop(&fx.owner, &queued.id).await).await,
        (409, "not_running".into())
    );
    ok(stop(&fx.owner, &item.id).await).await;
    let s = snap(&fx, &a.token, &id).await;
    let stopped = s.history.iter().find(|i| i.id == item.id).unwrap();
    assert_eq!(stopped.state, ItemState::Stopped);
    assert!(s.current.is_none());
    assert_eq!(s.phase, WorkspacePhase::Queued);
    let task = get_task(&fx.host, &fx.c, &fx.owner.token, &item.id).await;
    assert_eq!(
        (task.state, task.result.as_deref()),
        (TaskState::Failed, Some("주인이 작업을 중단했습니다."))
    );
    let r = heartbeat(&fx.host, &fx.c, &fx.owner.token, &item.id, &lease).await;
    assert_eq!(err(r).await, (409, "stale_lease".into()));
    let r = finish(
        &fx.host,
        &fx.c,
        &fx.owner.token,
        &item.id,
        TaskState::Done,
        "끝",
        &lease,
    )
    .await;
    assert_eq!(err(r).await, (409, "stale_lease".into()));
    assert_eq!(
        err(stop(&fx.owner, &item.id).await).await,
        (409, "not_running".into())
    );
}

#[tokio::test]
async fn remove_cancels_queued_keeps_running() {
    let fx = ws_setup(2).await;
    let (a, b) = (&fx.participants[0], &fx.participants[1]);
    let id = create_ws(&fx, &[a, b]).await;
    let running = request(&fx, a, &id, "실행 중").await;
    start_item(&fx, &running.id).await;
    let a2 = request(&fx, a, &id, "대기 1").await;
    let a3 = request(&fx, a, &id, "대기 2").await;
    let b1 = request(&fx, b, &id, "남는 요청").await;
    let owner = &fx.owner.token;
    let r = post(
        &fx,
        &a.token,
        &format!("/v1/workspaces/{id}/members/{}/remove", b.id),
        json!({}),
    )
    .await;
    assert_eq!(err(r).await, (403, "owner_only".into()));
    ok(post(
        &fx,
        owner,
        &format!("/v1/workspaces/{id}/members/{}/remove", a.id),
        json!({}),
    )
    .await)
    .await;
    let s = snap(&fx, owner, &id).await;
    for t in [&a2.id, &a3.id] {
        assert_eq!(
            s.history.iter().find(|i| &i.id == t).unwrap().state,
            ItemState::Cancelled
        );
    }
    assert_eq!(
        s.current.as_ref().map(|i| i.id.clone()),
        Some(running.id.clone())
    );
    assert_eq!(
        s.queue.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
        vec![b1.id.clone()]
    );
    assert!(!s.members.iter().any(|m| m.member_id == a.id));
    assert!(
        s.conversation
            .iter()
            .any(|m| m.kind == WsMsgKind::System
                && m.body == format!("{} 님을 내보냈습니다.", a.name))
    );
    assert_eq!(
        get_task(&fx.host, &fx.c, owner, &running.id).await.state,
        TaskState::Claimed
    );
    let r = send(
        &fx,
        reqwest::Method::GET,
        &a.token,
        &format!("/v1/workspaces/{id}"),
        None,
    )
    .await;
    assert_eq!(err(r).await, (404, "unknown_workspace".into()));

    let r = post(
        &fx,
        owner,
        &format!("/v1/workspaces/{id}/members/{}/remove", fx.owner.id),
        json!({}),
    )
    .await;
    assert_eq!(err(r).await, (422, "cannot_remove_owner".into()));
    let r = post(&fx, owner, &format!("/v1/workspaces/{id}/leave"), json!({})).await;
    assert_eq!(err(r).await, (422, "owner_cannot_leave".into()));

    // Leaving works the same way for the member themself.
    ok(post(
        &fx,
        &b.token,
        &format!("/v1/workspaces/{id}/leave"),
        json!({}),
    )
    .await)
    .await;
    let s = snap(&fx, owner, &id).await;
    assert_eq!(
        s.history.iter().find(|i| i.id == b1.id).unwrap().state,
        ItemState::Cancelled
    );
    assert!(s
        .conversation
        .iter()
        .any(|m| m.body == format!("{} 님이 나갔습니다.", b.name)));
    assert_eq!(s.members.len(), 1);

    // An invite brings a departed member back.
    ok(post(
        &fx,
        owner,
        &format!("/v1/workspaces/{id}/members"),
        json!({"members": [a.id]}),
    )
    .await)
    .await;
    assert_eq!(snap(&fx, &a.token, &id).await.members.len(), 2);
    let r = post(
        &fx,
        &a.token,
        &format!("/v1/workspaces/{id}/members"),
        json!({"members": [b.id]}),
    )
    .await;
    assert_eq!(err(r).await, (403, "owner_only".into()));
}

#[tokio::test]
async fn base_and_changes() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let base = format!("/v1/workspaces/{id}/base");
    let r = post(&fx, &a.token, &base, json!({"base_commit": "b0"})).await;
    assert_eq!(err(r).await, (403, "owner_only".into()));
    ok(post(&fx, owner, &base, json!({"base_commit": "b0"})).await).await;
    let r = post(&fx, owner, &base, json!({"base_commit": "b1"})).await;
    assert_eq!(err(r).await, (409, "base_already_set".into()));
    assert_eq!(
        snap(&fx, owner, &id).await.base_commit.as_deref(),
        Some("b0")
    );

    let put = |token: &str, c: WorkspaceChanges| {
        let (fx, token, path) = (&fx, token.to_string(), format!("/v1/workspaces/{id}/changes"));
        async move { send(fx, reqwest::Method::PUT, &token, &path, Some(json!({ "changes": c }))).await }
    };
    let one = request(&fx, a, &id, "하나").await;
    let two = request(&fx, a, &id, "둘").await;
    // Each item's report arrives before the next item starts (claim waits for it).
    for (item, head) in [(&one, "c1"), (&two, "c2")] {
        let lease = start_item(&fx, &item.id).await;
        assert_eq!(finish(&fx.host, &fx.c, owner, &item.id, TaskState::Done, "완료", &lease).await.status(), 200);
        assert_eq!(err(put(&a.token, changes(head, &item.id)).await).await, (403, "owner_only".into()));
        ok(put(owner, changes(head, &item.id)).await).await;
    }
    assert_eq!(err(put(owner, changes("c1", &one.id)).await).await, (409, "stale_report".into()));
    let s = snap(&fx, owner, &id).await;
    assert_eq!(s.changes.as_ref().map(|c| c.head.as_str()), Some("c2"));
    let h2 = s.history.iter().find(|i| i.id == two.id).unwrap();
    assert_eq!(h2.commit.as_deref(), Some("c2"));
    assert_eq!(s.history.iter().find(|i| i.id == one.id).unwrap().commit.as_deref(), Some("c1"));
}

#[tokio::test]
async fn finish_flow() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let (finish_path, finished_path) = (
        format!("/v1/workspaces/{id}/finish"),
        format!("/v1/workspaces/{id}/finished"),
    );
    let item = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &item.id).await;
    assert_eq!(
        err(post(&fx, owner, &finish_path, json!({})).await).await,
        (409, "item_running".into())
    );
    assert_eq!(
        err(post(&fx, a.token.as_str(), &finish_path, json!({})).await).await,
        (403, "owner_only".into())
    );
    assert_eq!(
        finish(
            &fx.host,
            &fx.c,
            owner,
            &item.id,
            TaskState::Done,
            "완료",
            &lease
        )
        .await
        .status(),
        200
    );
    // The done item's change report has not arrived yet.
    assert_eq!(
        err(post(&fx, owner, &finish_path, json!({})).await).await,
        (409, "changes_pending".into())
    );
    ok(post(&fx, owner, &format!("/v1/workspaces/{id}/base"), json!({"base_commit": "b0"})).await).await;
    ok(send(&fx, reqwest::Method::PUT, owner, &format!("/v1/workspaces/{id}/changes"), Some(json!({"changes": changes("c1", &item.id)}))).await).await;
    let left = request(&fx, a, &id, "남은 요청").await;
    assert_eq!(
        err(post(&fx, owner, &finished_path, json!({"pr_url": "x"})).await).await,
        (409, "not_finishing".into())
    );
    ok(post(&fx, owner, &finish_path, json!({})).await).await;
    let s = snap(&fx, owner, &id).await;
    assert_eq!(
        (s.phase, s.state),
        (WorkspacePhase::Finishing, WorkspaceState::Finishing)
    );
    assert_eq!(
        s.history.iter().find(|i| i.id == left.id).unwrap().state,
        ItemState::Cancelled
    );
    assert!(s
        .conversation
        .iter()
        .any(|m| m.body == "마무리를 시작해 남은 요청 1개를 취소했습니다."));
    let r = post(
        &fx,
        &a.token,
        &format!("/v1/workspaces/{id}/requests"),
        json!({"body": "늦은 요청"}),
    )
    .await;
    assert_eq!(err(r).await, (409, "workspace_not_open".into()));
    assert_eq!(
        err(post(&fx, owner, &finish_path, json!({})).await).await,
        (409, "workspace_not_open".into())
    );

    ok(post(&fx, owner, &finished_path, json!({"error": "푸시 실패"})).await).await;
    let s = snap(&fx, owner, &id).await;
    assert_eq!(
        (s.state, s.end_note.as_deref()),
        (WorkspaceState::Open, Some("푸시 실패"))
    );
    assert!(s
        .conversation
        .iter()
        .any(|m| m.body == "마무리하지 못했습니다: 푸시 실패"));

    ok(post(&fx, owner, &finish_path, json!({})).await).await;
    let s = snap(&fx, owner, &id).await;
    assert!(!s
        .conversation
        .iter()
        .any(|m| m.body.starts_with("마무리를 시작해") && m.body.contains("0개")));
    let pr = "https://github.com/o/web/pull/7";
    ok(post(&fx, owner, &finished_path, json!({"pr_url": pr})).await).await;
    let s = snap(&fx, owner, &id).await;
    assert_eq!(
        (s.phase, s.pr_url.as_deref()),
        (WorkspacePhase::Finished, Some(pr))
    );
    assert!(s.ended_at.is_some());
    assert!(s
        .conversation
        .iter()
        .any(|m| m.kind == WsMsgKind::System && m.body == format!("PR 을 만들었습니다: {pr}")));
    assert_eq!(
        err(post(&fx, owner, &finished_path, json!({"pr_url": pr})).await).await,
        (409, "not_finishing".into())
    );
    // The capability is free again once the workspace is finished.
    create_ws(&fx, &[]).await;
}

#[tokio::test]
async fn close_cancels_queued() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let close = format!("/v1/workspaces/{id}/close");
    let item = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &item.id).await;
    let queued = request(&fx, a, &id, "둘").await;
    assert_eq!(
        err(post(&fx, owner, &close, json!({})).await).await,
        (409, "item_running".into())
    );
    assert_eq!(
        err(post(&fx, &a.token, &close, json!({})).await).await,
        (403, "owner_only".into())
    );
    assert_eq!(
        finish(
            &fx.host,
            &fx.c,
            owner,
            &item.id,
            TaskState::Done,
            "완료",
            &lease
        )
        .await
        .status(),
        200
    );
    ok(post(&fx, owner, &close, json!({})).await).await;
    let s = snap(&fx, &a.token, &id).await;
    assert_eq!(s.phase, WorkspacePhase::Closed);
    assert!(s.ended_at.is_some());
    assert_eq!(
        s.history.iter().find(|i| i.id == queued.id).unwrap().state,
        ItemState::Cancelled
    );
    assert!(s
        .conversation
        .iter()
        .any(|m| m.body == "주인이 공동 작업 공간을 닫았습니다."));
    let r = ws_post(&fx, a, &id, json!({"body": "아직 있나요"})).await;
    assert_eq!(err(r).await, (409, "workspace_not_open".into()));
    assert_eq!(
        err(post(&fx, owner, &close, json!({})).await).await,
        (409, "workspace_not_open".into())
    );
}

#[tokio::test]
async fn seq_bumps_once_per_write_and_reads_do_not() {
    let fx = ws_setup(3).await;
    let p = &fx.participants;
    let (a, b, c) = (&p[0], &p[1], &p[2]);
    let id = create_ws(&fx, &[a, b]).await;
    let owner = &fx.owner.token;
    let ws = |rest: &str| format!("/v1/workspaces/{id}{rest}");
    let seq = || {
        let fx = &fx;
        let id = id.clone();
        async move { snap(fx, &fx.owner.token, &id).await.seq }
    };
    let mut expect = seq().await;
    assert_eq!(expect, 1);
    macro_rules! write {
        ($e:expr) => {{
            let out = $e;
            expect += 1;
            assert_eq!(seq().await, expect, "{}", stringify!($e));
            out
        }};
    }
    let one = write!(request(&fx, a, &id, "하나").await);
    let two = write!(request(&fx, a, &id, "둘").await);
    write!(
        ok(post(
            &fx,
            &a.token,
            &ws(&format!("/requests/{}/cancel", two.id)),
            json!({})
        )
        .await)
        .await
    );
    write!(ok(ws_post(&fx, b, &id, json!({"body": "안녕하세요"})).await).await);
    write!(ok(post(&fx, owner, &ws("/members"), json!({"members": [c.id]})).await).await);
    write!(ok(post(&fx, &c.token, &ws("/leave"), json!({})).await).await);
    write!(
        ok(post(
            &fx,
            owner,
            &ws(&format!("/members/{}/remove", b.id)),
            json!({})
        )
        .await)
        .await
    );
    write!(ok(post(&fx, owner, &ws("/base"), json!({"base_commit": "b0"})).await).await);
    write!(start_item(&fx, &one.id).await);
    let q = write!(ask(&fx, &id, &one.id, "질문").await);
    write!(ok(ws_post(&fx, a, &id, json!({"body": "답", "reply_to": q})).await).await);
    write!(ok(post(&fx, owner, &ws("/stop"), json!({"item_id": one.id})).await).await);
    write!(
        ok(send(
            &fx,
            reqwest::Method::PUT,
            owner,
            &ws("/changes"),
            Some(json!({"changes": changes("c1", &one.id)}))
        )
        .await)
        .await
    );
    write!(ok(post(&fx, owner, &ws("/finish"), json!({})).await).await);
    write!(ok(post(&fx, owner, &ws("/finished"), json!({"error": "실패"})).await).await);
    write!(ok(post(&fx, owner, &ws("/close"), json!({})).await).await);

    let first = raw(&fx, owner, &id).await;
    let second = raw(&fx, &a.token, &id).await;
    assert_eq!(first, second, "owner and participant see the same bytes");
    assert_eq!(seq().await, expect, "reads do not bump seq");
}

#[tokio::test]
async fn file_store_reopens_with_seq() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    request(&fx, a, &id, "하나").await;
    ok(ws_post(&fx, a, &id, json!({"body": "말"})).await).await;
    let before = raw(&fx, &a.token, &id).await;
    let WsFixture {
        host,
        dir,
        participants,
        ..
    } = fx;
    host.shutdown().await;
    let host = start(dir.path()).await;
    let c = pinned_client(host.fingerprint);
    let r = c
        .get(url(&host, &format!("/v1/workspaces/{id}")))
        .bearer_auth(&participants[0].token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let after = r.bytes().await.unwrap().to_vec();
    let s: WorkspaceSnapshot = serde_json::from_slice(&after).unwrap();
    // The start raises `seq` once (presence is not stored); the rest is read back unchanged.
    assert_eq!(s.seq, 4);
    let mut before: WorkspaceSnapshot = serde_json::from_slice(&before).unwrap();
    before.seq = 4;
    assert_eq!(after, serde_json::to_vec(&before).unwrap());
}

#[tokio::test]
async fn finished_rejects_bad_values() {
    let fx = ws_setup(1).await;
    let id = create_ws(&fx, &[&fx.participants[0]]).await;
    let owner = &fx.owner.token;
    ok(post(
        &fx,
        owner,
        &format!("/v1/workspaces/{id}/finish"),
        json!({}),
    )
    .await)
    .await;
    let finished = format!("/v1/workspaces/{id}/finished");
    let long_url = format!("https://github.com/{}", "a".repeat(2048));
    for body in [
        json!({"pr_url": "javascript:alert(1)"}),
        json!({"pr_url": "file:///etc/passwd"}),
        json!({"pr_url": long_url}),
        json!({"error": "   "}),
        json!({"error": "e".repeat(2049)}),
        json!({}),
    ] {
        let r = post(&fx, owner, &finished, body.clone()).await;
        assert_eq!(err(r).await, (400, "bad_finished".into()), "{body}");
    }
    let s = snap(&fx, owner, &id).await;
    assert_eq!((s.phase, s.pr_url), (WorkspacePhase::Finishing, None));
    ok(post(
        &fx,
        owner,
        &finished,
        json!({"pr_url": "http://git.local/o/web/pull/1"}),
    )
    .await)
    .await;
}

#[tokio::test]
async fn changes_rejects_bad_reports() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let item = request(&fx, a, &id, "하나").await;
    let path = format!("/v1/workspaces/{id}/changes");
    let put = |c: WorkspaceChanges| {
        let (fx, path, token) = (&fx, path.clone(), owner.to_string());
        async move {
            err(send(
                fx,
                reqwest::Method::PUT,
                &token,
                &path,
                Some(json!({ "changes": c })),
            )
            .await)
            .await
        }
    };
    let file = proto::WorkspaceFileChange {
        path: "a.txt".into(),
        status: "modified".into(),
        added: Some(1),
        removed: Some(0),
    };
    let mut c = changes("c1", &item.id);
    c.files = vec![file; 51];
    assert_eq!(put(c).await, (400, "bad_changes".into()));
    let mut c = changes("c1", &item.id);
    c.commits = (0..21)
        .map(|n| proto::WorkspaceCommit {
            sha: format!("s{n}"),
            subject: "x".into(),
        })
        .collect();
    assert_eq!(put(c).await, (400, "bad_changes".into()));
    let mut c = changes("c1", &item.id);
    c.patch_artifact_id = Some(proto::ArtifactId("not-this-items".into()));
    assert_eq!(put(c).await, (404, "unknown_artifact".into()));
    ok(post(&fx, owner, &format!("/v1/workspaces/{id}/close"), json!({})).await).await;
    assert_eq!(
        put(changes("c1", &item.id)).await,
        (409, "workspace_not_open".into())
    );
}

// ---- Task 4: workspace items in the queue, threads, artifacts and presence ----

/// Text events received within `dur`.
async fn drain(ws: &mut Ws, dur: std::time::Duration) -> Vec<proto::Event> {
    use futures_util::StreamExt;
    let deadline = tokio::time::Instant::now() + dur;
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, ws.next()).await {
            Ok(Some(Ok(m))) if m.is_text() => {
                out.push(serde_json::from_str(m.to_text().unwrap()).unwrap())
            }
            Ok(Some(Ok(_))) => {}
            _ => return out,
        }
    }
}

fn event_task(ev: &proto::Event) -> Option<&TaskId> {
    use proto::Event as E;
    match ev {
        E::TaskAvailable { task_id }
        | E::TaskStateChanged { task_id, .. }
        | E::ThreadPaused { task_id } => Some(task_id),
        E::NewMessage(m) => Some(&m.task_id),
        _ => None,
    }
}

fn available(events: &[proto::Event]) -> Vec<TaskId> {
    events
        .iter()
        .filter_map(|e| match e {
            proto::Event::TaskAvailable { task_id } => Some(task_id.clone()),
            _ => None,
        })
        .collect()
}

async fn get(fx: &WsFixture, token: &str, path: &str) -> reqwest::Response {
    send(fx, reqwest::Method::GET, token, path, None).await
}

async fn upload_for(fx: &WsFixture, token: &str, task: &TaskId) -> String {
    let form = reqwest::multipart::Form::new()
        .text("task_id", task.to_string())
        .part(
            "file",
            reqwest::multipart::Part::bytes(b"diff".to_vec()).file_name("changes.patch"),
        );
    let r =
        fx.c.post(url(&fx.host, "/v1/artifacts"))
            .bearer_auth(token)
            .multipart(form)
            .send()
            .await
            .unwrap();
    ok(r).await["artifact_id"].as_str().unwrap().to_string()
}

async fn post_worklog(fx: &WsFixture, item: &TaskId, texts: &[&str]) {
    let entries: Vec<Value> = texts
        .iter()
        .map(|t| json!({"at": 1, "kind": "note", "text": t}))
        .collect();
    ok(post(
        fx,
        &fx.owner.token,
        &format!("/v1/tasks/{item}/worklog"),
        json!(entries),
    )
    .await)
    .await;
}

async fn finish_item(fx: &WsFixture, item: &TaskId, lease: &str, state: TaskState, body: &str) {
    let r = finish(&fx.host, &fx.c, &fx.owner.token, item, state, body, lease).await;
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn non_participant_sees_nothing() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let out = &fx.outsider.token;
    let mut outsider_ws = ws_connect(&fx.host, out).await.unwrap();
    let id = create_ws(&fx, &[a]).await;
    let one = request(&fx, a, &id, "하나").await;
    let two = request(&fx, a, &id, "둘").await;
    let lease = start_item(&fx, &one.id).await;
    let q = ask(&fx, &id, &one.id, "어느 색으로 할까요?").await;
    ok(ws_post(&fx, a, &id, json!({"body": "파란색", "reply_to": q})).await).await;
    let artifact = upload_for(&fx, &fx.owner.token, &one.id).await;
    post_worklog(&fx, &one.id, &["읽음"]).await;
    finish_item(&fx, &one.id, &lease, TaskState::Done, "다 했습니다").await;

    // A participant sees the item and its artifact.
    assert_eq!(
        get(&fx, &a.token, &format!("/v1/tasks/{}", one.id))
            .await
            .status(),
        200
    );
    assert_eq!(
        get(&fx, &a.token, &format!("/v1/artifacts/{artifact}"))
            .await
            .status(),
        200
    );

    let listed: Vec<proto::TaskView> = get(&fx, out, "/v1/tasks?limit=500")
        .await
        .json()
        .await
        .unwrap();
    assert!(
        listed.iter().all(|t| t.id != one.id && t.id != two.id),
        "items are not listed"
    );
    let all: Vec<proto::TaskView> = get(&fx, &fx.owner.token, "/v1/tasks?limit=500")
        .await
        .json()
        .await
        .unwrap();
    assert!(
        all.iter().all(|t| t.workspace_id.is_none()),
        "not even for the owner"
    );
    for item in [&one.id, &two.id] {
        for rest in ["", "/messages", "/worklog", "/artifacts"] {
            let path = format!("/v1/tasks/{item}{rest}");
            assert_eq!(
                err(get(&fx, out, &path).await).await,
                (404, "unknown_task".into()),
                "{path}"
            );
        }
    }
    assert_eq!(
        err(get(&fx, out, &format!("/v1/artifacts/{artifact}")).await).await,
        (404, "unknown_artifact".into())
    );
    let events = drain(&mut outsider_ws, std::time::Duration::from_secs(1)).await;
    let leaked: Vec<_> = events
        .iter()
        .filter(|e| event_task(e).is_some_and(|t| t == &one.id || t == &two.id))
        .collect();
    assert!(leaked.is_empty(), "outsider heard about items: {leaked:?}");
    assert!(!events
        .iter()
        .any(|e| matches!(e, proto::Event::WorkspaceChanged { .. })));
}

#[tokio::test]
async fn claim_order_enforced() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    // A second agent of the owner, offering the same capability.
    let mut lend = cap("lend", "/Users/me/lend", None);
    lend.kind = "lending".into();
    let regs = vec![
        proto::AgentRegistration {
            name: "코더".into(),
            runtime: "claude".into(),
            capabilities: vec![cap("web", "/Users/me/web", Some("github.com/o/web")), lend],
        },
        proto::AgentRegistration {
            name: "코더2".into(),
            runtime: "claude".into(),
            capabilities: vec![cap("web", "/Users/me/web2", None)],
        },
    ];
    let r =
        fx.c.put(url(&fx.host, "/v1/agents"))
            .bearer_auth(&fx.owner.token)
            .json(&regs)
            .send()
            .await
            .unwrap();
    assert_eq!(r.status(), 200);
    let agents: Vec<proto::AgentInfo> = get(&fx, &fx.owner.token, "/v1/agents")
        .await
        .json()
        .await
        .unwrap();
    let second = agents
        .iter()
        .find(|x| x.name == "코더2")
        .unwrap()
        .id
        .clone();
    assert!(
        agents.iter().any(|x| x.id == fx.agent_id),
        "first agent keeps its id"
    );

    let id = create_ws(&fx, &[a]).await;
    let mut owner_ws = ws_connect(&fx.host, &fx.owner.token).await.unwrap();
    let mut a_ws = ws_connect(&fx.host, &a.token).await.unwrap();
    let one = request(&fx, a, &id, "하나").await;
    let two = request(&fx, a, &id, "둘").await;
    let owner = &fx.owner.token;
    assert_eq!(
        err(claim(&fx.host, &fx.c, owner, &two.id, &fx.agent_id).await).await,
        (409, "not_your_turn".into())
    );
    assert_eq!(
        err(claim(&fx.host, &fx.c, owner, &one.id, &second).await).await,
        (403, "not_workspace_agent".into())
    );
    let lease = start_item(&fx, &one.id).await;
    assert_eq!(
        err(claim(&fx.host, &fx.c, owner, &two.id, &fx.agent_id).await).await,
        (409, "not_your_turn".into())
    );
    let early = drain(&mut owner_ws, std::time::Duration::from_millis(300)).await;
    assert_eq!(
        available(&early),
        vec![one.id.clone()],
        "only the front was announced"
    );
    drain(&mut a_ws, std::time::Duration::from_millis(100)).await;

    finish_item(&fx, &one.id, &lease, TaskState::Done, "끝").await;
    let owner_events = drain(&mut owner_ws, std::time::Duration::from_secs(1)).await;
    assert_eq!(available(&owner_events), vec![two.id.clone()]);
    let a_events = drain(&mut a_ws, std::time::Duration::from_millis(300)).await;
    assert!(
        available(&a_events).is_empty(),
        "participants are not told to claim"
    );
    assert!(a_events.iter().any(|e| matches!(e, proto::Event::TaskStateChanged { task_id, state: TaskState::Done } if task_id == &one.id)));
}

#[tokio::test]
async fn question_mirrored_needs_human() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let one = request(&fx, a, &id, "하나").await;
    start_item(&fx, &one.id).await;
    let q = ask(&fx, &id, &one.id, "어느 색으로 할까요?").await;
    let thread: Vec<Message> = get(&fx, &a.token, &format!("/v1/tasks/{}/messages", one.id))
        .await
        .json()
        .await
        .unwrap();
    let stored = thread.iter().find(|m| m.kind == MsgKind::Question).unwrap();
    assert!(stored.needs_human);
    let s = snap(&fx, &a.token, &id).await;
    let mirrored = s.conversation.iter().find(|m| m.id == q).unwrap();
    assert_eq!(mirrored.item_id.as_ref(), Some(&one.id));
    assert_eq!(s.phase, WorkspacePhase::WaitingAnswer);
    ok(ws_post(&fx, a, &id, json!({"body": "파란색", "reply_to": q})).await).await;
    assert_eq!(
        snap(&fx, &a.token, &id).await.phase,
        WorkspacePhase::Running
    );
}

#[tokio::test]
async fn worklog_and_finish_bump_and_mirror() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let one = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &one.id).await;
    let s0 = snap(&fx, &a.token, &id).await;
    assert!(
        s0.current.as_ref().unwrap().started_at.is_some(),
        "claim sets started_at"
    );
    post_worklog(&fx, &one.id, &["읽음", "고침"]).await;
    let s1 = snap(&fx, &a.token, &id).await;
    assert_eq!(s1.seq, s0.seq + 1, "one worklog batch bumps once");
    assert_eq!(s1.worklog.len(), 2);
    finish_item(&fx, &one.id, &lease, TaskState::Done, "다 했습니다").await;
    let s2 = snap(&fx, &a.token, &id).await;
    assert_eq!(s2.seq, s1.seq + 1);
    assert!(s2.current.is_none());
    let result = s2.conversation.last().unwrap();
    assert_eq!(
        (result.kind, result.item_id.as_ref(), result.body.as_str()),
        (WsMsgKind::Result, Some(&one.id), "다 했습니다")
    );
    let done = &s2.history[0];
    assert_eq!(
        (done.state, done.result.as_deref()),
        (ItemState::Done, Some("다 했습니다"))
    );
    assert!(done.started_at.is_some() && done.ended_at.is_some());
    assert_eq!(s2.phase, WorkspacePhase::Idle);
}

#[tokio::test]
async fn failed_item_mirrors_failure() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let one = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &one.id).await;
    finish_item(&fx, &one.id, &lease, TaskState::Failed, "빌드가 깨졌습니다").await;
    let s = snap(&fx, &a.token, &id).await;
    let last = s.conversation.last().unwrap();
    assert_eq!(
        (last.kind, last.body.as_str()),
        (WsMsgKind::Failure, "빌드가 깨졌습니다")
    );
    assert_eq!(s.history[0].state, ItemState::Failed);
}

#[tokio::test]
async fn expired_lease_returns_to_front() {
    let clock = std::sync::Arc::new(host::ManualClock::starting_now());
    let fx = ws_setup_with_clock(1, Some(clock.clone() as std::sync::Arc<dyn host::Clock>)).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let one = request(&fx, a, &id, "하나").await;
    let two = request(&fx, a, &id, "둘").await;
    start_item(&fx, &one.id).await;
    let before = snap(&fx, &a.token, &id).await.seq;
    clock.advance(host::LEASE_MS + 1);
    assert_eq!(fx.host.sweep_now().unwrap(), 1);
    let s = snap(&fx, &a.token, &id).await;
    assert_eq!(s.seq, before + 1);
    assert!(s.current.is_none());
    assert_eq!(
        s.queue.iter().map(|i| &i.id).collect::<Vec<_>>(),
        vec![&one.id, &two.id]
    );
    assert_eq!(s.queue[0].started_at, None);
    let last = s.conversation.last().unwrap();
    assert_eq!(
        (last.kind, last.body.as_str()),
        (
            WsMsgKind::System,
            "주인의 PC 연결이 끊겨 작업을 다시 기다립니다."
        )
    );
    let mut owner_ws = ws_connect(&fx.host, &fx.owner.token).await.unwrap();
    let events = drain(&mut owner_ws, std::time::Duration::from_secs(1)).await;
    assert_eq!(
        available(&events),
        vec![one.id.clone()],
        "only the front is re-announced"
    );
}

#[tokio::test]
async fn presence_bumps_seq() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let s0 = snap(&fx, &fx.owner.token, &id).await.seq;
    let online = |s: &WorkspaceSnapshot| {
        s.members
            .iter()
            .find(|m| m.member_id == a.id)
            .unwrap()
            .online
    };
    let mut w1 = ws_connect(&fx.host, &a.token).await.unwrap();
    let s = snap(&fx, &fx.owner.token, &id).await;
    assert_eq!((s.seq, online(&s)), (s0 + 1, true));
    let mut w2 = ws_connect(&fx.host, &a.token).await.unwrap();
    assert_eq!(
        snap(&fx, &fx.owner.token, &id).await.seq,
        s0 + 1,
        "a second socket does not bump"
    );
    w1.close(None).await.unwrap();
    w2.close(None).await.unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let s = snap(&fx, &fx.owner.token, &id).await;
        if s.seq > s0 + 1 || tokio::time::Instant::now() > deadline {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let s = snap(&fx, &fx.owner.token, &id).await;
    assert_eq!((s.seq, online(&s)), (s0 + 2, false));
}

/// An item whose lease ran out while its question was open goes back to the queue with the
/// question closed: the rerun starts in `running`, not `waiting_answer`, and nobody can answer
/// the old question into the rerun's thread.
#[tokio::test]
async fn requeue_closes_open_questions() {
    let clock = std::sync::Arc::new(host::ManualClock::starting_now());
    let fx = ws_setup_with_clock(1, Some(clock.clone() as std::sync::Arc<dyn host::Clock>)).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let item = request(&fx, a, &id, "질문하는 일").await;
    start_item(&fx, &item.id).await;
    let q = ask(&fx, &id, &item.id, "어느 색으로 할까요?").await;
    assert_eq!(snap(&fx, &a.token, &id).await.phase, WorkspacePhase::WaitingAnswer);
    clock.advance(host::LEASE_MS + 1);
    assert_eq!(fx.host.sweep_now().unwrap(), 1);
    let s = snap(&fx, &a.token, &id).await;
    let old = s.conversation.iter().find(|m| m.id == q).unwrap();
    assert!(old.answered, "the old question is closed: {old:?}");
    start_item(&fx, &item.id).await;
    assert_eq!(snap(&fx, &a.token, &id).await.phase, WorkspacePhase::Running);
    let late = ws_post(&fx, a, &id, json!({"body": "파랑", "reply_to": q})).await;
    assert_eq!(err(late).await, (409, "already_answered".into()));
}

/// Online flags are not stored: after a host restart the same `seq` would map to other bytes, so
/// the host raises the `seq` of every open workspace when it starts.
#[tokio::test]
async fn restart_bumps_seq_of_open_workspaces() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let closed = {
        let mut owner_ws = ws_connect(&fx.host, &fx.owner.token).await.unwrap();
        drain(&mut owner_ws, std::time::Duration::from_millis(300)).await;
        snap(&fx, &a.token, &id).await
    };
    assert!(closed.owner.online);
    let WsFixture { host, dir, participants, .. } = fx;
    host.shutdown().await;
    // What a crash leaves: the last stored `seq` (the clean shutdown above may have bumped it).
    let stored: i64 = rusqlite::Connection::open(dir.path().join("host.db"))
        .unwrap()
        .query_row("SELECT seq FROM workspaces WHERE id = ?1", [id.as_str()], |r| r.get(0))
        .unwrap();
    assert!(stored as u64 >= closed.seq);
    let host = start(dir.path()).await;
    let c = pinned_client(host.fingerprint);
    let r = c.get(url(&host, &format!("/v1/workspaces/{id}"))).bearer_auth(&participants[0].token).send().await.unwrap();
    let s: WorkspaceSnapshot = r.json().await.unwrap();
    assert!(!s.owner.online);
    assert!(s.seq > stored as u64, "{} after restart vs {stored} stored", s.seq);
}

/// Resuming a paused workspace item is a write to the snapshot's sources: `seq` goes up and the
/// participants hear `workspace_changed`.
#[tokio::test]
async fn resume_bumps_seq_and_publishes() {
    let mut fx = ws_setup(1).await;
    fx.host.shutdown().await;
    fx.host = start_configured(fx.dir.path(), |cfg| cfg.thread_cap = 2).await;
    fx.c = pinned_client(fx.host.fingerprint);
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let item = request(&fx, a, &id, "질문 많은 일").await;
    start_item(&fx, &item.id).await;
    let q1 = ask(&fx, &id, &item.id, "첫 질문").await;
    ok(ws_post(&fx, a, &id, json!({"body": "첫 답", "reply_to": q1})).await).await;
    let before = snap(&fx, &a.token, &id).await.seq;
    let mut a_ws = ws_connect(&fx.host, &a.token).await.unwrap();
    drain(&mut a_ws, std::time::Duration::from_millis(300)).await;
    let before = before.max(snap(&fx, &a.token, &id).await.seq);
    fx.host.resume_thread(&item.id).unwrap();
    let events = drain(&mut a_ws, std::time::Duration::from_millis(500)).await;
    let after = snap(&fx, &a.token, &id).await.seq;
    assert_eq!(after, before + 1);
    assert!(
        events.iter().any(|e| matches!(e, proto::Event::WorkspaceChanged { workspace_id, seq } if *workspace_id == id && *seq == after)),
        "{events:?}"
    );
}

/// The owner cannot start finishing before the change report of the last done item arrived:
/// that item's commit would miss the PR (`409 changes_pending`).
#[tokio::test]
async fn finish_waits_for_last_report() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let finish_path = format!("/v1/workspaces/{id}/finish");
    let one = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &one.id).await;
    finish_item(&fx, &one.id, &lease, TaskState::Done, "완료").await;
    ok(post(&fx, owner, &format!("/v1/workspaces/{id}/base"), json!({"base_commit": "b0"})).await).await;
    ok(send(&fx, reqwest::Method::PUT, owner, &format!("/v1/workspaces/{id}/changes"), Some(json!({"changes": changes("c1", &one.id)}))).await).await;
    let two = request(&fx, a, &id, "둘").await;
    let lease = start_item(&fx, &two.id).await;
    finish_item(&fx, &two.id, &lease, TaskState::Done, "완료").await;
    assert_eq!(err(post(&fx, owner, &finish_path, json!({})).await).await, (409, "changes_pending".into()));
    assert_eq!(snap(&fx, owner, &id).await.state, WorkspaceState::Open);
    ok(send(&fx, reqwest::Method::PUT, owner, &format!("/v1/workspaces/{id}/changes"), Some(json!({"changes": changes("c2", &two.id)}))).await).await;
    // A failed item after it does not need a report.
    let three = request(&fx, a, &id, "셋").await;
    let lease = start_item(&fx, &three.id).await;
    finish_item(&fx, &three.id, &lease, TaskState::Failed, "실패").await;
    ok(post(&fx, owner, &finish_path, json!({})).await).await;
    assert_eq!(snap(&fx, owner, &id).await.state, WorkspaceState::Finishing);
}

/// The next item cannot start before the change report of the last done item arrived: its run
/// resets to the reported `head` and would drop that item's commit (`409 changes_pending`).
#[tokio::test]
async fn claim_waits_for_last_report() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let one = request(&fx, a, &id, "하나").await;
    let lease = start_item(&fx, &one.id).await;
    finish_item(&fx, &one.id, &lease, TaskState::Done, "완료").await;
    let two = request(&fx, a, &id, "둘").await;
    assert_eq!(err(claim(&fx.host, &fx.c, owner, &two.id, &fx.agent_id).await).await, (409, "changes_pending".into()));
    ok(post(&fx, owner, &format!("/v1/workspaces/{id}/base"), json!({"base_commit": "b0"})).await).await;
    ok(send(&fx, reqwest::Method::PUT, owner, &format!("/v1/workspaces/{id}/changes"), Some(json!({"changes": changes("c1", &one.id)}))).await).await;
    let lease = start_item(&fx, &two.id).await;
    // A failed item needs no report: the item after it may start at once.
    finish_item(&fx, &two.id, &lease, TaskState::Failed, "실패").await;
    let three = request(&fx, a, &id, "셋").await;
    start_item(&fx, &three.id).await;
}

/// An item that ends with a question nobody answered (done, failed or stopped) closes it in the
/// same write: no participant is left with a reply box for a run that is gone.
#[tokio::test]
async fn ended_item_closes_open_questions() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    for end in ["failed", "stopped", "done"] {
        let item = request(&fx, a, &id, &format!("질문하는 일 {end}")).await;
        let lease = start_item(&fx, &item.id).await;
        let q = ask(&fx, &id, &item.id, &format!("어느 색으로 할까요? {end}")).await;
        let before = snap(&fx, owner, &id).await;
        assert_eq!(before.phase, WorkspacePhase::WaitingAnswer);
        match end {
            "failed" => finish_item(&fx, &item.id, &lease, TaskState::Failed, "시간 초과").await,
            "done" => finish_item(&fx, &item.id, &lease, TaskState::Done, "완료").await,
            _ => {
                ok(post(&fx, owner, &format!("/v1/workspaces/{id}/stop"), json!({"item_id": item.id})).await).await;
            }
        }
        let s = snap(&fx, &a.token, &id).await;
        let closed = s.conversation.iter().find(|m| m.id == q).unwrap();
        assert!(closed.answered, "{end}: {closed:?}");
        assert_ne!(s.phase, WorkspacePhase::WaitingAnswer, "{end}");
        assert_eq!(err(ws_post(&fx, a, &id, json!({"body": "파랑", "reply_to": q})).await).await, (409, "already_answered".into()), "{end}");
        if end != "done" {
            continue;
        }
        // Nothing else is added: the last conversation line is the item's result.
        assert_eq!(s.conversation.last().unwrap().kind, WsMsgKind::Result);
    }
}

/// The owner's own session (MCP `reply`, any thread post) cannot answer a workspace item's
/// thread: answers go through the workspace conversation, where the first one closes the
/// question for everyone (`409 use_workspace`). The running AI still asks and reports there.
#[tokio::test]
async fn thread_answer_on_workspace_item_refused() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let item = request(&fx, a, &id, "질문하는 일").await;
    start_item(&fx, &item.id).await;
    let q = ask(&fx, &id, &item.id, "어느 색으로 할까요?").await;
    let post = |kind: MsgKind| {
        let m = PostMessage { from: fx.agent_id.clone(), kind, body: "파랑".into(), needs_human: false, answered_by: None };
        fx.c.post(url(&fx.host, &format!("/v1/tasks/{}/messages", item.id))).bearer_auth(&fx.owner.token).json(&m).send()
    };
    assert_eq!(err(post(MsgKind::Answer).await.unwrap()).await, (409, "use_workspace".into()));
    let s = snap(&fx, &a.token, &id).await;
    assert_eq!(s.phase, WorkspacePhase::WaitingAnswer);
    assert!(!s.conversation.iter().find(|m| m.id == q).unwrap().answered);
    ok(ws_post(&fx, a, &id, json!({"body": "파랑", "reply_to": q})).await).await;
    // The AI's own posts in its thread still work.
    assert_eq!(post(MsgKind::Question).await.unwrap().status(), 200);
}

/// An item paused at the thread cap is shown as paused, and the workspace owner (only) resumes
/// it from the workspace (`POST …/resume`): `403 owner_only`, `409 not_paused`, `seq` bump.
#[tokio::test]
async fn owner_resumes_paused_item() {
    let mut fx = ws_setup(1).await;
    fx.host.shutdown().await;
    fx.host = start_configured(fx.dir.path(), |cfg| cfg.thread_cap = 2).await;
    fx.c = pinned_client(fx.host.fingerprint);
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let owner = &fx.owner.token;
    let resume = format!("/v1/workspaces/{id}/resume");
    let item = request(&fx, a, &id, "질문 많은 일").await;
    start_item(&fx, &item.id).await;
    assert_eq!(err(post(&fx, owner, &resume, json!({})).await).await, (409, "not_paused".into()));
    let q1 = ask(&fx, &id, &item.id, "첫 질문").await;
    ok(ws_post(&fx, a, &id, json!({"body": "첫 답", "reply_to": q1})).await).await;
    let s = snap(&fx, &a.token, &id).await;
    assert!(s.paused, "{s:#?}");
    let notice = s.conversation.iter().rev().find(|m| m.kind == WsMsgKind::System).unwrap();
    assert!(notice.body.contains("주인이 이어 가기"), "{}", notice.body);
    assert_eq!(err(post(&fx, &a.token, &resume, json!({})).await).await, (403, "owner_only".into()));
    ok(post(&fx, owner, &resume, json!({})).await).await;
    let after = snap(&fx, &a.token, &id).await;
    assert!(!after.paused && after.seq > s.seq, "{after:#?}");
    assert_eq!(after.current.as_ref().map(|c| &c.id), Some(&item.id));
    assert_eq!(err(post(&fx, owner, &resume, json!({})).await).await, (409, "not_paused".into()));
}

/// An ended workspace's seq no longer moves, so its bytes must not depend on who is online:
/// it is built with everyone offline, and a rebuild (cache dropped, host restart) gives the
/// same bytes for the same seq.
#[tokio::test]
async fn ended_workspace_same_seq_same_bytes() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    ok(post(&fx, &fx.owner.token, &format!("/v1/workspaces/{id}/close"), json!({})).await).await;
    let mut owner_ws = ws_connect(&fx.host, &fx.owner.token).await.unwrap();
    drain(&mut owner_ws, std::time::Duration::from_millis(300)).await;
    let before = raw(&fx, &a.token, &id).await;
    drop(owner_ws);
    let WsFixture { host, dir, participants, .. } = fx;
    host.shutdown().await;
    let host = start(dir.path()).await;
    let c = pinned_client(host.fingerprint);
    let r = c.get(url(&host, &format!("/v1/workspaces/{id}"))).bearer_auth(&participants[0].token).send().await.unwrap();
    let after = r.bytes().await.unwrap().to_vec();
    assert_eq!(String::from_utf8_lossy(&before), String::from_utf8_lossy(&after));
}

/// A removed participant's app hears one last `workspace_changed` (its next GET is 404), and the
/// audit names the owner who removed them, with the removed member in the subject.
#[tokio::test]
async fn removed_member_is_told_and_audit_names_owner() {
    let fx = ws_setup(1).await;
    let a = &fx.participants[0];
    let id = create_ws(&fx, &[a]).await;
    let mut a_ws = ws_connect(&fx.host, &a.token).await.unwrap();
    drain(&mut a_ws, std::time::Duration::from_millis(300)).await;
    ok(post(&fx, &fx.owner.token, &format!("/v1/workspaces/{id}/members/{}/remove", a.id), json!({})).await).await;
    let events = drain(&mut a_ws, std::time::Duration::from_millis(500)).await;
    assert!(events.iter().any(|e| matches!(e, proto::Event::WorkspaceChanged { workspace_id, .. } if *workspace_id == id)), "{events:?}");
    assert_eq!(err(get(&fx, &a.token, &format!("/v1/workspaces/{id}")).await).await, (404, "unknown_workspace".into()));
    let (actor, subject): (String, String) = rusqlite::Connection::open(fx.dir.path().join("host.db"))
        .unwrap()
        .query_row("SELECT actor, subject FROM audit WHERE action = 'workspace_removed'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    let owner = snap(&fx, &fx.owner.token, &id).await.owner.member_id;
    assert_eq!(actor, owner.as_str());
    assert_eq!(subject, format!("{id}:{}", a.id));
}
