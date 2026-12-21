//! Shared workspaces in the app: the pure view, notices and the operations on a loopback room
//! (Task 10).

use appcore::hosted::NetCfg;
use appcore::join::self_join;
use appcore::notify::workspace_notices;
use appcore::serve_sup::ServeSupervisor;
use appcore::{workspace_view, App, AppConfig};
use cli::ServeOptions;
use member::{MemoryTokenStore, RoomClient, TokenStore};
use proto::{
    AgentId, AgentRegistration, CapabilityInfo, ItemState, MemberId, MessageId, MsgKind,
    PostMessage, RoomId, TaskId, WorkspaceId, WorkspaceItem, WorkspaceMember, WorkspaceMessage,
    WorkspacePhase, WorkspaceRole, WorkspaceSnapshot, WorkspaceState, WsMsgKind,
};
use runner::StaticCreds;
use std::path::Path;
use std::sync::Arc;

fn member(id: &str, name: &str, role: WorkspaceRole) -> WorkspaceMember {
    WorkspaceMember {
        member_id: MemberId(id.into()),
        name: name.into(),
        role,
        online: true,
    }
}

fn item(id: &str, by: &str, state: ItemState) -> WorkspaceItem {
    WorkspaceItem {
        id: TaskId(id.into()),
        requested_by: MemberId(by.into()),
        body: format!("{id} 요청\n자세히"),
        state,
        created_at: 1,
        started_at: None,
        ended_at: None,
        result: None,
        commit: None,
    }
}

fn msg(id: &str, kind: WsMsgKind, by: Option<&str>, answered: bool) -> WorkspaceMessage {
    WorkspaceMessage {
        id: MessageId(id.into()),
        kind,
        by_member: by.map(|b| MemberId(b.into())),
        item_id: None,
        reply_to: None,
        body: format!("{id} 글"),
        answered,
        at: 2,
    }
}

/// Owner `o` (주인), participant `p` (민수); agent `코더`.
fn snapshot() -> WorkspaceSnapshot {
    let owner = member("o", "주인", WorkspaceRole::Owner);
    WorkspaceSnapshot {
        id: WorkspaceId("w1".into()),
        room_id: RoomId("r".into()),
        seq: 3,
        title: "결제 화면".into(),
        state: WorkspaceState::Open,
        phase: WorkspacePhase::Running,
        owner: owner.clone(),
        agent_id: AgentId("a".into()),
        agent_name: "코더".into(),
        capability: "web".into(),
        repo: Some("github.com/o/web".into()),
        folder_name: "web".into(),
        branch: "agent-room/ws-w1".into(),
        base_commit: None,
        members: vec![owner, member("p", "민수", WorkspaceRole::Participant)],
        current: Some(item("i2", "p", ItemState::Running)),
        paused: false,
        queue: vec![item("i3", "o", ItemState::Queued)],
        history: vec![item("i1", "p", ItemState::Done)],
        worklog: vec![proto::WorklogEntry {
            at: 5,
            kind: proto::WorklogKind::Read,
            text: "src/a.rs".into(),
        }],
        worklog_item: Some(TaskId("i2".into())),
        worklog_truncated: false,
        conversation: vec![msg("m1", WsMsgKind::Chat, Some("p"), false)],
        conversation_truncated: false,
        changes: None,
        pr_url: None,
        end_note: None,
        created_at: 1,
        ended_at: None,
    }
}

#[test]
fn view_is_pure() {
    let snap = snapshot();
    let (a, b) = (workspace_view(&snap), workspace_view(&snap.clone()));
    assert_eq!(a, b);
    assert_eq!(
        (a.id.as_str(), a.seq, a.phase.as_str(), a.state.as_str()),
        ("w1", 3, "running", "open")
    );
    assert_eq!(a.current.as_ref().unwrap().state, "running");
    assert_eq!(a.steps.len(), 1);
    // Nothing about who looks is in the view.
    let json = serde_json::to_value(&a).unwrap();
    for k in ["viewer", "isOwner", "memberId"] {
        assert!(json.get(k).is_none(), "{k} in {json}");
    }
    assert!(
        json.get("openQuestionId").is_some() && json.get("folderName").is_some(),
        "{json}"
    );
}

#[test]
fn author_names() {
    let mut snap = snapshot();
    snap.conversation = vec![
        msg("m1", WsMsgKind::Chat, Some("p"), false),
        msg("q1", WsMsgKind::Question, None, false),
        msg("s1", WsMsgKind::System, None, false),
        msg("q2", WsMsgKind::Question, None, true),
    ];
    let v = workspace_view(&snap);
    let names: Vec<&str> = v
        .conversation
        .iter()
        .map(|m| m.author_name.as_str())
        .collect();
    assert_eq!(names, vec!["민수", "코더 (AI)", "Agent Room", "코더 (AI)"]);
    assert_eq!(v.conversation[0].author_id.as_deref(), Some("p"));
    assert_eq!(v.open_question_id.as_deref(), Some("q1"));
    assert_eq!(v.conversation[1].kind, "question");
}

/// A question whose item already ended is closed (the host marks it answered). Older hosts left
/// it open: the view and the notices still treat it as closed, so no reply box, no scroll pin and
/// no "AI 질문" notice on a first look.
#[test]
fn question_of_an_ended_item_is_not_open() {
    let mut snap = snapshot();
    let mut q = msg("q1", WsMsgKind::Question, None, false);
    q.item_id = Some(TaskId("i1".into()));
    snap.conversation = vec![q];
    assert_eq!(workspace_view(&snap).open_question_id, None);
    assert!(workspace_notices(None, &snap, &MemberId("p".into())).iter().all(|n| n.kind != "workspace_question"));
    snap.conversation[0].item_id = Some(TaskId("i2".into()));
    assert_eq!(workspace_view(&snap).open_question_id.as_deref(), Some("q1"));
}

#[test]
fn departed_requester_name() {
    let mut snap = snapshot();
    snap.history.push(item("i0", "gone", ItemState::Cancelled));
    snap.conversation
        .push(msg("m2", WsMsgKind::Chat, Some("gone"), false));
    let v = workspace_view(&snap);
    let gone = v.history.iter().find(|i| i.id == "i0").unwrap();
    assert_eq!(
        (
            gone.requester_name.as_str(),
            gone.requester_id.as_str(),
            gone.state.as_str()
        ),
        ("나간 참여자", "gone", "cancelled")
    );
    assert_eq!(v.history[0].requester_name, "민수");
    assert_eq!(v.conversation.last().unwrap().author_name, "나간 참여자");
}

#[test]
fn notices_question_once_done_and_pr() {
    let me = MemberId("p".into());
    let prev = snapshot();
    // A new question, my running item done, another member's item done.
    let mut next = prev.clone();
    next.seq = 4;
    next.conversation
        .push(msg("q1", WsMsgKind::Question, None, false));
    let mut done = next.current.take().unwrap();
    done.state = ItemState::Done;
    next.history.push(done);
    let mut theirs = next.queue.remove(0);
    theirs.state = ItemState::Failed;
    next.history.push(theirs);
    let n = workspace_notices(Some(&prev), &next, &me);
    let kinds: Vec<(&str, &str)> = n.iter().map(|n| (n.kind, n.body.as_str())).collect();
    assert_eq!(
        kinds,
        vec![
            (
                "workspace_question",
                "'결제 화면' 공동 작업 공간에서 AI가 답을 기다립니다."
            ),
            ("workspace_done", "'i2 요청' 요청이 끝났습니다.")
        ]
    );
    assert_eq!(
        (
            n[0].room.as_ref(),
            n[0].workspace.as_ref(),
            n[0].task.as_ref()
        ),
        (
            Some(&RoomId("r".into())),
            Some(&WorkspaceId("w1".into())),
            None
        )
    );
    // The same question and item again: nothing new.
    let mut again = next.clone();
    again.seq = 5;
    assert!(workspace_notices(Some(&next), &again, &me).is_empty());
    // Answered questions never notify; a PR appearing does, once.
    again.conversation.last_mut().unwrap().answered = true;
    again.pr_url = Some("https://github.com/o/web/pull/1".into());
    let n = workspace_notices(Some(&next), &again, &me);
    assert_eq!(
        n.iter()
            .map(|n| (n.kind, n.title.as_str()))
            .collect::<Vec<_>>(),
        vec![("workspace_finished", "PR 생성")]
    );
    assert!(workspace_notices(Some(&again), &again, &me).is_empty());
    // First look: an open question still waits; what ended before is history.
    let n = workspace_notices(None, &next, &me);
    assert_eq!(
        n.iter().map(|n| n.kind).collect::<Vec<_>>(),
        vec!["workspace_question"]
    );
    // Stopped and cancelled items of mine are announced too.
    let mut stop = prev.clone();
    stop.current.as_mut().unwrap().state = ItemState::Stopped;
    assert_eq!(
        workspace_notices(Some(&prev), &stop, &me)[0].title,
        "요청 중단"
    );
}

// ---- loopback room ----

fn app(home: &Path) -> App {
    let tokens: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::default());
    let (h, t) = (home.to_path_buf(), tokens.clone());
    let serve = ServeSupervisor::new(Box::new(move || {
        ServeOptions::new(
            h.clone(),
            t.clone(),
            Arc::new(StaticCreds {
                github: None,
                bitbucket: None,
            }),
        )
    }));
    App::new(
        AppConfig {
            home: home.to_path_buf(),
            tokens,
            net: NetCfg {
                allow_loopback: true,
                mdns: false,
                first_port: 0,
                ifaces: None,
            },
            download_dir: home.join("받은 파일"),
            human_needed: None,
        },
        serve,
    )
}

fn cap(name: &str, kind: &str, workdir: &str) -> CapabilityInfo {
    CapabilityInfo {
        name: name.into(),
        kind: kind.into(),
        workdir: workdir.into(),
        repo: None,
        home: "/Users/me".into(),
    }
}

/// The owner hosts the room with agent `owner-agent` (`web` code in `runner.toml` and the room,
/// `lend` lending, `other` code only in the room); `p` joined and was approved, `waiting` is
/// still pending.
struct Room {
    _dirs: Vec<tempfile::TempDir>,
    owner: App,
    p: App,
    room: RoomId,
    owner_client: RoomClient,
    p_client: RoomClient,
    agent: AgentId,
}

async fn room() -> Room {
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let owner = app(dirs[0].path());
    let p = app(dirs[1].path());
    std::fs::write(
        owner.home.join("runner.toml"),
        "[[agent]]\nname = \"owner-agent\"\nruntime = \"claude\"\n\n[[agent.capability]]\nname = \"web\"\nworkdir = \"~/work/shop/\"\nkind = \"code\"\n\n[[agent.capability]]\nname = \"lend\"\nworkdir = \"~/lend\"\nkind = \"lending\"\n",
    )
    .unwrap();
    let (room, invite) = owner
        .hosted
        .create("팀", proto::Autonomy::A, &[])
        .await
        .unwrap();
    self_join(
        &owner.home,
        &owner.hosted,
        &room,
        "방장",
        owner.tokens.clone(),
    )
    .await
    .unwrap();
    let pending = cli::join_room(
        &p.home,
        &invite.encode(),
        "민수",
        true,
        p.tokens.clone(),
        None,
    )
    .await
    .unwrap();
    owner
        .hosted
        .approve(&room, &MemberId(pending.member_id().to_string()))
        .unwrap();
    pending.wait_approved().await.unwrap();
    // Left pending: never offered.
    let second = owner.hosted.create_invite(&room).unwrap();
    cli::join_room(
        dirs[2].path(),
        &second,
        "대기자",
        true,
        Arc::new(MemoryTokenStore::default()),
        None,
    )
    .await
    .unwrap();
    let owner_client = owner.client(&room).await.unwrap();
    let p_client = p.client(&room).await.unwrap();
    let reg = AgentRegistration {
        name: "owner-agent".into(),
        runtime: "claude".into(),
        capabilities: vec![
            cap("web", "code", "/Users/me/work/shop"),
            cap("lend", "lending", "/Users/me/lend"),
            cap("other", "code", "/Users/me/other"),
        ],
    };
    owner_client.register_agents(&[reg]).await.unwrap();
    // The participant needs an agent to be visible to non-hosts; it has no code capability here.
    p_client
        .register_agents(&[AgentRegistration {
            name: "p-agent".into(),
            runtime: "claude".into(),
            capabilities: vec![],
        }])
        .await
        .unwrap();
    let agent = owner_client
        .agents()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "owner-agent")
        .unwrap()
        .id;
    Room {
        _dirs: dirs,
        owner,
        p,
        room,
        owner_client,
        p_client,
        agent,
    }
}

#[tokio::test]
async fn create_and_detail_round_trip() {
    let r = room().await;
    let choices = r.owner.workspace_choices(&r.room).await.unwrap();
    let caps: Vec<(&str, &str, &str)> = choices
        .capabilities
        .iter()
        .map(|c| {
            (
                c.agent_name.as_str(),
                c.capability.as_str(),
                c.folder_name.as_str(),
            )
        })
        .collect();
    assert_eq!(caps, vec![("owner-agent", "web", "shop")]);
    assert_eq!(choices.capabilities[0].agent_id, r.agent.as_str());
    let members: Vec<(&str, &str)> = choices
        .members
        .iter()
        .map(|m| (m.member_id.as_str(), m.name.as_str()))
        .collect();
    assert_eq!(members, vec![(r.p_client.member_id().as_str(), "민수")]);
    // Nothing of this PC's to make one on.
    assert!(r
        .p
        .workspace_choices(&r.room)
        .await
        .unwrap()
        .capabilities
        .is_empty());
    let refused = r
        .owner
        .create_workspace(&r.room, &r.agent, "lend", "제목", &[])
        .await
        .unwrap_err();
    assert_eq!(refused.message, "코드 작업을 등록해야 만들 수 있습니다.");

    let id = r
        .owner
        .create_workspace(
            &r.room,
            &r.agent,
            "web",
            "  결제 화면  ",
            &[r.p_client.member_id().clone()],
        )
        .await
        .unwrap();
    let ws = WorkspaceId(id.clone());
    let list = r.p.list_workspaces(&r.room).await.unwrap();
    assert_eq!(
        list.iter()
            .map(|w| (
                w.id.as_str(),
                w.title.as_str(),
                w.phase.as_str(),
                w.member_count
            ))
            .collect::<Vec<_>>(),
        vec![(id.as_str(), "결제 화면", "idle", 2)]
    );

    r.p.workspace_request(&r.room, &ws, "버튼 색 바꾸기")
        .await
        .unwrap();
    r.owner
        .workspace_post(&r.room, &ws, "좋아요", None)
        .await
        .unwrap();
    let mine = r.owner.workspace_detail(&r.room, &ws).await.unwrap();
    let theirs = r.p.workspace_detail(&r.room, &ws).await.unwrap();
    assert!(mine.viewer.is_owner && !theirs.viewer.is_owner);
    assert_eq!(theirs.viewer.member_id, r.p_client.member_id().as_str());
    assert_eq!(mine.view, theirs.view);
    let v = &mine.view;
    assert_eq!(
        (
            v.title.as_str(),
            v.phase.as_str(),
            v.folder_name.as_str(),
            v.queue.len()
        ),
        ("결제 화면", "queued", "shop", 1)
    );
    assert_eq!(v.queue[0].requester_name, "민수");
    let chat: Vec<(&str, &str)> = v
        .conversation
        .iter()
        .map(|m| (m.kind.as_str(), m.author_name.as_str()))
        .collect();
    // The host announces who joined.
    assert_eq!(
        chat,
        vec![
            ("system", "Agent Room"),
            ("request", "민수"),
            ("chat", "방장")
        ]
    );

    // The participant cancels their item; the owner closes.
    let item = TaskId(v.queue[0].id.clone());
    r.p.workspace_cancel(&r.room, &ws, &item).await.unwrap();
    r.owner.workspace_close(&r.room, &ws).await.unwrap();
    let closed = r.p.workspace_detail(&r.room, &ws).await.unwrap().view;
    assert_eq!(
        (closed.phase.as_str(), closed.history[0].state.as_str()),
        ("closed", "cancelled")
    );
    r.owner.hosted.shutdown_all().await;
}

#[tokio::test]
async fn reply_as_human_rejects_workspace_item() {
    let r = room().await;
    let id = r
        .owner
        .create_workspace(
            &r.room,
            &r.agent,
            "web",
            "결제",
            &[r.p_client.member_id().clone()],
        )
        .await
        .unwrap();
    let ws = WorkspaceId(id);
    let it = r
        .p_client
        .workspace_request(&ws, "질문 있는 일")
        .await
        .unwrap();
    r.owner_client.claim(&it.id, &r.agent).await.unwrap();
    let q = PostMessage {
        from: r.agent.clone(),
        kind: MsgKind::Question,
        body: "어느 색인가요?".into(),
        needs_human: false,
        answered_by: None,
    };
    r.owner_client.post_message(&it.id, &q).await.unwrap();
    // Even the owner, whose agent sent the item, answers on the workspace screen.
    let e = r
        .owner
        .reply_as_human(&r.room, &it.id, "파란색")
        .await
        .unwrap_err();
    assert_eq!(e.message, "공동 작업 공간 화면에서 답해 주세요.");
    // There it works, from any participant.
    let open =
        r.p.workspace_detail(&r.room, &ws)
            .await
            .unwrap()
            .view
            .open_question_id
            .unwrap();
    r.p.workspace_post(&r.room, &ws, "파란색", Some(&MessageId(open)))
        .await
        .unwrap();
    let v = r.owner.workspace_detail(&r.room, &ws).await.unwrap().view;
    assert_eq!(v.open_question_id, None);
    assert_eq!(
        v.conversation
            .last()
            .map(|m| (m.kind.as_str(), m.author_name.as_str())),
        Some(("answer", "민수"))
    );
    r.owner.hosted.shutdown_all().await;
}

#[tokio::test]
async fn workspace_patch_reads_text() {
    let r = room().await;
    let art = r
        .owner_client
        .upload_artifact(
            None,
            "changes.patch",
            "diff --git a/x b/x\n+가나다\n".as_bytes().to_vec(),
        )
        .await
        .unwrap();
    let p = r.p.workspace_patch(&r.room, art.as_str()).await.unwrap();
    assert_eq!(
        (p.text.as_str(), p.truncated),
        ("diff --git a/x b/x\n+가나다\n", false)
    );
    assert!(r.p.workspace_patch(&r.room, "../x").await.is_err());
    // Never saved in the download folder.
    assert!(!r.p.download_dir.exists());
    r.owner.hosted.shutdown_all().await;
}

/// The current item paused at the thread cap: the view says so, the owner (only) gets a notice
/// once, and the owner's `workspace_resume` lets it go on.
#[test]
fn paused_item_view_and_owner_notice() {
    let mut snap = snapshot();
    snap.paused = true;
    let mut notice = msg("s9", WsMsgKind::System, None, false);
    notice.item_id = Some(TaskId("i2".into()));
    snap.conversation = vec![notice];
    assert!(workspace_view(&snap).paused);
    let owner = snap.owner.member_id.clone();
    let mut prev = snap.clone();
    prev.paused = false;
    prev.conversation.clear();
    let n = workspace_notices(Some(&prev), &snap, &owner);
    assert_eq!(n.iter().filter(|n| n.kind == "workspace_paused").count(), 1, "{n:?}");
    assert!(workspace_notices(Some(&prev), &snap, &MemberId("p".into())).iter().all(|n| n.kind != "workspace_paused"));
    assert!(workspace_notices(Some(&snap), &snap, &owner).iter().all(|n| n.kind != "workspace_paused"));
}

#[tokio::test]
async fn owner_resumes_a_paused_item() {
    let r = room().await;
    let id = r.owner.create_workspace(&r.room, &r.agent, "web", "결제", &[r.p_client.member_id().clone()]).await.unwrap();
    let ws = WorkspaceId(id);
    let it = r.p_client.workspace_request(&ws, "질문 많은 일").await.unwrap();
    r.owner_client.claim(&it.id, &r.agent).await.unwrap();
    // Questions and answers until the thread reaches its cap.
    for i in 0..40 {
        let v = r.p.workspace_detail(&r.room, &ws).await.unwrap().view;
        if v.paused {
            break;
        }
        assert!(i < 39, "never paused");
        if let Some(q) = v.open_question_id {
            r.p.workspace_post(&r.room, &ws, "네", Some(&MessageId(q))).await.unwrap();
        } else {
            let q = PostMessage { from: r.agent.clone(), kind: MsgKind::Question, body: format!("질문 {i}"), needs_human: false, answered_by: None };
            r.owner_client.post_message(&it.id, &q).await.unwrap();
        }
    }
    let e = r.p.workspace_resume(&r.room, &ws).await.unwrap_err();
    assert_eq!(e.message, "공동 작업 공간 주인만 할 수 있습니다.");
    r.owner.workspace_resume(&r.room, &ws).await.unwrap();
    assert!(!r.p.workspace_detail(&r.room, &ws).await.unwrap().view.paused);
}
