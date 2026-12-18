//! Room, thread and activity queries, the human reply and artifacts (Task 7).

use appcore::hosted::NetCfg;
use appcore::join::self_join;
use appcore::serve_sup::ServeSupervisor;
use appcore::{App, AppConfig};
use cli::ServeOptions;
use member::{MemoryTokenStore, RoomClient, TokenStore};
use proto::{AgentId, AgentRegistration, MemberId, MsgKind, NewTask, PostMessage, RoomId, TaskId, TaskState, Target, WorklogEntry, WorklogKind};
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

async fn register(c: &RoomClient, name: &str) -> AgentId {
    c.register_agents(&[AgentRegistration { name: name.into(), runtime: "claude".into(), capabilities: vec![] }]).await.unwrap();
    c.agents().await.unwrap().into_iter().find(|a| a.name == name).unwrap().id
}

/// `owner` hosts "팀" and joined it itself (agent `owner-agent`); `worker` is a second app that
/// joined it (agent `worker-agent`).
struct Room {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    owner: App,
    worker: App,
    room: RoomId,
    owner_client: RoomClient,
    worker_client: RoomClient,
    owner_agent: AgentId,
    worker_agent: AgentId,
}

async fn room() -> Room {
    let (oh, wh) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let owner = app(oh.path());
    let worker = app(wh.path());
    let (room, invite) = owner.hosted.create("팀", proto::Autonomy::A, &[]).await.unwrap();
    self_join(&owner.home, &owner.hosted, &room, "방장", owner.tokens.clone()).await.unwrap();
    let pending = cli::join_room(&worker.home, &invite.encode(), "일꾼", true, worker.tokens.clone(), None).await.unwrap();
    owner.hosted.approve(&room, &MemberId(pending.member_id().to_string())).unwrap();
    pending.wait_approved().await.unwrap();
    let owner_client = owner.client(&room).await.unwrap();
    let worker_client = worker.client(&room).await.unwrap();
    let owner_agent = register(&owner_client, "owner-agent").await;
    let worker_agent = register(&worker_client, "worker-agent").await;
    Room { _dirs: (oh, wh), owner, worker, room, owner_client, worker_client, owner_agent, worker_agent }
}

impl Room {
    async fn task(&self, from: &RoomClient, from_agent: &AgentId, to: &AgentId, body: &str) -> TaskId {
        from.create_task(&NewTask { from_agent: from_agent.clone(), target: Target::Agent(to.clone()), kind: "code".into(), body: body.into(), autonomy: None, attachments: vec![] }).await.unwrap()
    }

    async fn ask(&self, task: &TaskId, body: &str) -> proto::Message {
        let q = PostMessage { from: self.worker_agent.clone(), kind: MsgKind::Question, body: body.into(), needs_human: false, answered_by: None };
        self.worker_client.post_message(task, &q).await.unwrap()
    }

    async fn close(self) {
        self.owner.hosted.shutdown_all().await;
    }
}

#[tokio::test]
async fn thread_detail_shows_messages_steps_changes() {
    let r = room().await;
    let task = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "로그인 버그 고치기\n자세한 내용").await;
    let lease = r.worker_client.claim(&task, &r.worker_agent).await.unwrap().lease_id;
    r.ask(&task, "어느 브랜치인가요?").await;
    let a = PostMessage { from: r.owner_agent.clone(), kind: MsgKind::Answer, body: "main 입니다".into(), needs_human: false, answered_by: Some(proto::AnsweredBy::Ai) };
    r.owner_client.post_message(&task, &a).await.unwrap();
    let w = |at, kind, text: &str| WorklogEntry { at, kind, text: text.into() };
    let log = [
        w(1, WorklogKind::Read, "src/login.rs"),
        w(2, WorklogKind::Edit, "src/login.rs"),
        w(3, WorklogKind::Command, "cargo test"),
        w(4, WorklogKind::Usage, "입력 10 · 출력 20 토큰"),
        w(5, WorklogKind::Changes, "변경 내용: 파일 1개, +2 −1, 커밋 1개\n- 수정 src/login.rs (+2 −1)\n전체 diff: 결과물 art-1 (changes.patch)"),
    ];
    r.worker_client.post_worklog(&task, &log).await.unwrap();
    r.worker_client.finish(&task, TaskState::Done, "고쳤습니다", &lease).await.unwrap();

    let d = r.owner.thread_detail(&r.room, &task).await.unwrap();
    assert_eq!(d.task.body_first_line, "로그인 버그 고치기");
    assert_eq!((d.task.from.as_str(), d.task.target.as_str(), d.task.state.as_str()), ("owner-agent", "worker-agent", "done"));
    assert_eq!(d.autonomy, "A");
    assert_eq!(d.result.as_deref(), Some("고쳤습니다"));
    let kinds: Vec<&str> = d.messages.iter().map(|m| m.kind.as_str()).collect();
    assert!(kinds.contains(&"question") && kinds.contains(&"answer"), "{kinds:?}");
    let answer = d.messages.iter().find(|m| m.kind == "answer").unwrap();
    assert_eq!((answer.answered_by.as_deref(), answer.from_name.as_str()), (Some("ai"), "owner-agent"));
    let steps: Vec<(&str, &str)> = d.steps.iter().map(|s| (s.kind.as_str(), s.text.as_str())).collect();
    assert_eq!(steps, vec![("read", "src/login.rs"), ("edit", "src/login.rs"), ("command", "cargo test")]);
    assert_eq!(d.changes.unwrap().patch_artifact_id.as_deref(), Some("art-1"));
    assert_eq!(d.usage.as_deref(), Some("입력 10 · 출력 20 토큰"));
    assert!(d.elapsed_ms.is_some_and(|e| e >= 0), "{:?}", d.elapsed_ms);
    assert!(!d.paused);
    assert_eq!(d.waiting_human_question_id, None);
    assert!(!d.task.needs_human);

    let list = r.owner.list_threads(&r.room, None).await.unwrap();
    assert_eq!(list.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec![task.as_str()]);
    r.close().await;
}

#[tokio::test]
async fn reply_as_human_marks_human() {
    let r = room().await;
    let task = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "배포 준비").await;
    r.worker_client.claim(&task, &r.worker_agent).await.unwrap();
    let q = r.ask(&task, "운영 DB 를 지워도 될까요?").await;

    let d = r.owner.thread_detail(&r.room, &task).await.unwrap();
    assert_eq!(d.waiting_human_question_id.as_deref(), Some(q.id.as_str()));
    assert!(d.task.needs_human);
    assert!(r.owner.list_threads(&r.room, Some(10)).await.unwrap()[0].needs_human);

    let m = r.owner.reply_as_human(&r.room, &task, "  안 됩니다  ").await.unwrap();
    assert_eq!((m.kind.as_str(), m.answered_by.as_deref(), m.body.as_str()), ("answer", Some("human"), "안 됩니다"));
    assert_eq!(m.label, "답변 (사람)");
    assert_eq!(m.from_name, "owner-agent");
    assert_eq!(r.owner.thread_detail(&r.room, &task).await.unwrap().waiting_human_question_id, None);
    assert_eq!(r.owner.reply_as_human(&r.room, &task, "  ").await.unwrap_err().message, "답장 내용을 적어 주세요.");
    r.close().await;
}

#[tokio::test]
async fn reply_rejected_for_foreign_task() {
    let r = room().await;
    // The worker sent this one: the owner's PC may not answer for it.
    let task = r.task(&r.worker_client, &r.worker_agent, &r.owner_agent, "남의 작업").await;
    let err = r.owner.reply_as_human(&r.room, &task, "대신 답합니다").await.unwrap_err();
    assert_eq!(err.message, "이 PC 의 에이전트가 보낸 작업에만 답할 수 있습니다.");
    r.close().await;
}

#[tokio::test]
async fn resume_only_for_host_and_paused() {
    let r = room().await;
    let task = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "길어지는 대화").await;
    r.worker_client.claim(&task, &r.worker_agent).await.unwrap();
    assert_eq!(r.owner.resume_thread(&r.room, &task).unwrap_err().message, "대화 상한에 닿아 멈춘 작업만 이어갈 수 있습니다.");

    // `cli::start_room` keeps the host's default cap (20): talk until the thread pauses.
    let q = PostMessage { from: r.worker_agent.clone(), kind: MsgKind::Question, body: "또 질문".into(), needs_human: false, answered_by: None };
    let mut paused = false;
    for _ in 0..40 {
        if r.worker_client.post_message(&task, &q).await.is_err() {
            paused = true;
            break;
        }
    }
    assert!(paused, "thread never paused");
    assert!(r.owner.thread_detail(&r.room, &task).await.unwrap().paused);

    assert_eq!(r.worker.resume_thread(&r.room, &task).unwrap_err().message, "이 PC 가 방장인 방이 아닙니다.");
    r.owner.resume_thread(&r.room, &task).unwrap();
    let d = r.owner.thread_detail(&r.room, &task).await.unwrap();
    assert!(!d.paused);
    assert_eq!(d.task.state, "claimed");
    r.close().await;
}

#[tokio::test]
async fn activity_lists_sent_and_received_only() {
    let r = room().await;
    let sent = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "보낸 작업").await;
    let received = r.task(&r.worker_client, &r.worker_agent, &r.owner_agent, "받은 작업").await;
    r.owner_client.claim(&received, &r.owner_agent).await.unwrap();
    // Neither sent nor taken by the owner's agents.
    r.task(&r.worker_client, &r.worker_agent, &r.worker_agent, "남끼리 작업").await;

    let rows = r.owner.activity(None).await;
    let got: Vec<(&str, &str, &str)> = rows.iter().map(|a| (a.task.id.as_str(), a.direction.as_str(), a.room_name.as_str())).collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.contains(&(sent.as_str(), "sent", "팀")), "{got:?}");
    assert!(got.contains(&(received.as_str(), "received", "팀")), "{got:?}");
    assert!(rows[0].task.created_at >= rows[1].task.created_at);
    assert_eq!(r.owner.activity(Some(1)).await.len(), 1);
    r.close().await;
}

#[tokio::test]
async fn preview_rejects_non_image() {
    let r = room().await;
    let text = r.worker_client.upload_artifact(None, "note.txt", b"hello".to_vec()).await.unwrap();
    let err = r.owner.preview_artifact(&r.room, text.as_str()).await.unwrap_err();
    assert_eq!(err.message, "미리보기는 10MB 이하 이미지에만 됩니다.");

    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"rest"].concat();
    let img = r.worker_client.upload_artifact(None, "shot.png", png.clone()).await.unwrap();
    let p = r.owner.preview_artifact(&r.room, img.as_str()).await.unwrap();
    assert_eq!(p.mime, "image/png");
    use base64::Engine;
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&p.data_base64).unwrap(), png);

    assert_eq!(r.owner.preview_artifact(&r.room, "../etc").await.unwrap_err().message, "결과물 id 가 올바르지 않습니다.");
    let saved = r.owner.download_artifact(&r.room, img.as_str()).await.unwrap();
    assert!(saved.starts_with(r.owner.download_dir.as_path()) && saved.ends_with("shot.png"), "{}", saved.display());
    r.close().await;
}

#[tokio::test]
async fn preview_stops_at_size_cap() {
    let r = room().await;
    // An image header, so only the size can reject it.
    let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
    big.resize(appcore::queries::PREVIEW_MAX_BYTES as usize + 1024 * 1024, 0);
    let id = r.worker_client.upload_artifact(None, "big.png", big).await.unwrap();
    let err = r.owner.preview_artifact(&r.room, id.as_str()).await.unwrap_err();
    assert_eq!(err.message, "미리보기는 10MB 이하 이미지에만 됩니다.");
    r.close().await;
}

#[tokio::test]
async fn activity_reports_unreachable_rooms() {
    let r = room().await;
    let task = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "보낸 일").await;
    // A second room the owner joined whose host then goes away.
    let gone_home = tempfile::tempdir().unwrap();
    let gone = app(gone_home.path());
    let (gone_room, invite) = gone.hosted.create("꺼진 방", proto::Autonomy::A, &[]).await.unwrap();
    let pending = cli::join_room(&r.owner.home, &invite.encode(), "방장", true, r.owner.tokens.clone(), None).await.unwrap();
    gone.hosted.approve(&gone_room, &MemberId(pending.member_id().to_string())).unwrap();
    pending.wait_approved().await.unwrap();
    gone.hosted.shutdown_all().await;

    let started = std::time::Instant::now();
    let report = r.owner.activity_report(None).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
    assert_eq!(report.rows.iter().map(|a| a.task.id.as_str()).collect::<Vec<_>>(), vec![task.as_str()]);
    assert_eq!(report.unreachable.len(), 1, "{:?}", report.unreachable);
    assert_eq!((report.unreachable[0].room_id.as_str(), report.unreachable[0].room_name.as_str()), (gone_room.as_str(), "꺼진 방"));
    // The plain list still works and skips the room.
    assert_eq!(r.owner.activity(None).await.len(), 1);
    r.close().await;
}

#[tokio::test]
async fn room_list_and_detail_for_host_and_member() {
    let r = room().await;
    let owner_rooms = r.owner.list_rooms().await;
    assert_eq!(owner_rooms.len(), 1);
    assert!(owner_rooms[0].is_host && owner_rooms[0].connected == "online");
    assert_eq!((owner_rooms[0].name.as_str(), owner_rooms[0].member_count, owner_rooms[0].pending_count), ("팀", 2, 0));
    let worker_rooms = r.worker.list_rooms().await;
    assert!(!worker_rooms[0].is_host && worker_rooms[0].connected == "online");

    let d = r.owner.room_detail(&r.room).await.unwrap();
    let mut names: Vec<&str> = d.members.iter().map(|m| m.name.as_str()).collect();
    names.sort();
    assert_eq!(names, vec!["방장", "일꾼"]);
    assert_eq!(d.agents.len(), 2);
    assert_eq!(d.room_max, "A");
    let w = r.worker.room_detail(&r.room).await.unwrap();
    assert_eq!(w.agents.len(), 2);
    assert!(w.pending.is_empty());
    assert_eq!(w.members.len(), 2);
    r.close().await;
}

#[tokio::test]
async fn thread_detail_lists_the_claimers_result_files() {
    let r = room().await;
    let task = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "화면 캡처").await;
    let lease = r.worker_client.claim(&task, &r.worker_agent).await.unwrap().lease_id;
    let shot = r.worker_client.upload_artifact(Some(&task), "after.PNG", vec![1, 2, 3]).await.unwrap();
    let report = r.worker_client.upload_artifact(Some(&task), "report.txt", vec![0; 10]).await.unwrap();
    let patch = r.worker_client.upload_artifact(Some(&task), "task.patch", b"diff".to_vec()).await.unwrap();
    // Someone other than the claimer tagging a file with the task is not a result.
    r.owner_client.upload_artifact(Some(&task), "not-a-result.txt", vec![1]).await.unwrap();
    let summary = format!("변경 내용: 파일 1개, +1 −0\n- 수정 a.rs (+1 −0)\n전체 diff: 결과물 {patch} (task.patch)");
    r.worker_client.post_worklog(&task, &[WorklogEntry { at: 1, kind: WorklogKind::Changes, text: summary }]).await.unwrap();
    r.worker_client.finish(&task, TaskState::Done, "끝", &lease).await.unwrap();

    let d = r.owner.thread_detail(&r.room, &task).await.unwrap();
    let got: Vec<(&str, &str, u64, &str)> = d.artifacts.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.size, a.kind.as_str())).collect();
    assert_eq!(
        got,
        vec![(shot.as_str(), "after.PNG", 3, "image"), (report.as_str(), "report.txt", 10, "file"), (patch.as_str(), "task.patch", 4, "patch")]
    );
    // A queued task has no results yet.
    let other = r.task(&r.owner_client, &r.owner_agent, &r.worker_agent, "다음 일").await;
    r.owner_client.upload_artifact(Some(&other), "input.txt", vec![1]).await.unwrap();
    assert!(r.owner.thread_detail(&r.room, &other).await.unwrap().artifacts.is_empty());
    r.close().await;
}
