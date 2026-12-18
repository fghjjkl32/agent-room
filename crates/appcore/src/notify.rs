//! When to show a notification (spec addendum §6, R13) and the bridge that feeds room events to
//! it and to the screens (§4).

use crate::rooms::{mine, saved_rooms};
use crate::{first_line, App};
use futures_util::StreamExt;
use member::{EventItem, EventOptions, RoomClient};
use proto::{AgentId, Event, ItemState, MemberId, RoomId, TaskId, TaskState, TaskView, WorkspaceId, WorkspaceItem, WorkspaceSnapshot};
use runner::HumanNeeded;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::AbortHandle;

/// Something that happened, from one of the app's sources.
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// From the event bus of a room this PC hosts.
    HostEvent { room: RoomId, room_name: String, event: Event },
    /// From this PC's member connection to a room.
    MemberEvent { room: RoomId, event: Event },
    /// `serve` handed a question to a person.
    HumanNeeded { task: TaskId },
}

/// What the decision needs to know besides the event.
#[derive(Debug, Clone, Default)]
pub struct NotifyCtx {
    /// This PC's own memberships (its join of its own rooms must not ask for approval).
    pub self_member_ids: HashSet<MemberId>,
    /// This PC's agents.
    pub my_agents: HashSet<AgentId>,
    /// The tasks the event is about.
    pub tasks: HashMap<TaskId, TaskView>,
}

/// One notification to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    /// `member_pending`, `human_needed`, `task_done`, `task_failed`, `thread_paused`,
    /// `workspace_question`, `workspace_done` or `workspace_finished`.
    pub kind: &'static str,
    pub title: String,
    pub body: String,
    pub room: Option<RoomId>,
    pub task: Option<TaskId>,
    /// The shared workspace the notice is about (its screen is where to go).
    pub workspace: Option<WorkspaceId>,
}

/// Screen refresh hints (`rooms-changed`, `member-pending`, `thread-updated`).
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    RoomsChanged,
    MemberPending { room: RoomId, member_id: MemberId, name: String },
    ThreadUpdated { room: RoomId, task: TaskId },
    /// A shared workspace's snapshot reached `seq` (the shell's `workspace-updated`).
    WorkspaceUpdated { room: RoomId, workspace: WorkspaceId, seq: u64 },
}

/// The task's first line, cut at 40 characters.
pub fn short_title(body: &str) -> String {
    let line = first_line(body);
    if line.chars().count() > 40 {
        format!("{}…", line.chars().take(40).collect::<String>())
    } else {
        line.to_string()
    }
}

/// How many shown notices [`Decider`] remembers; the oldest are forgotten first.
pub const SEEN_CAP: usize = 4096;

type SeenKey = (&'static str, String);

/// Decides notifications; each (kind, task or member) is shown once (among the last
/// [`SEEN_CAP`] shown).
#[derive(Debug, Default)]
pub struct Decider {
    seen: HashSet<SeenKey>,
    order: VecDeque<SeenKey>,
    /// Rooms whose current tasks were read once (see [`Decider::catch_up`]).
    caught_up: HashSet<RoomId>,
}

impl Decider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decide(&mut self, ev: &AppEvent, ctx: &NotifyCtx) -> Option<Notice> {
        let n = decide(ev, ctx)?;
        let key = match (&n.task, ev) {
            (Some(t), _) => t.to_string(),
            (None, AppEvent::HostEvent { room, event: Event::MemberPending { member_id, .. }, .. }) => format!("{room}/{member_id}"),
            (None, _) => n.body.clone(),
        };
        self.remember((n.kind, key)).then_some(n)
    }

    fn remember(&mut self, key: SeenKey) -> bool {
        if !self.seen.insert(key.clone()) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > SEEN_CAP {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }

    /// Notices for events rebuilt from a room's current tasks (after the event connection was
    /// down, or when a new bridge starts after `serve` restarted), so nothing that happened
    /// meanwhile is lost; already shown notices are not repeated.
    ///
    /// The first catch-up of a room in this app run only records what is already there and
    /// returns nothing: tasks that finished before the app started are history, not news. As the
    /// decider lives as long as the app, later catch-ups (reconnects, restarted bridges) report
    /// everything new since then. Changes while the app itself was closed are not notified.
    pub fn catch_up(&mut self, room: &RoomId, events: &[AppEvent], ctx: &NotifyCtx) -> Vec<Notice> {
        let first = self.caught_up.insert(room.clone());
        let shown: Vec<Notice> = events.iter().filter_map(|ev| self.decide(ev, ctx)).collect();
        if first {
            Vec::new()
        } else {
            shown
        }
    }
}

/// Events that would have announced the current state of `tasks` (finished, failed, paused at
/// the message cap), plus `waiting`: the AI answers flagged `needs_human` that still wait for a
/// person.
///
/// `workspaces` (id, seq) are the shared workspaces this member takes part in: each gets one
/// `WorkspaceChanged`, so its screen reloads and its notices are worked out again.
pub fn replay_events(room: &RoomId, tasks: &[TaskView], waiting: Vec<proto::Message>, workspaces: &[(WorkspaceId, u64)]) -> Vec<AppEvent> {
    // Workspace items are announced from the workspace snapshot instead.
    let state = tasks.iter().filter(|t| t.workspace_id.is_none()).filter_map(|t| {
        let event = match t.state {
            TaskState::Done | TaskState::Failed => Event::TaskStateChanged { task_id: t.id.clone(), state: t.state },
            TaskState::Paused => Event::ThreadPaused { task_id: t.id.clone() },
            TaskState::Queued | TaskState::Claimed => return None,
        };
        Some(AppEvent::MemberEvent { room: room.clone(), event })
    });
    let human = waiting.into_iter().map(|m| AppEvent::MemberEvent { room: room.clone(), event: Event::NewMessage(m) });
    let ws = workspaces.iter().map(|(id, seq)| AppEvent::MemberEvent { room: room.clone(), event: Event::WorkspaceChanged { workspace_id: id.clone(), seq: *seq } });
    state.chain(human).chain(ws).collect()
}

fn task_notice(kind: &'static str, title: &str, body: String, room: Option<&RoomId>, task: &TaskId) -> Option<Notice> {
    Some(Notice { kind, title: title.into(), body, room: room.cloned(), task: Some(task.clone()), workspace: None })
}

fn decide(ev: &AppEvent, ctx: &NotifyCtx) -> Option<Notice> {
    // Workspace items are announced from the workspace snapshot (see [`workspace_notices`]).
    let sent_by_me = |t: &TaskView| t.workspace_id.is_none() && ctx.my_agents.contains(&t.from_agent);
    let involves_me = |t: &TaskView| sent_by_me(t) || t.workspace_id.is_none() && t.claimed_by.as_ref().is_some_and(|c| ctx.my_agents.contains(c));
    let human = |t: &TaskView, room: Option<&RoomId>| {
        task_notice("human_needed", "사람 확인 필요", format!("'{}' 작업에 AI 가 확실히 답하지 못한 질문이 있습니다.", short_title(&t.body)), room, &t.id)
    };
    let (room, event) = match ev {
        AppEvent::HumanNeeded { task } => return human(ctx.tasks.get(task)?, None),
        AppEvent::HostEvent { room, room_name, event: Event::MemberPending { member_id, name } } => {
            if ctx.self_member_ids.contains(member_id) {
                return None;
            }
            return Some(Notice {
                kind: "member_pending",
                title: "참여 요청".into(),
                body: format!("{name} 님이 '{room_name}' 방에 참여하려고 합니다."),
                room: Some(room.clone()),
                task: None,
                workspace: None,
            });
        }
        AppEvent::HostEvent { room, event, .. } | AppEvent::MemberEvent { room, event } => (room, event),
    };
    match event {
        Event::NewMessage(m) if m.needs_human => {
            let t = ctx.tasks.get(&m.task_id).filter(|t| sent_by_me(t))?;
            human(t, Some(room))
        }
        Event::TaskStateChanged { task_id, state: TaskState::Done } => {
            let t = ctx.tasks.get(task_id).filter(|t| sent_by_me(t))?;
            task_notice("task_done", "작업 완료", format!("'{}' 작업이 끝났습니다.", short_title(&t.body)), Some(room), task_id)
        }
        Event::TaskStateChanged { task_id, state: TaskState::Failed } => {
            let t = ctx.tasks.get(task_id).filter(|t| sent_by_me(t))?;
            task_notice("task_failed", "작업 실패", format!("'{}' 작업이 실패했습니다.", short_title(&t.body)), Some(room), task_id)
        }
        Event::ThreadPaused { task_id } => {
            let t = ctx.tasks.get(task_id).filter(|t| involves_me(t))?;
            task_notice("thread_paused", "대화 상한", format!("'{}' 대화가 상한에 닿아 멈췄습니다.", short_title(&t.body)), Some(room), task_id)
        }
        _ => None,
    }
}

fn ws_notice(kind: &'static str, title: &str, body: String, snap: &WorkspaceSnapshot) -> Notice {
    Notice { kind, title: title.into(), body, room: Some(snap.room_id.clone()), task: None, workspace: Some(snap.id.clone()) }
}

fn all_items(s: &WorkspaceSnapshot) -> impl Iterator<Item = &WorkspaceItem> {
    s.current.iter().chain(&s.queue).chain(&s.history)
}

fn is_terminal(s: ItemState) -> bool {
    !matches!(s, ItemState::Queued | ItemState::Running)
}

/// [`workspace_notices`] with the key each notice is shown once under.
fn workspace_notices_keyed(prev: Option<&WorkspaceSnapshot>, next: &WorkspaceSnapshot, me: &MemberId) -> Vec<(String, Notice)> {
    let mut out = Vec::new();
    let ws = &next.id;
    let title = short_title(&next.title);
    // A new AI question: anyone in the workspace may answer it. Also on the first look at a
    // workspace, as a question still waits for someone.
    let asked_before = |id: &proto::MessageId| prev.is_some_and(|p| p.conversation.iter().any(|m| &m.id == id));
    for q in next.conversation.iter().filter(|m| crate::workspaces::is_open_question(next, m) && !asked_before(&m.id)) {
        out.push((format!("{ws}/{}", q.id), ws_notice("workspace_question", "AI 질문", format!("'{title}' 공동 작업 공간에서 AI 가 답을 기다립니다."), next)));
    }
    // The current item stopped at the thread cap: only the owner can let it go on.
    if let (true, Some(cur)) = (next.paused && &next.owner.member_id == me, &next.current) {
        if !prev.is_some_and(|p| p.paused && p.current.as_ref().map(|c| &c.id) == Some(&cur.id)) {
            let at = next.conversation.iter().rev().find(|m| m.kind == proto::WsMsgKind::System && m.item_id.as_ref() == Some(&cur.id)).map(|m| m.id.to_string()).unwrap_or_default();
            out.push((format!("{ws}/{}/paused/{at}", cur.id), ws_notice("workspace_paused", "작업 멈춤", format!("'{title}' 공동 작업 공간의 작업이 대화 상한에 닿아 멈췄습니다. 이어 가기를 눌러 주세요."), next)));
        }
    }
    // My request ended, and the previous snapshot still had it open (or had not seen it yet).
    if let Some(prev) = prev {
        for item in all_items(next).filter(|i| &i.requested_by == me && is_terminal(i.state)) {
            if all_items(prev).any(|p| p.id == item.id && is_terminal(p.state)) {
                continue;
            }
            let (head, tail) = match item.state {
                ItemState::Done => ("요청 완료", "끝났습니다"),
                ItemState::Failed => ("요청 실패", "실패했습니다"),
                ItemState::Cancelled => ("요청 취소", "취소되었습니다"),
                _ => ("요청 중단", "중단되었습니다"),
            };
            out.push((format!("{ws}/{}", item.id), ws_notice("workspace_done", head, format!("'{}' 요청이 {tail}.", short_title(&item.body)), next)));
        }
        if prev.pr_url.is_none() && next.pr_url.is_some() {
            out.push((ws.to_string(), ws_notice("workspace_finished", "PR 생성", format!("'{title}' 공동 작업 공간의 PR 을 만들었습니다."), next)));
        }
    }
    out
}

/// The notices a workspace's new snapshot gives `me`, compared with the previous one kept
/// (`None` on the first look: only open questions, nothing that ended before).
pub fn workspace_notices(prev: Option<&WorkspaceSnapshot>, next: &WorkspaceSnapshot, me: &MemberId) -> Vec<Notice> {
    workspace_notices_keyed(prev, next, me).into_iter().map(|(_, n)| n).collect()
}

/// The last snapshot seen per (room, workspace), shared by successive bridges.
pub(crate) type WsLast = Arc<Mutex<HashMap<(RoomId, WorkspaceId), WorkspaceSnapshot>>>;

/// The task an event is about, if any.
fn event_task(e: &Event) -> Option<&TaskId> {
    match e {
        Event::NewMessage(m) => Some(&m.task_id),
        Event::TaskAvailable { task_id } | Event::TaskStateChanged { task_id, .. } | Event::ThreadPaused { task_id } => Some(task_id),
        Event::MemberPending { .. } | Event::ScopeChanged | Event::WorkspaceChanged { .. } => None,
    }
}

/// Most recent tasks per room read when catching up.
const CATCH_UP_SCAN: u32 = 100;
/// Most message lists fetched at once when catching up.
const CATCH_UP_FETCHES: usize = 8;

/// How long a join request may stay pending before it is shown: the app's own join of a room it
/// hosts is approved at once and must not show up as a request.
const PENDING_SETTLE: Duration = Duration::from_millis(700);

pub type NoticeSink = Arc<dyn Fn(Notice) + Send + Sync>;
pub type UiSink = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// The running listeners. Dropping it stops them; spawn a new one after `serve` restarts so
/// rooms joined meanwhile are listened to.
pub struct Bridge {
    tasks: Vec<AbortHandle>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// What every listener shares.
#[derive(Clone)]
struct Shared {
    decider: Arc<Mutex<Decider>>,
    self_members: HashSet<MemberId>,
    clients: Vec<RoomClient>,
    ws_last: WsLast,
    on_notice: NoticeSink,
    on_ui: UiSink,
}

impl Shared {
    fn emit(&self, ev: &AppEvent, ctx: &NotifyCtx) {
        let n = self.decider.lock().unwrap().decide(ev, ctx);
        if let Some(n) = n {
            (self.on_notice)(n);
        }
    }

    /// Looks the task up in `client`'s room and decides with this member's agents.
    async fn task_ctx(&self, client: &RoomClient, task: &TaskId) -> Option<NotifyCtx> {
        let (t, agents) = tokio::join!(client.task(task), client.agents());
        let (t, agents) = (t.ok()?, agents.ok()?);
        Some(NotifyCtx { self_member_ids: self.self_members.clone(), my_agents: mine(&agents, client.member_id()), tasks: HashMap::from([(t.id.clone(), t)]) })
    }

    /// A workspace changed: tell the screens, then compare its snapshot with the last one kept.
    async fn workspace_changed(&self, client: &RoomClient, ws: WorkspaceId, seq: u64) {
        let room = client.room_id().clone();
        (self.on_ui)(UiEvent::WorkspaceUpdated { room: room.clone(), workspace: ws.clone(), seq });
        let key = (room, ws.clone());
        let next = match client.workspace(&ws).await {
            Ok(s) => s,
            Err(e) => {
                // No longer a participant (removed, left): forget it.
                if e.code() == Some("unknown_workspace") {
                    self.ws_last.lock().unwrap().remove(&key);
                }
                return;
            }
        };
        let notices = {
            let mut last = self.ws_last.lock().unwrap();
            let prev = last.get(&key);
            if prev.is_some_and(|p| p.seq > next.seq) {
                return;
            }
            let found = workspace_notices_keyed(prev, &next, client.member_id());
            last.insert(key, next);
            found
        };
        for (k, n) in notices {
            let shown = self.decider.lock().unwrap().remember((n.kind, k));
            if shown {
                (self.on_notice)(n);
            }
        }
    }

    async fn member_event(&self, client: &RoomClient, event: Event) {
        let room = client.room_id().clone();
        if let Event::WorkspaceChanged { workspace_id, seq } = event {
            return self.workspace_changed(client, workspace_id, seq).await;
        }
        let Some(task) = event_task(&event).cloned() else {
            if event == Event::ScopeChanged {
                (self.on_ui)(UiEvent::RoomsChanged);
            }
            return;
        };
        (self.on_ui)(UiEvent::ThreadUpdated { room: room.clone(), task: task.clone() });
        let ev = AppEvent::MemberEvent { room, event };
        if !might_notify(&ev) {
            return;
        }
        if let Some(ctx) = self.task_ctx(client, &task).await {
            self.emit(&ev, &ctx);
        }
    }

    /// Re-reads the room's recent tasks and notifies what the event connection missed (see
    /// [`Decider::catch_up`]).
    async fn catch_up(&self, client: &RoomClient) {
        let (tasks, agents, workspaces) = tokio::join!(client.list_tasks(None, Some(CATCH_UP_SCAN)), client.agents(), client.workspaces());
        let (Ok(tasks), Ok(agents)) = (tasks, agents) else { return };
        // A host from before shared workspaces answers 404: no workspaces.
        let workspaces: Vec<(WorkspaceId, u64)> = workspaces.unwrap_or_default().into_iter().map(|w| (w.id, w.seq)).collect();
        let my_agents = mine(&agents, client.member_id());
        // A question my open task's sender could not answer for sure.
        let open_sent: Vec<TaskId> =
            tasks.iter().filter(|t| my_agents.contains(&t.from_agent) && matches!(t.state, TaskState::Queued | TaskState::Claimed | TaskState::Paused)).map(|t| t.id.clone()).collect();
        let waiting: Vec<proto::Message> = futures_util::stream::iter(open_sent.into_iter().map(|id| {
            let client = client.clone();
            async move {
                let messages = client.messages(&id, None).await.ok()?;
                crate::queries::waiting_question(&messages)?;
                messages.into_iter().rfind(|m| m.kind == proto::MsgKind::Answer && m.needs_human)
            }
        }))
        .buffer_unordered(CATCH_UP_FETCHES)
        .filter_map(std::future::ready)
        .collect()
        .await;
        let room = client.room_id().clone();
        let events = replay_events(&room, &tasks, waiting, &workspaces);
        let ctx = NotifyCtx { self_member_ids: self.self_members.clone(), my_agents, tasks: tasks.into_iter().map(|t| (t.id.clone(), t)).collect() };
        let notices = self.decider.lock().unwrap().catch_up(&room, &events, &ctx);
        for n in notices {
            (self.on_notice)(n);
        }
        for ev in events {
            if let AppEvent::MemberEvent { event: Event::WorkspaceChanged { workspace_id, seq }, .. } = ev {
                self.workspace_changed(client, workspace_id, seq).await;
            }
        }
    }

    async fn human_needed(&self, task: TaskId) {
        for c in &self.clients {
            if let Some(ctx) = self.task_ctx(c, &task).await {
                self.emit(&AppEvent::HumanNeeded { task }, &ctx);
                return;
            }
        }
    }

    /// A join request in a hosted room, shown once it is still pending after a moment.
    async fn member_pending(&self, room: RoomId, room_name: String, member_id: MemberId, name: String, still_pending: &(dyn Fn() -> Vec<MemberId> + Send + Sync)) {
        tokio::time::sleep(PENDING_SETTLE).await;
        if !still_pending().contains(&member_id) {
            return;
        }
        (self.on_ui)(UiEvent::RoomsChanged);
        (self.on_ui)(UiEvent::MemberPending { room: room.clone(), member_id: member_id.clone(), name: name.clone() });
        let ctx = NotifyCtx { self_member_ids: self.self_members.clone(), ..NotifyCtx::default() };
        self.emit(&AppEvent::HostEvent { room, room_name, event: Event::MemberPending { member_id, name } }, &ctx);
    }
}

/// Events whose notice depends on the task (fetched only for these).
fn might_notify(ev: &AppEvent) -> bool {
    match ev {
        AppEvent::MemberEvent { event, .. } | AppEvent::HostEvent { event, .. } => matches!(
            event,
            Event::NewMessage(proto::Message { needs_human: true, .. }) | Event::TaskStateChanged { state: TaskState::Done | TaskState::Failed, .. } | Event::ThreadPaused { .. }
        ),
        AppEvent::HumanNeeded { .. } => true,
    }
}

impl App {
    /// Starts listening: the event bus of every hosted room (join requests, with a catch-up when
    /// events were dropped), one member event connection per joined room (task notices and
    /// screen refreshes) and `serve`'s human-needed signal. Call again after `serve` restarts.
    pub async fn spawn_bridge(&self, on_notice: NoticeSink, on_ui: UiSink) -> Bridge {
        let saved = saved_rooms(self);
        let mut clients = Vec::new();
        for s in &saved {
            if let Ok(c) = self.client(&s.room_id).await {
                clients.push(c);
            }
        }
        let shared = Shared {
            decider: self.decider.clone(),
            self_members: load_self_members(self),
            clients: clients.clone(),
            ws_last: self.ws_last.clone(),
            on_notice,
            on_ui,
        };
        let mut tasks = Vec::new();

        for room in self.hosted.room_ids() {
            let Ok((mut sub, room_name, lister)) = self.hosted.with(&room, |h| (h.subscribe(), h.room_name().to_string(), h.pending_lister())) else { continue };
            let shared = shared.clone();
            let lister = Arc::new(move || lister().unwrap_or_default());
            tasks.push(
                tokio::spawn(async move {
                    let still: Arc<dyn Fn() -> Vec<MemberId> + Send + Sync> = {
                        let l = lister.clone();
                        Arc::new(move || l().into_iter().map(|(id, _)| id).collect())
                    };
                    loop {
                        let pending: Vec<(MemberId, String)> = match sub.recv().await {
                            Ok(Event::MemberPending { member_id, name }) => vec![(member_id, name)],
                            Ok(_) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => lister(),
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        };
                        for (member_id, name) in pending {
                            let (shared, room, room_name, still) = (shared.clone(), room.clone(), room_name.clone(), still.clone());
                            tokio::spawn(async move { shared.member_pending(room, room_name, member_id, name, &*still).await });
                        }
                    }
                })
                .abort_handle(),
            );
        }

        for client in clients {
            let shared = shared.clone();
            tasks.push(
                tokio::spawn(async move {
                    // Subscribe first, then read what is already there, so nothing falls in between.
                    let mut feed = Box::pin(client.event_feed(EventOptions::default()));
                    shared.catch_up(&client).await;
                    while let Some(item) = feed.next().await {
                        match item {
                            EventItem::Event(e) => shared.member_event(&client, e).await,
                            EventItem::Resync => {
                                (shared.on_ui)(UiEvent::RoomsChanged);
                                shared.catch_up(&client).await;
                            }
                            EventItem::Fatal(_) => {
                                (shared.on_ui)(UiEvent::RoomsChanged);
                                return;
                            }
                        }
                    }
                })
                .abort_handle(),
            );
        }

        let rx = self.human_needed.clone();
        tasks.push(
            tokio::spawn(async move {
                let Some(rx) = rx else { return };
                let mut rx = rx.lock().await;
                while let Some(HumanNeeded { task_id }) = rx.recv().await {
                    shared.human_needed(task_id).await;
                }
            })
            .abort_handle(),
        );
        Bridge { tasks }
    }
}

fn load_self_members(app: &App) -> HashSet<MemberId> {
    saved_rooms(app).into_iter().map(|r| r.member_id).collect()
}

/// The receiving end of `ServeOptions::human_needed`, shared by successive bridges.
pub(crate) type HumanRx = Arc<tokio::sync::Mutex<UnboundedReceiver<HumanNeeded>>>;

#[cfg(test)]
mod tests {
    use super::*;
    use proto::{Autonomy, Message, MessageId, MsgKind, Target};

    fn task(id: &str, from: &str, claimed: Option<&str>, body: &str) -> TaskView {
        TaskView {
            id: TaskId(id.into()),
            room_id: RoomId("r".into()),
            from_agent: AgentId(from.into()),
            target: Target::Capability("x".into()),
            kind: "code".into(),
            body: body.into(),
            autonomy: Autonomy::A,
            attachments: vec![],
            state: TaskState::Claimed,
            claimed_by: claimed.map(|c| AgentId(c.into())),
            result: None,
            created_at: 1,
            workspace_id: None,
        }
    }

    fn ctx(tasks: Vec<TaskView>) -> NotifyCtx {
        NotifyCtx {
            self_member_ids: HashSet::from([MemberId("me".into())]),
            my_agents: HashSet::from([AgentId("mine".into())]),
            tasks: tasks.into_iter().map(|t| (t.id.clone(), t)).collect(),
        }
    }

    fn member(event: Event) -> AppEvent {
        AppEvent::MemberEvent { room: RoomId("r".into()), event }
    }

    fn state(id: &str, s: TaskState) -> AppEvent {
        member(Event::TaskStateChanged { task_id: TaskId(id.into()), state: s })
    }

    fn pending(id: &str, name: &str) -> AppEvent {
        AppEvent::HostEvent { room: RoomId("r".into()), room_name: "팀".into(), event: Event::MemberPending { member_id: MemberId(id.into()), name: name.into() } }
    }

    fn needs_human(task: &str) -> AppEvent {
        member(Event::NewMessage(Message {
            id: MessageId::new(),
            task_id: TaskId(task.into()),
            from: AgentId("mine".into()),
            kind: MsgKind::Answer,
            body: "모르겠습니다".into(),
            needs_human: true,
            answered_by: Some(proto::AnsweredBy::Ai),
            at: 2,
        }))
    }

    #[test]
    fn member_pending_notifies_host_except_self_join() {
        let mut d = Decider::new();
        let n = d.decide(&pending("other", "민수"), &ctx(vec![])).unwrap();
        assert_eq!((n.kind, n.title.as_str(), n.body.as_str()), ("member_pending", "참여 요청", "민수 님이 '팀' 방에 참여하려고 합니다."));
        assert_eq!(n.room, Some(RoomId("r".into())));
        assert_eq!(d.decide(&pending("me", "나"), &ctx(vec![])), None);
        // Members hear about join requests too, but only the host is asked.
        let as_member = member(Event::MemberPending { member_id: MemberId("x".into()), name: "누구".into() });
        assert_eq!(d.decide(&as_member, &ctx(vec![])), None);
    }

    #[test]
    fn done_and_failed_only_for_my_sent_tasks() {
        let long = "가".repeat(45);
        let tasks = vec![task("t1", "mine", Some("other"), "로그인 고치기\n자세히"), task("t2", "other", Some("mine"), "받은 일"), task("t3", "mine", None, &long)];
        let mut d = Decider::new();
        let done = d.decide(&state("t1", TaskState::Done), &ctx(tasks.clone())).unwrap();
        assert_eq!((done.kind, done.title.as_str(), done.body.as_str()), ("task_done", "작업 완료", "'로그인 고치기' 작업이 끝났습니다."));
        assert_eq!(d.decide(&state("t2", TaskState::Done), &ctx(tasks.clone())), None);
        let failed = d.decide(&state("t3", TaskState::Failed), &ctx(tasks.clone())).unwrap();
        assert_eq!((failed.kind, failed.title.as_str()), ("task_failed", "작업 실패"));
        assert_eq!(failed.body, format!("'{}…' 작업이 실패했습니다.", "가".repeat(40)));
        assert_eq!(d.decide(&state("t1", TaskState::Claimed), &ctx(tasks)), None);
    }

    #[test]
    fn thread_paused_for_sent_or_claimed() {
        let tasks = vec![task("s", "mine", None, "보냄"), task("c", "other", Some("mine"), "받음"), task("n", "other", Some("other2"), "남의 일")];
        let mut d = Decider::new();
        let paused = |id: &str| member(Event::ThreadPaused { task_id: TaskId(id.into()) });
        let n = d.decide(&paused("s"), &ctx(tasks.clone())).unwrap();
        assert_eq!((n.title.as_str(), n.body.as_str()), ("대화 상한", "'보냄' 대화가 상한에 닿아 멈췄습니다."));
        assert!(d.decide(&paused("c"), &ctx(tasks.clone())).is_some());
        assert_eq!(d.decide(&paused("n"), &ctx(tasks)), None);
    }

    #[test]
    fn needs_human_message_notifies_once() {
        let tasks = vec![task("t1", "mine", Some("other"), "배포 준비")];
        let mut d = Decider::new();
        let n = d.decide(&needs_human("t1"), &ctx(tasks.clone())).unwrap();
        assert_eq!((n.kind, n.title.as_str(), n.body.as_str()), ("human_needed", "사람 확인 필요", "'배포 준비' 작업에 AI 가 확실히 답하지 못한 질문이 있습니다."));
        // serve's signal for the same task is the same notice.
        assert_eq!(d.decide(&AppEvent::HumanNeeded { task: TaskId("t1".into()) }, &ctx(tasks.clone())), None);
        assert_eq!(d.decide(&needs_human("t1"), &ctx(tasks.clone())), None);
        // Not my task: nothing.
        let other = vec![task("t2", "other", Some("mine"), "남이 보낸 일")];
        assert_eq!(Decider::new().decide(&needs_human("t2"), &ctx(other)), None);
        // Unknown task: nothing to name it by.
        assert_eq!(Decider::new().decide(&AppEvent::HumanNeeded { task: TaskId("zz".into()) }, &ctx(tasks)), None);
    }

    #[test]
    fn dedupes_repeated_events() {
        let tasks = vec![task("t1", "mine", Some("other"), "일")];
        let mut d = Decider::new();
        let mut shown = 0;
        // A burst replayed (e.g. after a lagged channel and a resync).
        for _ in 0..5 {
            for ev in [state("t1", TaskState::Done), pending("p", "민수"), member(Event::ThreadPaused { task_id: TaskId("t1".into()) })] {
                shown += d.decide(&ev, &ctx(tasks.clone())).is_some() as u32;
            }
        }
        assert_eq!(shown, 3);
        // Another member's request is a different notice.
        assert!(d.decide(&pending("q", "영희"), &ctx(tasks)).is_some());
    }

    #[test]
    fn seen_set_is_bounded() {
        let mut d = Decider::new();
        let paused = |i: usize| member(Event::ThreadPaused { task_id: TaskId(format!("t{i}")) });
        let tasks: Vec<TaskView> = (0..=SEEN_CAP).map(|i| task(&format!("t{i}"), "mine", None, "일")).collect();
        let c = ctx(tasks);
        for i in 0..=SEEN_CAP {
            assert!(d.decide(&paused(i), &c).is_some());
        }
        assert_eq!((d.seen.len(), d.order.len()), (SEEN_CAP, SEEN_CAP));
        // The oldest was forgotten, the newest is still remembered.
        assert!(d.decide(&paused(SEEN_CAP), &c).is_none());
        assert!(d.decide(&paused(0), &c).is_some());
    }

    #[test]
    fn catch_up_skips_history_then_reports_missed() {
        let room = RoomId("r".into());
        let mut old = task("old", "mine", Some("other"), "예전 일");
        old.state = TaskState::Done;
        let mut d = Decider::new();
        // First read of the room: history, no notices.
        let first = vec![old.clone(), task("open", "mine", Some("other"), "진행 중")];
        assert!(d.catch_up(&room, &replay_events(&room, &first, vec![], &[]), &ctx(first.clone())).is_empty());
        // Later (a reconnect or a restarted bridge): only what changed meanwhile.
        let mut done = task("open", "mine", Some("other"), "진행 중");
        done.state = TaskState::Failed;
        let mut paused = task("p", "other", Some("mine"), "멈춘 일");
        paused.state = TaskState::Paused;
        let asked = task("q", "mine", Some("other"), "질문 있는 일");
        let answer = match needs_human("q") {
            AppEvent::MemberEvent { event: Event::NewMessage(m), .. } => m,
            _ => unreachable!(),
        };
        let now = vec![old, done, paused, asked];
        let shown = d.catch_up(&room, &replay_events(&room, &now, vec![answer.clone()], &[]), &ctx(now.clone()));
        let kinds: Vec<(&str, &str)> = shown.iter().map(|n| (n.kind, n.task.as_ref().unwrap().as_str())).collect();
        assert_eq!(kinds, vec![("task_failed", "open"), ("thread_paused", "p"), ("human_needed", "q")]);
        // Nothing twice.
        assert!(d.catch_up(&room, &replay_events(&room, &now, vec![answer], &[]), &ctx(now)).is_empty());
        // Another room's first read is history too.
        let mut other = task("x", "mine", None, "다른 방 일");
        other.state = TaskState::Done;
        let r2 = RoomId("r2".into());
        assert!(d.catch_up(&r2, &replay_events(&r2, &[other.clone()], vec![], &[]), &ctx(vec![other])).is_empty());
    }

    #[test]
    fn short_title_cuts_at_forty_chars() {
        assert_eq!(short_title("\n  짧은 제목  \n둘째 줄"), "짧은 제목");
        assert_eq!(short_title(&"a".repeat(40)), "a".repeat(40));
        assert_eq!(short_title(&"a".repeat(41)), format!("{}…", "a".repeat(40)));
    }
}
