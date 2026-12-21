mod common;

use common::*;
use futures_util::StreamExt;
use proto::{AgentId, AnsweredBy, Event, Message, MsgKind, PostMessage, Target, TaskId, TaskState, WorklogEntry, WorklogKind};
use std::time::Duration;

async fn next_event(ws: &mut common::Ws) -> Event {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").unwrap().unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

struct Fixture {
    h: host::HostHandle,
    c: reqwest::Client,
    t_req: String,
    t_work: String,
    req: AgentId,
    work: AgentId,
    task: TaskId,
    lease: String,
    _dir: tempfile::TempDir,
}

async fn fixture(cap: Option<u32>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let h = start_configured(dir.path(), |cfg| {
        if let Some(n) = cap {
            cfg.thread_cap = n;
        }
        cfg.artifact_max_bytes = 1000;
    })
    .await;
    let c = pinned_client(h.fingerprint);
    let (_, t_req) = join_member(&h, &c, "요청자").await;
    let (_, t_work) = join_member(&h, &c, "일꾼").await;
    let req = register_agent(&h, &c, &t_req, "req", vec![]).await;
    let work = register_agent(&h, &c, &t_work, "w", vec![cap_("web")]).await;
    let task = create_task(&h, &c, &t_req, &new_task(&req, Target::Agent(work.clone()))).await;
    let lease = claim_lease(&h, &c, &t_work, &task, &work).await;
    Fixture { h, c, t_req, t_work, req, work, task, lease, _dir: dir }
}

fn cap_(n: &str) -> proto::CapabilityInfo {
    cap(n, "/w/web", None)
}

fn msg(from: &AgentId, kind: MsgKind, body: &str) -> PostMessage {
    PostMessage { from: from.clone(), kind, body: body.into(), needs_human: false, answered_by: None }
}

impl Fixture {
    async fn post(&self, token: &str, m: &PostMessage) -> reqwest::Response {
        self.c.post(url(&self.h, &format!("/v1/tasks/{}/messages", self.task))).bearer_auth(token).json(m).send().await.unwrap()
    }
    async fn messages(&self, token: &str, after: Option<&str>) -> Vec<Message> {
        let q = after.map(|a| format!("?after={a}")).unwrap_or_default();
        self.c.get(url(&self.h, &format!("/v1/tasks/{}/messages{q}", self.task))).bearer_auth(token).send().await.unwrap().json().await.unwrap()
    }
}

#[tokio::test]
async fn messages_roundtrip_with_after_and_events() {
    let f = fixture(None).await;
    let mut ws = ws_connect(&f.h, &f.t_req).await.unwrap();
    let q = PostMessage { needs_human: true, ..msg(&f.work, MsgKind::Question, "어느 브랜치?") };
    assert_eq!(f.post(&f.t_work, &q).await.status(), 200);
    let a = PostMessage { answered_by: Some(AnsweredBy::Ai), ..msg(&f.req, MsgKind::Answer, "main") };
    assert_eq!(f.post(&f.t_req, &a).await.status(), 200);
    let all = f.messages(&f.t_req, None).await;
    assert_eq!(all.len(), 2);
    assert!(all[0].needs_human && all[0].kind == MsgKind::Question);
    assert_eq!(all[1].answered_by, Some(AnsweredBy::Ai));
    let raw: serde_json::Value = serde_json::to_value(&all[1]).unwrap();
    assert_eq!(raw["answered_by"], "ai");
    let rest = f.messages(&f.t_work, Some(all[0].id.as_str())).await;
    assert_eq!(rest, vec![all[1].clone()]);
    assert_eq!(next_event(&mut ws).await, Event::NewMessage(all[0].clone()));
    assert_eq!(next_event(&mut ws).await, Event::NewMessage(all[1].clone()));
    f.h.shutdown().await;
}

#[tokio::test]
async fn outsider_agent_cannot_post() {
    let f = fixture(None).await;
    let (_, t3) = join_member(&f.h, &f.c, "구경꾼").await;
    let other = register_agent(&f.h, &f.c, &t3, "o", vec![]).await;
    // An agent that is neither requester nor claimer.
    assert_eq!(f.post(&t3, &msg(&other, MsgKind::Question, "hi")).await.status(), 403);
    // Someone else's agent id under my token.
    assert_eq!(f.post(&t3, &msg(&f.work, MsgKind::Question, "hi")).await.status(), 403);
    // Host-owned kinds are refused.
    assert_eq!(f.post(&f.t_work, &msg(&f.work, MsgKind::Result, "x")).await.status(), 400);
    assert!(f.messages(&t3, None).await.is_empty(), "any member can read, none was stored");
    f.h.shutdown().await;
}

#[tokio::test]
async fn thread_pauses_at_cap() {
    let f = fixture(Some(3)).await;
    let mut ws = ws_connect(&f.h, &f.t_req).await.unwrap();
    for i in 0..3 {
        let who = if i % 2 == 0 { (&f.t_work, &f.work) } else { (&f.t_req, &f.req) };
        assert_eq!(f.post(who.0, &msg(who.1, MsgKind::Question, &format!("m{i}"))).await.status(), 200, "post {i}");
    }
    assert_eq!(get_task(&f.h, &f.c, &f.t_req, &f.task).await.state, TaskState::Paused);
    let r = f.post(&f.t_work, &msg(&f.work, MsgKind::Question, "m3")).await;
    assert_eq!(r.status(), 423);
    // The thread keeps the three posts plus the host's pause notice; the refused one is not stored.
    let all = f.messages(&f.t_req, None).await;
    let human: Vec<_> = all.iter().filter(|m| m.kind != MsgKind::System).collect();
    assert_eq!(human.len(), 3);
    assert!(all.iter().any(|m| m.kind == MsgKind::System));
    // Events: 3 messages, then the pause notice and the state change/ThreadPaused.
    let mut seen_paused = false;
    for _ in 0..8 {
        if next_event(&mut ws).await == (Event::ThreadPaused { task_id: f.task.clone() }) {
            seen_paused = true;
            break;
        }
    }
    assert!(seen_paused);
    f.h.shutdown().await;
}

#[tokio::test]
async fn resume_allows_more_messages() {
    let f = fixture(Some(2)).await;
    for i in 0..2 {
        assert_eq!(f.post(&f.t_work, &msg(&f.work, MsgKind::Question, &format!("m{i}"))).await.status(), 200);
    }
    assert_eq!(f.post(&f.t_work, &msg(&f.work, MsgKind::Question, "blocked")).await.status(), 423);
    f.h.resume_thread(&f.task).unwrap();
    // Back to what it was before pausing, still held by the same lease.
    let v = get_task(&f.h, &f.c, &f.t_req, &f.task).await;
    assert_eq!((v.state, v.claimed_by.as_ref()), (TaskState::Claimed, Some(&f.work)));
    assert_eq!(heartbeat(&f.h, &f.c, &f.t_work, &f.task, &f.lease).await.status(), 200);
    assert_eq!(f.post(&f.t_work, &msg(&f.work, MsgKind::Question, "again")).await.status(), 200);
    // Resuming a thread that is not paused is an error.
    assert!(f.h.resume_thread(&f.task).is_err());
    f.h.shutdown().await;
}

#[tokio::test]
async fn finish_posts_result_or_failure_to_thread() {
    let f = fixture(Some(2)).await;
    // The host's own messages do not count toward the cap.
    assert_eq!(finish(&f.h, &f.c, &f.t_work, &f.task, TaskState::Failed, "빌드가 깨졌습니다", &f.lease).await.status(), 200);
    let all = f.messages(&f.t_req, None).await;
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].kind, all[0].body.as_str(), &all[0].from), (MsgKind::Failure, "빌드가 깨졌습니다", &f.work));

    let t2 = create_task(&f.h, &f.c, &f.t_req, &new_task(&f.req, Target::Agent(f.work.clone()))).await;
    let l2 = claim_lease(&f.h, &f.c, &f.t_work, &t2, &f.work).await;
    assert_eq!(finish(&f.h, &f.c, &f.t_work, &t2, TaskState::Done, "PR #1", &l2).await.status(), 200);
    let m: Vec<Message> = f.c.get(url(&f.h, &format!("/v1/tasks/{t2}/messages"))).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!((m[0].kind, m[0].body.as_str()), (MsgKind::Result, "PR #1"));
    // A finished thread takes no more posts.
    assert_eq!(f.post(&f.t_work, &msg(&f.work, MsgKind::Question, "late")).await.status(), 409);
    f.h.shutdown().await;
}

fn entry(kind: WorklogKind, text: &str) -> WorklogEntry {
    WorklogEntry { at: 1, kind, text: text.into() }
}

#[tokio::test]
async fn worklog_append_and_read_by_any_member() {
    let f = fixture(None).await;
    let u = url(&f.h, &format!("/v1/tasks/{}/worklog", f.task));
    let batch = vec![entry(WorklogKind::Read, "a.rs"), entry(WorklogKind::Command, "cargo test")];
    assert_eq!(f.c.post(&u).bearer_auth(&f.t_work).json(&batch).send().await.unwrap().status(), 200);
    assert_eq!(f.c.post(&u).bearer_auth(&f.t_work).json(&vec![entry(WorklogKind::Usage, "1200 tokens")]).send().await.unwrap().status(), 200);
    let got: Vec<WorklogEntry> = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!((got[0].kind, got[1].text.as_str(), got[2].kind), (WorklogKind::Read, "cargo test", WorklogKind::Usage));
    let raw: serde_json::Value = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!(raw[0]["kind"], "read");
    f.h.shutdown().await;
}

#[tokio::test]
async fn changes_worklog_entry_round_trips_through_the_store() {
    let f = fixture(None).await;
    let u = url(&f.h, &format!("/v1/tasks/{}/worklog", f.task));
    let batch = vec![entry(WorklogKind::Changes, "변경 내용: 파일 1개, +1 −0\n- 추가 a.rs (+1 −0)")];
    assert_eq!(f.c.post(&u).bearer_auth(&f.t_work).json(&batch).send().await.unwrap().status(), 200);
    let got: Vec<WorklogEntry> = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!(got, batch);
    let raw: serde_json::Value = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!(raw[0]["kind"], "changes");

    // A kind from a newer runner is kept (as unknown) instead of breaking the whole worklog.
    let future = serde_json::json!([{"at": 2, "kind": "screenshot", "text": "later"}]);
    assert_eq!(f.c.post(&u).bearer_auth(&f.t_work).json(&future).send().await.unwrap().status(), 200);
    let got: Vec<WorklogEntry> = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!((got.len(), got[1].kind, got[1].text.as_str()), (2, WorklogKind::Unknown, "later"));
    f.h.shutdown().await;
}

#[tokio::test]
async fn only_claimer_can_append_worklog() {
    let f = fixture(None).await;
    let u = url(&f.h, &format!("/v1/tasks/{}/worklog", f.task));
    let batch = vec![entry(WorklogKind::Note, "x")];
    assert_eq!(f.c.post(&u).bearer_auth(&f.t_req).json(&batch).send().await.unwrap().status(), 403);
    let nope = url(&f.h, "/v1/tasks/nope/worklog");
    assert_eq!(f.c.post(&nope).bearer_auth(&f.t_work).json(&batch).send().await.unwrap().status(), 404);
    let got: Vec<WorklogEntry> = f.c.get(&u).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert!(got.is_empty());
    f.h.shutdown().await;
}

#[tokio::test]
async fn list_tasks_newest_first_with_filters() {
    let f = fixture(None).await;
    let t2 = create_task(&f.h, &f.c, &f.t_req, &new_task(&f.req, Target::Capability("web".into()))).await;
    let t3 = create_task(&f.h, &f.c, &f.t_req, &new_task(&f.req, Target::Capability("web".into()))).await;
    let list = |q: String| {
        let (c, u, t) = (f.c.clone(), url(&f.h, &format!("/v1/tasks{q}")), f.t_work.clone());
        async move { c.get(u).bearer_auth(t).send().await.unwrap() }
    };
    let all: Vec<proto::TaskView> = list(String::new()).await.json().await.unwrap();
    assert_eq!(all.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), vec![t3.clone(), t2.clone(), f.task.clone()]);
    let queued: Vec<proto::TaskView> = list("?state=queued&limit=1".into()).await.json().await.unwrap();
    assert_eq!(queued.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), vec![t3]);
    let claimed: Vec<proto::TaskView> = list("?state=claimed".into()).await.json().await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(list("?state=bogus".into()).await.status(), 400);
    f.h.shutdown().await;
}

async fn upload(f: &Fixture, token: &str, filename: &str, bytes: Vec<u8>, task: Option<&TaskId>) -> reqwest::Response {
    let mut form = reqwest::multipart::Form::new();
    if let Some(t) = task {
        form = form.text("task_id", t.to_string());
    }
    form = form.part("file", reqwest::multipart::Part::bytes(bytes).file_name(filename.to_string()));
    f.c.post(url(&f.h, "/v1/artifacts")).bearer_auth(token).multipart(form).send().await.unwrap()
}

#[tokio::test]
async fn artifact_name_is_sanitized() {
    let f = fixture(None).await;
    let r = upload(&f, &f.t_work, "../../etc/passwd", b"secret".to_vec(), Some(&f.task)).await;
    assert_eq!(r.status(), 200);
    let id = r.json::<serde_json::Value>().await.unwrap()["artifact_id"].as_str().unwrap().to_string();
    // Stored under the artifacts dir by id, never by the client's name.
    let dir = f._dir.path().join("artifacts");
    let stored: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(stored, vec![id.clone()]);
    assert!(!f._dir.path().join("etc").exists() && !f._dir.path().parent().unwrap().join("etc").exists());

    let r = f.c.get(url(&f.h, &format!("/v1/artifacts/{id}"))).bearer_auth(&f.t_req).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let cd = r.headers()["content-disposition"].to_str().unwrap().to_string();
    assert!(cd.starts_with("attachment; filename=\"passwd\""), "{cd}");
    assert_eq!(r.bytes().await.unwrap().as_ref(), b"secret");

    // `"` is one of the characters Windows refuses in file names, so it is stored as `_`.
    let r = upload(&f, &f.t_work, "보고서 \"v2\".txt", b"x".to_vec(), None).await;
    let id = r.json::<serde_json::Value>().await.unwrap()["artifact_id"].as_str().unwrap().to_string();
    let r = f.c.get(url(&f.h, &format!("/v1/artifacts/{id}"))).bearer_auth(&f.t_req).send().await.unwrap();
    let cd = r.headers()["content-disposition"].to_str().unwrap().to_string();
    assert!(cd.is_ascii() && cd.contains("filename*=UTF-8''%EB%B3%B4%EA%B3%A0%EC%84%9C%20_v2_.txt"), "{cd}");
    assert!(!cd.contains("\"v2\""), "{cd}");
    // Unknown id and missing token.
    assert_eq!(f.c.get(url(&f.h, "/v1/artifacts/nope")).bearer_auth(&f.t_req).send().await.unwrap().status(), 404);
    assert_eq!(f.c.get(url(&f.h, &format!("/v1/artifacts/{id}"))).send().await.unwrap().status(), 401);
    f.h.shutdown().await;
}

#[tokio::test]
async fn artifact_over_limit_rejected() {
    let f = fixture(None).await; // limit is 1000 bytes in the fixture
    let r = upload(&f, &f.t_work, "big.bin", vec![7u8; 1001], None).await;
    assert_eq!(r.status(), 413);
    let dir = f._dir.path().join("artifacts");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "partial file removed");
    assert_eq!(upload(&f, &f.t_work, "ok.bin", vec![7u8; 1000], None).await.status(), 200);
    // Unknown task id is refused and leaves nothing behind.
    let r = upload(&f, &f.t_work, "a", b"a".to_vec(), Some(&TaskId("nope".into()))).await;
    assert_eq!(r.status(), 404);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    f.h.shutdown().await;
}

#[tokio::test]
async fn task_artifacts_are_listed_oldest_first() {
    let f = fixture(None).await;
    let up = |name: &'static str, task: Option<TaskId>| {
        let f = &f;
        async move { upload(f, &f.t_work, name, b"abc".to_vec(), task.as_ref()).await.json::<serde_json::Value>().await.unwrap()["artifact_id"].as_str().unwrap().to_string() }
    };
    let a = up("a.png", Some(f.task.clone())).await;
    let b = up("../b.txt", Some(f.task.clone())).await;
    up("loose.txt", None).await;
    let list: Vec<proto::ArtifactInfo> =
        f.c.get(url(&f.h, &format!("/v1/tasks/{}/artifacts", f.task))).bearer_auth(&f.t_req).send().await.unwrap().json().await.unwrap();
    assert_eq!(list.iter().map(|x| (x.id.to_string(), x.name.as_str(), x.size)).collect::<Vec<_>>(), vec![(a, "a.png", 3), (b, "b.txt", 3)]);
    assert!(list.iter().all(|x| !x.uploaded_by.as_str().is_empty()));
    assert_eq!(f.c.get(url(&f.h, "/v1/tasks/nope/artifacts")).bearer_auth(&f.t_req).send().await.unwrap().status(), 404);
    assert_eq!(f.c.get(url(&f.h, &format!("/v1/tasks/{}/artifacts", f.task))).send().await.unwrap().status(), 401);
    f.h.shutdown().await;
}
