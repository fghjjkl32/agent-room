# Agent Room Shared Workspace (공동 작업 공간) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Up to 4 room members (owner + 3 participants) share one worktree/branch on the owner's PC: requests queue FIFO, the owner's runner executes them one at a time in the sandbox, and every participant (app and MCP) sees byte-identical state per `seq`.

**Architecture:** The room host stores workspaces in SQLite (migration 006), reuses `tasks` rows (with `workspace_id`) for items, and serves one cached JSON snapshot per `(workspace, seq)`; every state write bumps `seq` in the same transaction and publishes `WorkspaceChanged`. The owner's `serve` runs items through a new `runner::workspace` module that reuses `execute` with a persistent worktree. Member client, MCP, appcore, Tauri shell and the Svelte app only read the snapshot and call the new endpoints.

**Tech Stack:** Rust 2021 workspace (axum, rusqlite, tokio, serde), Tauri v2 shell (`app/src-tauri`, own cargo), Svelte 5 + TS, vitest, svelte-check.

**Spec:** `docs/specs/2026-12-18-agent-room-shared-workspace.md` (binding; its §3 rulings are decided). Also binding: `docs/specs/2026-12-18-agent-room-design.md`, `docs/security.md`. Executors read the spec section named in each task before starting.

**Branch:** `feat/shared-workspace` (already checked out). Commit per task with pathspecs. Never push.

**Toolchain (every shell):**
```bash
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:/opt/homebrew/bin:$PATH"
```
**Full suite (every task ends green on all of it):**
```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cd app && npm test && npm run check            # vitest run; svelte-check + tsc --noEmit
cd app/src-tauri && cargo check                # only tasks 11–13 touch it; run there
```
macOS has no `timeout`; run long suites with `run_in_background`. No `#[ignore]`, `test.skip`, `.only`, `todo!()`, `unimplemented!()`, or `TODO` notes may be added.

## Global Constraints

Copied from the spec; reviewers check every task against this list.

**Names and paths**
- New id: `WorkspaceId` via `id_type!`; must pass `proto::is_safe_id`.
- Branch `agent-room/ws-<workspace_id>`; worktree `<AGENT_ROOM_HOME>/workspaces/<workspace_id>/wt`.
- Patch artifact name `changes-<workspace_id>-<task_id>.patch`, uploaded against the item task.
- Item commit: subject `agent-room: <request first line>`, body lists requester name and item id. Item autonomy always `A`; no push/PR while items run.
- Migration file `crates/host/migrations/006_workspaces.sql` (spec §4 schema **plus** Rulings R1, R2 columns).
- Event JSON `{"type":"workspace_changed","workspace_id":"…","seq":N}`; Tauri event `workspace-updated`; `UiEvent::WorkspaceUpdated { room, workspace, seq }`.
- JSON field names exactly as spec §5.1 structs (snake_case on the wire; appcore DTOs camelCase per §7.2).

**Endpoints (all behind `require_member`; non-participant → `404 unknown_workspace`)**
`POST /v1/workspaces`, `GET /v1/workspaces`, `GET /v1/workspaces/{id}`, `POST …/{id}/requests`, `POST …/{id}/requests/{task_id}/cancel`, `POST …/{id}/messages`, `POST …/{id}/stop`, `POST …/{id}/members`, `POST …/{id}/members/{member_id}/remove`, `POST …/{id}/leave`, `POST …/{id}/base`, `PUT …/{id}/changes`, `POST …/{id}/finish`, `POST …/{id}/finished`, `POST …/{id}/close`.

**Error codes** (status + code, exact): `403 not_your_agent`, `422 not_code_capability`, `404 unknown_capability`, `409 workspace_exists`, `422 too_many_members`, `404 unknown_member`, `400 bad_title` (R7), `409 workspace_not_open`, `409 queue_full`, `400 empty_message`, `413 message_too_large`, `403 not_your_item`, `409 not_queued`, `404 unknown_message`, `422 not_a_question`, `409 already_answered`, `423 thread_paused`, `403 owner_only`, `409 not_running`, `422 cannot_remove_owner`, `422 owner_cannot_leave`, `409 base_already_set`, `409 stale_report`, `409 item_running`, `409 not_finishing`, `403 not_workspace_agent`, `409 not_your_turn`, `404 unknown_task`, `404 unknown_artifact`, `404 unknown_workspace`, `409 stale_lease`.

**Limits**: body ≤ `MAX_BODY_BYTES` (64 KB, `crates/host/src/threads.rs`); title 1..=80 chars (trimmed, counted in `char`s); invite 0..=3, total members incl. owner ≤ 4; queue ≤ 20 per workspace and ≤ 5 queued per requester (R8); snapshot holds conversation last 300, worklog last 500, history last 50 (oldest first) with `conversation_truncated`/`worklog_truncated`; changes files ≤ 50 (+`files_omitted`), commits ≤ 20, diff ≤ 2 MB (`patch_truncated`), redacted; MCP `include_diff` ≤ 512 KB else `"diff_too_large": true`; `wait_for_workspace` `timeout_secs` ≤ 600, polls every 2 s; `workspace_patch` IPC ≤ 2 MB; workspace worklog flush every 2 s (normal tasks 5 s); heartbeat 30 s; `LEASE_MS` 120 s; prompt history = last 10 items.
- One open (state `open` or `finishing`) workspace per (agent, capability). A member may join many workspaces.
- Phase order (spec §4.2): closed → finished → finishing → waiting_answer → running → queued → idle.

**Fixed copy (Korean, exact)**
- Stop result `주인이 작업을 중단했습니다.`; cancel result `취소되었습니다.`; requeue notice `주인의 PC 연결이 끊겨 작업을 다시 기다립니다.`; appcore `reply_as_human` error `공동 작업 공간 화면에서 답해 주세요.`
- Screen: `아직 요청이 없습니다. 아래에 첫 요청을 적어 주세요.`, `주인의 PC 가 연결되면 시작합니다.`, `AI 가 답을 기다립니다`, `PR 을 만드는 중입니다.`, `주인이 공동 작업 공간을 닫았습니다.`, `코드 작업을 등록해야 만들 수 있습니다.`; badges `비어 있음`, `대기 없음`, `대기 중`, `작업 중`, `질문 대기`, `마무리 중`, `종료됨`.
- Author names: human → member name; AI question → `<agent name> (AI)`; host → `Agent Room`; departed requester → `나간 참여자` (R10).
- Host `system` messages (R9): cancel `요청이 취소되었습니다: <첫 줄>`; finish start `마무리를 시작해 남은 요청 <n>개를 취소했습니다.` (only when n>0); PR `PR 을 만들었습니다: <url>`; finish error `마무리하지 못했습니다: <error>`; paused `스레드 메시지 상한에 도달해 작업이 멈췄습니다. 방장이 이어 가기를 눌러야 합니다.`; invite `<이름> 님이 참여했습니다.`; leave `<이름> 님이 나갔습니다.`; remove `<이름> 님을 내보냈습니다.`; close `주인이 공동 작업 공간을 닫았습니다.`
- App UI: Korean, no emoji, text ≥ 14px, buttons noun form (existing app rules).

**Security (docs/security.md + spec §10)**: `sandbox.rs` unchanged; snapshot never carries absolute paths (only `repo`, `folder_name`); attachments always empty; all permission checks on the host; viewer-dependent values never in the snapshot.

## Review Focus

1. **A room member who is not a participant** probes `GET /v1/tasks`, `/v1/tasks/{id}`, `/messages`, `/worklog`, `/artifacts`, `/v1/artifacts/{id}`, and listens on `/v1/events` — must see nothing of the workspace (404s, no `new_message`/`task_state_changed`/`task_available`). Test: Task 4 `non_participant_sees_nothing`.
2. **Two participants answer the same AI question at the same moment** — exactly one wins, the other gets `409 already_answered`, the thread has one `answer`. Test: Task 3 `concurrent_answers_one_wins` (two `tokio::spawn`ed posts).
3. **Owner's PC/serve dies mid-item, or the host restarts mid-item** — item returns to the queue front, re-runs from `head`, its commit lands once. Test: Task 15 `owner_serve_restart_reruns_item_once`, `host_restart_mid_item_keeps_seq_and_reruns`.
4. **A slow `workspace_detail` response arrives after a newer one** (app) or a wake arrives with an older seq — the screen keeps the higher seq. Test: Task 13 `ignores_stale_seq_response`.
5. **A participant is removed (or leaves) while their item runs and others are queued** — running item finishes, their queued items become `cancelled`, their `GET` is 404, history still shows the item with requester `나간 참여자`. Test: Task 3 `remove_cancels_queued_keeps_running`, Task 10 `departed_requester_name`.

## Rulings

Decisions this plan adds where the spec is silent or defective.

- **R1** Ruling: add `started_at INTEGER` to `workspace_items`, set on claim, set NULL on requeue — spec `WorkspaceItem.started_at` has no storage (`tasks` has no claim time) — cost if wrong: one extra column.
- **R2** Ruling: add `commit_sha TEXT` to `workspace_items`; `PUT …/changes` sets it for `after_item` — spec `WorkspaceItem.commit` has no storage — cost: one column.
- **R3** Ruling: after `stop`, the task is `failed` so `require_claimer` would answer `409 not_claimed`; for a workspace item whose `end_reason = 'stopped'`, heartbeat/finish answer `409 stale_lease` (spec §12.1 wording). The runner already treats both as lease loss — cost if wrong: none observable to the runner.
- **R4** Ruling: presence lives in `api.rs::Presence` (not `lib.rs` as spec §4.1 says); seq bumps only on a member's 0→1 and 1→0 connection transitions, for each open workspace they participate in — avoids bumps on every extra socket — cost: none.
- **R5** Ruling: snapshot bytes are built once per seq right after the bumping transaction commits, while still holding the store lock, and stored in `ws_cache`; `GET` rebuilds only on miss (startup). `online` comes from `connections` passed in as `&HashSet<MemberId>` — keeps "same seq ⇒ same bytes" even though `online` is not in the DB — cost: a cache miss after restart reflects current presence (correct anyway).
- **R6** Ruling: item state mapping: `queued`→Queued; `claimed|paused`→Running; `done`→Done; `failed`+end_reason `cancelled|stopped`→Cancelled|Stopped, else Failed. Queue front = lowest `position` with `tasks.state='queued'`; "running" = any item `claimed|paused` — cost: none.
- **R7** Ruling: title outside 1..=80 chars → `400 bad_title`; owner-only endpoints not listing an error (`members`, `finish`, `close`) also answer `403 owner_only`; runner endpoints (`base`, `changes`, `finished`) require caller == `owner_member` else `403 owner_only`; a lending capability → `422 not_code_capability` — spec gave no codes — cost: client copy tweaks.
- **R8** Ruling: queue limits count only `queued` items (running excluded) — spec ambiguous — cost: one more item may be pending.
- **R9** Ruling: fixed Korean copy for host `system` messages (Global Constraints) — spec names events but not text — cost: copy edits.
- **R10** Ruling: snapshot `members` holds only present members (spec); names of departed requesters resolve to `나간 참여자` in appcore/runner prompt — no protocol change — cost: lost name for leavers.
- **R11** Ruling: `RunDir::Workspace { wt: Worktree, prompt: String, commit_message: String }` instead of spec's `Workspace(Worktree)` — `execute` builds the prompt and commits itself, so both must come in — cost: none.
- **R12** Ruling: `workspace_pr_body(snap, items, ai_setup: &[String])` gains the `ai_setup` list (computed from the worktree by `ai_setup_changes`); add `pr::find_open_pr(api, host, creds, branch) -> Result<Option<String>>` for spec §11 "PR already exists" — spec implies it but defines nothing — cost: one more mocked API route.
- **R13** Ruling: `scripts/fake-agent.sh` gains marker `TOUCH <name>` (one per prompt line: write file `<name>` containing the prompt's first line, no git commit) so three items produce three distinct files the runner commits; `build_workspace_prompt` keeps the `# Agent Room 요청` header so `QUESTION_FIRST`/`SLEEP` keep working — cost: none.
- **R14** Ruling: `scripts/app-shots.mjs` shots gain an optional `query` string (full query, e.g. `ws=running&viewer=owner`) next to `scenario`; mock reads `ws`/`viewer` from `location.search` — the script only knew `?scenario=` — cost: none.
- **R15** Ruling: workspace worklog interval = `min(ctx.worklog_interval, 2 s)` so tests can go faster — cost: none.
- **R16** Ruling: `WorkspaceView` additionally carries `id` (workspace id) for routing — cost: none.
- **R17** Ruling: e2e checkpoints fetch the four raw snapshots repeatedly (≤10 s) until all four report the same `seq` as the highest event seq each client saw, then assert byte equality — the worklog keeps bumping seq while the fake AI runs — cost: none.

---

## File Structure

```
crates/proto/src/lib.rs                         modify: WorkspaceId, TaskView.workspace_id, Event::WorkspaceChanged, §5.1 types
crates/host/migrations/006_workspaces.sql       create
crates/host/src/workspaces.rs                   create: store methods, snapshot(), seq bump, cache, audience helpers, handlers
crates/host/src/{store,lib,api,queue,threads,artifacts}.rs   modify
crates/host/tests/workspaces.rs                 create (+ tests/common/mod.rs helpers)
crates/member/src/client.rs, tests/client.rs    modify
crates/runner/src/workspace.rs                  create: run_workspace_item, finish_workspace, discard_workspace
crates/runner/src/{exec,worktree,changes,prompt,pr,answer,lib}.rs   modify
crates/runner/tests/workspace.rs                create; tests/{answer,sandbox,pr}.rs modify
scripts/fake-agent.sh                           modify: TOUCH marker
crates/cli/src/lib.rs                           modify: pick/try_run/on_event/startup sweep
crates/cli/tests/{workspace_e2e.rs (create), robust.rs}
crates/mcp/src/tools.rs, tests/tools.rs         modify
crates/appcore/src/{workspaces.rs (create), dto.rs, notify.rs, queries.rs, lib.rs}; tests/{workspaces.rs (create), bridge.rs}
app/src-tauri/src/{commands.rs, lib.rs}
app/src/lib/{types,ipc,mock,router}.ts; screens/{Workspace.svelte, RoomDetail.svelte, workspace.test.ts}; components/{WorkspaceQueue,WorkspaceChat,DiffView,WorkspaceMembers,CreateWorkspace}.svelte, ChangesView.svelte, Sidebar.svelte; App.svelte
scripts/app-shots.mjs
docs/security.md, docs/manual-checks.md, docs/specs/2026-12-18-agent-room-desktop-app.md (IPC table)
```

---

### Task 1: proto types and events
Model: sonnet
**Preflight P8:** also update every `TaskView { .. }` literal in other crates (host, member, runner, cli, mcp, appcore, tests) with `workspace_id: None` so the workspace compiles.

**Files:** Modify `crates/proto/src/lib.rs` (types + `#[cfg(test)] mod tests`).

**Interfaces — Produces** (all `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]`, enums `#[serde(rename_all = "snake_case")]` + `Copy, Hash`): exactly spec §5.1 — `WorkspaceId` (in `id_type!`), `TaskView.workspace_id: Option<WorkspaceId>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`, `Event::WorkspaceChanged { workspace_id: WorkspaceId, seq: u64 }`, `NewWorkspace`, `WorkspaceState`, `WorkspacePhase`, `WorkspaceRole`, `WorkspaceMember`, `ItemState`, `WorkspaceItem`, `WsMsgKind`, `WorkspaceMessage`, `WorkspaceFileChange`, `WorkspaceCommit`, `WorkspaceChanges`, `WorkspaceSnapshot`, `WorkspaceSummary`, `WorkspaceRequest`, `WorkspacePost` (`reply_to` `#[serde(default)]`), `WorkspaceStop`, `WorkspaceInvite`, `WorkspaceChangesReport`, `WorkspaceBase`, `WorkspaceFinished`. Field order as written in the spec (serialization order = struct order; the byte-identity guarantee depends on it never varying). Fix every existing `TaskView { .. }` literal in the workspace with `workspace_id: None`.

- [ ] **Step 1: Failing tests** in proto `mod tests`: `workspace_snapshot_roundtrips` (build a snapshot with every Option `Some`, one item each list → `from_slice(to_vec(x)) == x`); `workspace_changed_event_json` (`to_string(&Event::WorkspaceChanged{workspace_id: WorkspaceId("w1".into()), seq: 42})` == `{"type":"workspace_changed","workspace_id":"w1","seq":42}`); `old_task_view_without_workspace_id_parses` (literal old JSON → `workspace_id == None`, and re-serialized JSON has no `workspace_id` key); `phase_and_item_state_snake_case` (`WaitingAnswer` → `"waiting_answer"`); `workspace_post_reply_to_defaults` (`{"body":"x"}` → `reply_to None`).
- [ ] **Step 2:** `cargo test -p proto` → FAIL (unresolved names).
- [ ] **Step 3:** Implement; then `cargo build --workspace --all-targets` and add `workspace_id: None` wherever a `TaskView` literal breaks.
- [ ] **Step 4:** Full suite → PASS.
- [ ] **Step 5:** Commit `feat(proto): shared workspace types and workspace_changed event`.

### Task 2: host storage, snapshot builder, seq and cache
Model: opus
**Preflight P4:** `add_item` must create the item's `tasks` row inside its own transaction: split `Store::create_task` into a `create_task_tx(&rusqlite::Transaction, …)` used by both; make `MAX_BODY_BYTES` `pub(crate)`.

**Files:** Create `crates/host/migrations/006_workspaces.sql`, `crates/host/src/workspaces.rs` (storage + snapshot part); modify `crates/host/src/store.rs` (register `(6, include_str!(...))`), `crates/host/src/lib.rs` (`mod workspaces;`, `HostState.ws_cache`), `crates/host/src/queue.rs` (`TASK_COLS`/`task_from_row` read `workspace_id`; `create_task` gains `workspace: Option<&WorkspaceId>`).

**Interfaces — Consumes:** Task 1 types. **Produces** (all in `workspaces.rs`, `impl Store` unless noted; every mutating method runs in one transaction, calls `Store::audit` for create/invite/remove/stop/finish/close, and calls `bump_seq(&tx, id)`):
- Schema: spec §4 SQL + `workspace_items.started_at INTEGER`, `workspace_items.commit_sha TEXT` (R1, R2).
- `fn bump_seq(tx: &rusqlite::Transaction, id: &WorkspaceId) -> Result<u64>`
- `pub(crate) fn create_workspace(&mut self, room: &RoomId, owner: &MemberId, agent: &AgentId, capability: &str, repo: Option<&str>, folder_name: &str, title: &str, members: &[(MemberId, String)], now: i64) -> Result<WorkspaceId>` (seq starts at 1; branch `agent-room/ws-<id>`; owner row role `owner`; one `system` invite message per member)
- `pub(crate) fn workspace_row(&self, id) -> Result<Option<WorkspaceRow>>` with `WorkspaceRow { id, owner_member, agent_id, capability, state: WorkspaceState, seq: u64, head_commit: Option<String>, base_commit: Option<String> }`
- `pub(crate) fn is_participant(&self, id, member) -> Result<bool>`, `pub(crate) fn participants(&self, id) -> Result<Vec<MemberId>>`, `pub(crate) fn open_workspaces_of(&self, member) -> Result<Vec<WorkspaceId>>`, `pub(crate) fn open_workspace_for(&self, agent, capability) -> Result<Option<WorkspaceId>>`
- `pub(crate) fn task_workspace(&self, task: &TaskId) -> Result<Option<WorkspaceId>>`, `pub(crate) fn ws_front(&self, id) -> Result<Option<TaskId>>`, `pub(crate) fn ws_running(&self, id) -> Result<Option<TaskId>>` (R6)
- `pub(crate) fn add_item(&mut self, room, ws: &WorkspaceRow, by: &MemberId, body: &str, now) -> Result<WorkspaceItem>` (calls `create_task` logic inside the same tx: `from_agent`/`target` = `Target::Agent(owner agent)`, `kind` = capability, autonomy A, attachments `[]`, `workspace_id` set; inserts `workspace_items` + `request` message)
- `pub(crate) fn append_ws_message(tx, ws, by: Option<&MemberId>, kind: WsMsgKind, item: Option<&TaskId>, reply_to: Option<&MessageId>, thread_msg: Option<&MessageId>, body: &str, now) -> Result<WorkspaceMessage>` (free fn taking `&Transaction`)
- `pub(crate) fn snapshot(store: &Store, id: &WorkspaceId, online: &HashSet<MemberId>) -> Result<Option<WorkspaceSnapshot>>` — pure, DB-only besides `online`; lists by `position` ascending; limits/truncation flags per Global Constraints; `phase` per spec §4.2; `worklog` from `current` else last finished item; `agent_name` from `agents`; member `name` from `members`.
- `pub(crate) fn snapshot_bytes(state: &HostState, id: &WorkspaceId) -> Result<Option<Arc<Vec<u8>>>>` — cache keyed `(seq, bytes)`; rebuild on miss/seq mismatch (R5).
- `pub(crate) fn publish_changed(state: &HostState, id: &WorkspaceId) -> Result<()>` — rebuild cache for the current seq, then `publish(Audience::Members(participants), Event::WorkspaceChanged{..})`.
- `HostState.ws_cache: Mutex<HashMap<WorkspaceId, (u64, Arc<Vec<u8>>)>>`.

- [ ] **Step 1: Failing unit tests** (`#[cfg(test)]` in `workspaces.rs`, `Store::open_in_memory()`, seed room/members/agent via existing store methods): `migration_6_creates_tables` (`PRAGMA user_version` = 6; `tasks.workspace_id` column exists); `create_sets_seq_1_and_owner_first` (snapshot `seq 1`, `members[0].role Owner`, `phase Idle`, branch `agent-room/ws-<id>`, no `/` path in `folder_name`); `add_item_bumps_seq_and_queues_fifo` (3 items → seq 4, `queue` order = insert order, `phase Queued`, conversation has 3 `request` messages with `by_member`); `snapshot_is_deterministic` (two `snapshot()` calls → identical `to_vec` bytes); `snapshot_truncates` (305 chat messages → 300 kept, newest; `conversation_truncated true`; 510 worklog entries on the running item → 500, `worklog_truncated true`; 55 finished items → history 50 oldest-first); `item_task_carries_workspace_id` (`store.task(id).workspace_id == Some(ws)`); `open_workspace_for_finds_open_only`.
- [ ] **Step 2:** `cargo test -p host --lib workspaces` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Full suite → PASS (existing host tests unaffected).
- [ ] **Step 5:** Commit `feat(host): workspace storage, snapshot and seq`.

### Task 3: host workspace endpoints
Model: opus
**Preflight P2/P3:** this task also owns (a) question mirroring into the workspace conversation (moved here from Task 4, needed by `concurrent_answers_one_wins`) and (b) the R3 change in `queue.rs::heartbeat_task` (stopped item → `409 stale_lease`); add `crates/host/src/queue.rs` and `crates/host/src/threads.rs` to Files. `ws_request` calls `queue::announce` when the new item becomes the front item (spec §5.2) so the owner's runner gets `TaskAvailable`. Per-person cap 5 with max 4 members makes the total cap 20 unreachable: keep both checks anyway (cheap, spec-mandated) and test the per-person cap.

**Files:** Modify `crates/host/src/workspaces.rs` (handlers + remaining store writes), `crates/host/src/api.rs` (routes); create `crates/host/tests/workspaces.rs`; extend `crates/host/tests/common/mod.rs` with `ws_setup(n_participants) -> WsFixture { host, owner, agent_id, participants: Vec<Member>, outsider }` (owner registers agent with a `code` capability `web` and a `lending` capability `lend`).

**Interfaces — Consumes:** Task 2. **Produces:** the 15 routes in Global Constraints with spec §5.2 semantics. Handler names `ws_create, ws_list, ws_get, ws_request, ws_cancel, ws_post, ws_stop, ws_invite, ws_remove, ws_leave, ws_base, ws_changes, ws_finish, ws_finished, ws_close`. Every successful write calls `publish_changed` after commit. `ws_get` returns the cached bytes with `content-type: application/json` (never re-serialized). `ws_post` with `reply_to`: open question check, then in one tx: mark answered, `threads::insert_message(task, owner agent, Answer, body, false, Some(Human))` with the thread cap check (cap hit → `423 thread_paused`), append `answer`. `ws_stop`: R3 + spec §5.2 "중단". `ws_changes`: `409 stale_report` when `after_item`'s position < last reported item's position; stores JSON, `head_commit`, item `commit_sha`. `ws_finish`: state `finishing`, cancel queued (R9 copy). `ws_finished`: `pr_url` → `finished` + `ended_at` + system PR message; `error` → `open` + `end_note` + system error message. `ws_close`: `closed`, `ended_at`, cancel queued. Leave/remove: set `left_at`, cancel their queued items, system message.

- [ ] **Step 1: Failing tests** in `crates/host/tests/workspaces.rs` (raw HTTP via common helpers, one fn per bullet):
  - `create_permissions`: other member's agent → 403 `not_your_agent`; `lend` → 422 `not_code_capability`; `nope` → 404 `unknown_capability`; 4 invitees → 422 `too_many_members`; pending member → 404 `unknown_member`; second create on `web` → 409 `workspace_exists`; title `""`/81 chars → 400 `bad_title`.
  - `list_shows_only_mine`: outsider's `GET /v1/workspaces` is `[]`; participant sees one summary with `member_count 4`.
  - `request_limits`: 6th queued request by one participant → 409 `queue_full`; 21st overall → 409 `queue_full`; `"   "` → 400 `empty_message`; 64 KB+1 → 413 `message_too_large`.
  - `cancel_rights`: requester ok; owner ok on anyone's; other participant → 403 `not_your_item`; cancelling a running item → 409 `not_queued`; cancelled item in `history` with state `cancelled`, system message `요청이 취소되었습니다: …`.
  - `concurrent_answers_one_wins` (Review Focus 2): seed a running item with an open question (claim + post question via the thread API as owner agent), two participants post `reply_to` concurrently → statuses {200, 409 `already_answered`}; thread has exactly one `answer` with `answered_by "human"`; replying to a `chat` message → 422 `not_a_question`; unknown id → 404 `unknown_message`.
  - `stop_then_heartbeat_is_stale`: owner stop → item `stopped`; heartbeat and finish with the old lease → 409 `stale_lease`; participant stop → 403 `owner_only`; stop on queued item → 409 `not_running`.
  - `remove_cancels_queued_keeps_running` (Review Focus 5): removed member's queued items `cancelled`, their running item still `claimed`, their `GET` → 404 `unknown_workspace`; owner remove self → 422 `cannot_remove_owner`; owner leave → 422 `owner_cannot_leave`.
  - `base_and_changes`: second `base` → 409 `base_already_set`; changes for item 2 then item 1 → 409 `stale_report`; participant calling `base` → 403 `owner_only`; snapshot `changes.head` == reported head, item 2 `commit` set.
  - `finish_flow`: finish with a running item → 409 `item_running`; finish ok → `phase finishing`, queued cancelled, request → 409 `workspace_not_open`; `finished{error}` → `state open`, `end_note` set; finish again, `finished{pr_url}` → `phase finished`, PR system message; `finished` when not finishing → 409 `not_finishing`.
  - `seq_bumps_once_per_write_and_reads_do_not`: record seq, perform each write type once, assert +1 each; two GETs do not change it; owner and participant GET bytes are equal.
  - `file_store_reopens_with_seq` (pattern of existing `file_store_reopens…` test): reopen host on same data dir → same seq and identical bytes.
- [ ] **Step 2:** `cargo test -p host --test workspaces` → FAIL.
- [ ] **Step 3:** Implement handlers and routes.
- [ ] **Step 4:** Full suite → PASS.
- [ ] **Step 5:** Commit `feat(host): shared workspace endpoints`.

### Task 4: host integration with queue, threads, artifacts, presence
Model: opus
**Preflight P2/P3/P5:** question mirroring and the R3 heartbeat change were done in Task 3; here narrow `TaskAvailable` for workspace items to the owner only. In `Presence::drop` release the `connections` mutex guard before calling `presence_changed` (which reads `connections` for the snapshot `online` set).

**Files:** Modify `crates/host/src/queue.rs`, `threads.rs`, `artifacts.rs`, `api.rs` (`Presence`, events connect), `workspaces.rs`; extend `crates/host/tests/workspaces.rs`.

**Interfaces — Consumes:** Task 2/3. **Produces:**
- `pub(crate) fn audience_for_task(state: &HostState, task: &TaskId) -> Result<Audience>` (participants for workspace items, else `All`); used for every `TaskStateChanged` / `NewMessage` / `ThreadPaused` publish in `queue.rs` and `threads.rs`.
- `pub(crate) fn can_see_task(store: &Store, task: &TaskView, member: &MemberId) -> Result<bool>`.
- `list_tasks` excludes rows with `workspace_id IS NOT NULL`; `get_task`, `get_messages`, `get_worklog`, `list_for_task` → `404 unknown_task` for non-participants; `download` → `404 unknown_artifact` when the artifact's task is a workspace item and caller not participant.
- `claim_task`: for workspace items, agent ≠ `workspaces.agent_id` → `403 not_workspace_agent`; not front or something running → `409 not_your_turn`; on success set `started_at`, bump seq.
- `finish_task`: for workspace items in the same tx set `end_reason` (`done`/`failed`), `ended_at`, append `result`/`failure`, bump; then announce `TaskAvailable` for the new front to the owner member only.
- `requeue_expired`: workspace items get `started_at NULL`, system message `주인의 PC 연결이 끊겨 작업을 다시 기다립니다.`, bump.
- `announce` for workspace items → owner member only, and only for the front; `available_for_member` returns only fronts of workspaces whose owner is this member (plus existing non-workspace logic).
- `post_message` (thread) on a workspace item: `question` → stored with `needs_human = true` and mirrored as `question` (`thread_msg` = original id); paused outcome → system paused message; bump. `append_worklog` on the running item bumps.
- `answer.rs`-style requester answers do not apply: thread `post_message` from a non-claimer on a workspace item → existing `not_participant` stays.
- Presence (R4): `Presence::new`/`Drop` call `workspaces::presence_changed(&state, &member)` on 0→1 / 1→0, bumping each open workspace the member is in.

- [ ] **Step 1: Failing tests** (add to `tests/workspaces.rs`):
  - `non_participant_sees_nothing` (Review Focus 1): outsider connects `/v1/events`; participants create items, owner claims, posts a question, uploads an artifact for the item, worklog, finishes; outsider: `GET /v1/tasks` has none of the items, task/messages/worklog/artifacts → 404 `unknown_task`, artifact download → 404 `unknown_artifact`, and received no event whose task id is an item (drain socket for 1 s).
  - `claim_order_enforced`: claim item 2 first → 409 `not_your_turn`; claim with a second owner agent → 403 `not_workspace_agent`; claim item 1 ok; claim item 2 while 1 runs → 409 `not_your_turn`; finish 1 → owner socket gets `task_available` for item 2, participant socket does not.
  - `question_mirrored_needs_human`: owner agent posts `question` with `needs_human false` → stored `needs_human true`, conversation has `question` with `item_id`, `phase waiting_answer`; after an answer → `running`.
  - `worklog_and_finish_bump_and_mirror`: worklog post bumps once; finish Done → conversation `result`, history item `done` with `result`, `started_at`/`ended_at` set.
  - `expired_lease_returns_to_front`: `ManualClock` advance `LEASE_MS+1`, `sweep_now` → item back at front with `started_at null`, requeue system message, owner reconnect gets `task_available` for it only.
  - `presence_bumps_seq`: participant connects socket → seq +1, `online true`; second socket → no bump; both closed → +1, `online false`.
- [ ] **Step 2:** `cargo test -p host` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Full suite → PASS (existing `queue.rs`/`threads.rs` tests unchanged).
- [ ] **Step 5:** Commit `feat(host): workspace items in queue, threads, artifacts and presence`.

### Task 5: member client methods
Model: sonnet

**Files:** Modify `crates/member/src/client.rs`, `crates/member/tests/client.rs`.

**Interfaces — Produces:** the 16 `RoomClient` methods exactly as spec §7.1 (`create_workspace`, `workspaces`, `workspace`, `workspace_raw`, `workspace_request`, `workspace_cancel`, `workspace_post`, `workspace_stop`, `workspace_invite`, `workspace_remove`, `workspace_leave`, `workspace_set_base`, `workspace_report_changes`, `workspace_finish`, `workspace_finished`, `workspace_close`), using the client's existing request/error helpers so `MemberError::Api { status, code }` carries the host codes. `workspace_raw` returns the body bytes untouched. `workspace` refuses a snapshot whose `id` fails `is_safe_id` (`MemberError::Protocol`).

- [ ] **Step 1: Failing test** `workspace_round_trip` (loopback host, owner + 1 participant as in existing tests): create → request → participant `workspace_raw` bytes == owner `workspace_raw` bytes and parse to `workspace()`; cancel by outsider → `e.code() == Some("unknown_workspace")`; event stream receives `Event::WorkspaceChanged` with increasing seq.
- [ ] **Step 2:** `cargo test -p member` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS.
- [ ] **Step 5:** Commit `feat(member): shared workspace client calls`.

### Task 6: runner helpers — worktree, changes, prompt, PR text, fake agent
Model: sonnet
**Preflight P1:** fake-agent markers (`QUESTION_FIRST`, `TOUCH` …) are read only from the `<<<요청` … body block of the prompt, never from the history lines `build_workspace_prompt` embeds; put the fake-agent test in `crates/runner/tests/workspace.rs`.

**Files:** Modify `crates/runner/src/worktree.rs`, `changes.rs`, `prompt.rs`, `pr.rs`, `scripts/fake-agent.sh`; tests as unit tests in those files and `crates/runner/tests/pr.rs`.

**Interfaces — Produces:**
- `worktree::workspace_branch(id: &WorkspaceId) -> String`; `worktree::open_workspace(source: &Path, home: &Path, id: &WorkspaceId, base: Option<&str>) -> Result<Worktree>` (path `<home>/workspaces/<id>/wt`; creates with `worktree add -b` from `base` or `HEAD` when missing; reuses when present; `Worktree.base` = `base` or the new HEAD; applies `exclude_run_dirs`); `worktree::reset_to(wt: &Worktree, commit: &str) -> Result<()>` (`SAFE_GIT` `reset --hard`, `clean -fd -e agent-room-in -e agent-room-out`, no `-x`).
- `changes::to_workspace_changes(c: Option<&Changes>, head: &str, patch: &PatchRef, after_item: &TaskId, at: i64) -> WorkspaceChanges` (≤50 files + `files_omitted`, ≤20 commits, redacted paths/subjects, `patch_truncated` from `PatchRef::Uploaded{truncated}`, `patch_error` from `PatchRef::Failed`); `changes::workspace_patch_file_name(ws: &WorkspaceId, task: &TaskId) -> String`.
- `prompt::build_workspace_prompt(task: &TaskView, requester_name: &str, workdir: &Path, history: &[(String /*requester*/, String /*first line*/)]) -> String` — starts with the same `# Agent Room 요청` header as `build_prompt_with`, includes `personal_data_rules()`, the four §6.3 bullets, last 10 history lines only.
- `pr::workspace_pr_title(snap: &WorkspaceSnapshot) -> String`; `pr::workspace_pr_body(snap: &WorkspaceSnapshot, items: &[WorkspaceItem], ai_setup: &[String]) -> String` (redacted; participant names; each done item: requester name or `나간 참여자`, first line, short commit; existing review-needed block when `ai_setup` non-empty); `pr::find_open_pr(api: &ApiBases, host: &GitHost, creds: &HostCreds, branch: &str) -> Result<Option<String>>` (R12).
- fake agent `TOUCH <name>` marker (R13).

- [ ] **Step 1: Failing tests:** `open_workspace_reuses_and_reset_cleans` (temp repo: open, write `junk.txt` + commit-less change + `agent-room-out/x`, `reset_to(base)` → junk gone, `agent-room-out/x` kept, ignored `node_modules/a` kept; second `open_workspace` returns same path/branch); `to_workspace_changes_caps_lists` (60 files → 50 + `files_omitted 10`; 25 commits → 20; a `ghp_` token in a path is redacted); `workspace_prompt_has_header_and_last_ten` (12 history → only last 10 first lines present; contains `push` prohibition and `reply` guidance); `workspace_pr_body_lists_items` (`나간 참여자` for unknown requester; review block present when `ai_setup` given); `find_open_pr_github` (mock API like `tests/pr.rs` returns one PR → `Some(url)`); fake agent: `touch_marker_writes_file` in `crates/runner/tests/exec.rs` style (run script with prompt `TOUCH a.txt` in temp dir → `a.txt` exists, not committed).
- [ ] **Step 2:** `cargo test -p runner` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS.
- [ ] **Step 5:** Commit `feat(runner): workspace worktree, changes, prompt and PR helpers`.

### Task 7: runner execution of workspace items
Model: opus

**Files:** Create `crates/runner/src/workspace.rs`, `crates/runner/tests/workspace.rs`; modify `exec.rs`, `answer.rs`, `lib.rs` (`pub mod workspace;` + re-exports), `crates/runner/tests/answer.rs`.

**Interfaces — Consumes:** Tasks 5, 6. **Produces:**
- `exec::preflight(cap, task, client, ctx) -> Option<String>` (safe id, `scope_block`, `no_sandbox`, `claude_login_env`), used by `run_task` (behavior unchanged) and `run_workspace_item`.
- `pub enum RunDir { PerTask, Workspace { wt: Worktree, prompt: String, commit_message: String } }` (R11); `execute(.., dir: RunDir, worktree_out)` — `Workspace` never creates/removes the worktree, uses the given prompt and commit message, worklog interval per R15.
- `RunContext.heartbeat_wake: Option<Arc<tokio::sync::Notify>>` (default `None`); `heartbeat_loop` beats early when notified.
- `pub async fn run_workspace_item(cap: &CapabilityCfg, task: &TaskView, client: &RoomClient, ctx: &RunContext) -> Result<RunOutcome>` — spec §6.1 steps 1–8 in order; decline via `screen::decline_reason` like `run_task`; after finish: collect changes vs base, upload patch `changes-<ws>-<task>.patch`, `workspace_report_changes` with `finish_with_retry`; when reporting finally fails return `Err` whose message starts `변경 내용을 방 서버에 알리지 못했습니다` (serve uses it to stop taking that workspace's items).
- `pub async fn finish_workspace(snap: &WorkspaceSnapshot, cap: &CapabilityCfg, client: &RoomClient, ctx: &RunContext, creds: &dyn CredsSource, api: &ApiBases) -> Result<()>` — spec §6.5 (secrets → `finished{error}` without push; missing creds → `MISSING_CREDS_MESSAGE`; open_pr failure → `find_open_pr` → `finished{pr_url}` if found; success removes the worktree, keeps the branch).
- `pub fn discard_workspace(home: &Path, source: &Path, id: &WorkspaceId, delete_branch: bool) -> Result<()>` (idempotent).
- `answer.rs`: `handle_event`/`AnswerTracker` skip tasks with `workspace_id`.

- [ ] **Step 1: Failing tests** in `crates/runner/tests/workspace.rs` (loopback host + owner `RoomClient`, temp repo, `scripts/fake-agent.sh` template, `sandbox_exec` as existing exec tests do): `two_items_build_on_each_other` (items `TOUCH a.txt`, `TOUCH b.txt` → two commits with subject `agent-room: TOUCH …`, second commit's parent is first, snapshot `changes.files` has both, `base_commit` set once); `failed_item_resets_to_head` (`TOUCH c.txt\nFAIL` → c.txt absent after, head unchanged); `stop_kills_within_one_second` (`SLEEP` item, `heartbeat_wake` notified right after host `stop` → `run_workspace_item` returns within 1 s of the notify, pid in `sleep.pid` gone); `changes_redacted_and_truncated` (`LEAK` → no raw token in snapshot or patch artifact; 3 MB generated file → `patch_truncated true`); `finish_workspace_opens_one_pr` (mock GitHub as `tests/pr.rs`; `StaticCreds`; → `phase finished`, `pr_url` set, worktree dir gone, local branch kept); `finish_workspace_refuses_secret_file` (committed `.env` → `finished{error}`, no push recorded by the mock); `discard_removes_worktree_and_branch`. In `tests/answer.rs`: `auto_answer_skips_workspace_items` (question event on a workspace item → `handle_event` returns `Ok(None)` and runs no command).
- [ ] **Step 2:** `cargo test -p runner` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS (all existing `exec.rs`/`pr.rs` tests unchanged).
- [ ] **Step 5:** Commit `feat(runner): run, finish and discard shared workspace items`.

### Task 8: serve wiring
Model: opus

**Files:** Modify `crates/cli/src/lib.rs` (`pick`, `try_run`, `on_event`, startup/Resync sweep); test in `crates/cli/tests/robust.rs` (new fns).

**Interfaces — Consumes:** Task 7. **Produces:** behavior of spec §6.4: `pick` resolves the capability by the snapshot's `capability` (disabled → serve output line `공동 작업 공간 '<title>' 의 '<capability>' 이 꺼져 있어 요청을 가져오지 않았습니다.`); `try_run` calls `run_workspace_item` (no `post_run`, shared `max_concurrent`); a workspace whose change report failed is held (output line starts `변경 내용을 방 서버에 알리지 못했습니다`) and retried on the next `WorkspaceChanged`/Resync; `on_event(WorkspaceChanged)` notifies the running item's `heartbeat_wake`, runs `finish_workspace` when I own it and `state = finishing` (once per workspace at a time), `discard_workspace(.., true)` when `closed`; on start and after `EventItem::Resync`, `workspaces()` → handle my `finishing`/`closed` ones; `finished` ones with a leftover worktree → `discard_workspace(.., false)`.

- [ ] **Step 1: Failing tests** in `robust.rs` (reuse its harness/`serve_opts`): `serve_runs_workspace_items_in_order` (3 items from 2 participants → done in order, 3 commits); `serve_stop_event_interrupts` (`SLEEP` item, owner stop → item `stopped` within 3 s with `heartbeat_interval` 30 s, proving the wake path); `serve_finishes_on_finish` (owner `workspace_finish` → mock GitHub gets one PR, phase `finished`); `serve_discards_on_close`; `serve_finishes_pending_on_startup` (call finish while serve is stopped, start serve → PR created).
- [ ] **Step 2:** `cargo test -p cli --test robust` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS.
- [ ] **Step 5:** Commit `feat(cli): serve runs, finishes and cleans shared workspaces`.

### Task 9: MCP tools
Model: sonnet

**Files:** Modify `crates/mcp/src/tools.rs`, `crates/mcp/tests/tools.rs`.

**Interfaces — Produces:** `TOOLS_USER` becomes `[&str; 13]` adding `list_workspaces`, `get_workspace`, `workspace_request`, `workspace_post`, `workspace_cancel`, `wait_for_workspace`; `TOOLS_RUNNER` unchanged. Inputs/outputs per spec §8 table; descriptions English + `(Korean name)` e.g. `"Read the shared workspace state: queue, live worklog, cumulative changes and conversation (공동 작업 공간 보기)."`. `get_workspace` parses `workspace_raw` bytes; `include_diff` downloads the patch into memory (≤512 KB else `"diff_too_large": true` plus a `download_artifact` hint string). `wait_for_workspace`: `timeout_secs` default 600, clamp ≤600, poll every `POLL_EVERY`; returns the snapshot once `seq > after_seq` else `{"timeout": true, "seq": n}`.

- [ ] **Step 1: Failing tests:** `user_session_lists_workspace_tools_runner_does_not`; `get_workspace_equals_host_snapshot` (tool result JSON == `serde_json::from_slice(workspace_raw)`); `get_workspace_include_diff` (small patch → `diff` text; >512 KB → `diff_too_large true`); `wait_for_workspace_wakes_and_times_out` (request posted after 1 s → returns seq > after; `timeout_secs 1` with no change → `{"timeout":true,...}`); `workspace_request_and_cancel_via_tools`.
- [ ] **Step 2:** `cargo test -p mcp` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS.
- [ ] **Step 5:** Commit `feat(mcp): shared workspace tools for user sessions`.

### Task 10: appcore — DTOs, view, workspace ops, notices, bridge
Model: opus

**Files:** Create `crates/appcore/src/workspaces.rs`, `crates/appcore/tests/workspaces.rs`; modify `dto.rs`, `notify.rs`, `queries.rs`, `lib.rs`, `crates/appcore/tests/bridge.rs`.

**Interfaces — Consumes:** Task 5. **Produces:**
- DTOs (`#[serde(rename_all = "camelCase")]`): `WorkspaceView` (spec §7.2 fields + `id`, R16), `WorkspaceViewer { member_id, is_owner }`, `WorkspaceDetail { view, viewer }`, `WsMemberDto { member_id, name, role, online }`, `WsItemDto`, `WsMessageDto`, `WsChangesDto`, `WorkspaceSummaryDto { id, title, owner_name, phase, seq, member_count, queue_len, created_at }`, `WorkspaceChoices { capabilities: Vec<WsCapabilityChoice { agent_id, agent_name, capability, folder_name }>, members: Vec<WsMemberChoice { member_id, name }> }`, `PatchText { text, truncated }`. Phases/states serialize as the proto snake_case strings.
- `pub fn workspace_view(snap: &WorkspaceSnapshot) -> WorkspaceView` (pure; `steps()` for worklog; author names per Global Constraints; `open_question_id` = last unanswered `question`).
- On `App`: `list_workspaces(room)`, `workspace_choices(room)` (code capabilities from this PC's `runner.toml` matched to my registered agents; members = approved, not me), `create_workspace(room, agent_id, capability, title, member_ids) -> Result<String, AppError>`, `workspace_detail(room, ws) -> Result<WorkspaceDetail, AppError>`, `workspace_request/cancel/post/stop/invite/remove_member/leave/finish/close`, `workspace_patch(room, artifact_id) -> Result<PatchText, AppError>` (in memory, cut at 2 MB on a char boundary).
- `notify.rs`: `UiEvent::WorkspaceUpdated { room: RoomId, workspace: WorkspaceId, seq: u64 }`; bridge on `WorkspaceChanged` fetches the snapshot, compares with the last one kept per workspace, emits notices `workspace_question` (once per question id), `workspace_done` (an item I requested reached a terminal state), `workspace_finished` (pr_url appeared); `replay_events` emits one `WorkspaceUpdated` per joined workspace after reconnect. Pure helper `pub fn workspace_notices(prev: Option<&WorkspaceSnapshot>, next: &WorkspaceSnapshot, me: &MemberId) -> Vec<Notice>`.
- `queries.rs`: `reply_as_human` on a task with `workspace_id` → `AppError` message `공동 작업 공간 화면에서 답해 주세요.`

- [ ] **Step 1: Failing tests:** `view_is_pure` (same snapshot twice → equal views; viewer not in view); `author_names` (human, `<agent> (AI)`, `Agent Room`); `departed_requester_name` (item by a member absent from `members` → `나간 참여자`, Review Focus 5); `notices_question_once_done_and_pr` (prev/next pairs); `reply_as_human_rejects_workspace_item` (loopback host); `create_and_detail_round_trip` (loopback; `viewer.is_owner` true for owner, false for participant; `workspace_choices` excludes me and pending members and lending capabilities). In `bridge.rs`: `workspace_changed_becomes_workspace_updated` and `resync_replays_workspace_updated`.
- [ ] **Step 2:** `cargo test -p appcore` → FAIL. **Step 3:** implement. **Step 4:** full suite → PASS.
- [ ] **Step 5:** Commit `feat(appcore): shared workspace view, operations and notices`.

### Task 11: Tauri shell commands and event
Model: sonnet
**Preflight P6:** `workspace-updated` event payload is camelCase `{ roomId, workspaceId, seq }`, matching `thread-updated`.

**Files:** Modify `app/src-tauri/src/commands.rs`, `app/src-tauri/src/lib.rs` (register commands, forward `UiEvent::WorkspaceUpdated` as `workspace-updated` with the same payload casing as the existing `thread-updated` event, notices through the existing notification path).

**Interfaces — Consumes:** Task 10 `App` methods. **Produces:** the 14 commands of spec §7.3 with exactly those names and argument names (`room_id, workspace_id, item_id, member_id(s), body, reply_to, agent_id, capability, title, artifact_id`), each a thin `#[tauri::command]` like `list_rooms`.

- [ ] **Step 1:** Add commands; `cd app/src-tauri && cargo check` → compile errors until registered.
- [ ] **Step 2:** Register in `invoke_handler`, add the event forwarder.
- [ ] **Step 3:** `cd app/src-tauri && cargo check && cargo clippy -- -D warnings` → clean; root full suite → PASS.
- [ ] **Step 4:** Commit `feat(app-shell): shared workspace commands and workspace-updated event`.

### Task 12: app data layer, mock fixtures, entry points
Model: sonnet
**Preflight P6/P7:** consume `workspace-updated` payload as camelCase `{ roomId, workspaceId, seq }`. Do not modify `App.svelte` in this task (Task 13 owns it).

**Files:** Modify `app/src/lib/types.ts`, `ipc.ts`, `mock.ts`, `router.ts`, `app/src/screens/RoomDetail.svelte`, `app/src/components/Sidebar.svelte`, `app/src/App.svelte`; create `app/src/components/CreateWorkspace.svelte`; tests in `app/src/lib/ipc.test.ts`, `app/src/screens/roomDetail.test.ts`, `app/src/components/Sidebar.test.ts`, router test in `app/src/App.test.ts`.

**Interfaces — Consumes:** Task 11 command names. **Produces:**
- TS types mirroring Task 10 DTOs (same camelCase names) + `WorkspaceUpdatedEvent { roomId, workspaceId, seq }` (match the Rust payload casing chosen in Task 11).
- `ipc.ts` functions named like the commands in camelCase: `listWorkspaces, workspaceChoices, createWorkspace, workspaceDetail, workspaceRequest, workspaceCancel, workspacePost, workspaceStop, workspaceInvite, workspaceRemoveMember, workspaceLeave, workspaceFinish, workspaceClose, workspacePatch`, plus `onWorkspaceUpdated(cb)`.
- `mock.ts`: one workspace `결제 화면 개편` (owner 민지, participants 준호·서연·태민, agent `웹 코드 수정`, folder `web`) with 7 fixtures keyed by phase: `idle` (empty), `queued` (2 queued, owner offline), `running` (current item + ≥6 worklog steps + changes `+42 −7`, 3 files, 2 commits, patch text), `waiting_answer` (open question `#3B5BDB 와 #4C6EF5 중 무엇인가요?`), `finishing`, `finished` (PR url), `closed`; selected by `?ws=<phase>`, viewer by `?viewer=owner|participant` (default owner). Mock `workspaceDetail` returns `{view, viewer}`; mutating calls update the fixture and bump `seq`.
- `router.ts`: route `{ name: "workspace"; roomId: string; workspaceId: string }` ↔ `workspace/{roomId}/{workspaceId}`.
- `RoomDetail.svelte` section `공동 작업 공간` (list: title, owner, badge, queue count; button `공동 작업 공간 만들기`, disabled with `코드 작업을 등록해야 만들 수 있습니다.` when `workspaceChoices().capabilities` is empty). `CreateWorkspace.svelte`: capability select, title (1–80), member checkboxes (max 3 checked; others disabled at 3). `Sidebar.svelte`: open workspaces one line each under their room.

- [ ] **Step 1: Failing tests:** router parses/serializes `workspace/r1/w1`; `roomDetail.test.ts` `shows_workspace_section_and_disabled_create` (mock choices empty → button disabled + notice copy); `create_workspace_limits_three_members`; `Sidebar.test.ts` shows workspace title under the room; `ipc.test.ts` mock `workspaceDetail` honors `?ws=running&viewer=participant`.
- [ ] **Step 2:** `cd app && npm test` → FAIL. **Step 3:** implement. **Step 4:** `npm test && npm run check` → PASS; root suite still PASS.
- [ ] **Step 5:** Commit `feat(app): workspace data layer, mock fixtures and entry points`.

### Task 13: 공동 작업 공간 screen and screenshots
Model: opus

**Files:** Create `app/src/screens/Workspace.svelte`, `app/src/screens/workspace.test.ts`, `app/src/components/{WorkspaceQueue,WorkspaceChat,DiffView,WorkspaceMembers}.svelte`; modify `app/src/components/ChangesView.svelte` (accept `WsChangesDto` for the file list), `app/src/App.svelte` (route), `scripts/app-shots.mjs` (R14: optional `query`; add 14 shots `workspace-<phase>-<viewer>` on route `workspace/<mockRoom>/<mockWs>`).

**Interfaces — Consumes:** Task 12. **Produces:** layout of spec §9.2; state table §9.3 (badge, top-left text, input availability) and owner/participant table; reuse `StepList.svelte` for steps and the input part of `HumanReply.svelte` for the answer box; refetch `workspaceDetail` only when an event's `seq` > current, drop responses with `seq` < current; refetch the patch only when `changes.patchArtifactId` changes; `DiffView` splits patch by file, colors `+`/`-` lines, shows a truncation notice; owner `마무리`/`닫기` disabled with a tooltip while an item runs.

- [ ] **Step 1: Failing tests** in `workspace.test.ts` (render with mock fixtures): `phase_table` (for each of 7 phases: badge text, top-left copy, request input enabled only in idle/queued/running/waiting_answer, chat disabled in finished/closed); `owner_vs_participant_buttons` (owner: 중단, 참여자 관리, 마무리, 닫기, cancel on every queued item; participant: 나가기, cancel only on own items, no 중단/마무리/닫기); `same_dom_except_controls` (render `running` as owner and participant, strip elements marked `data-owner-controls`/`data-viewer-controls`, compare `innerHTML`); `ignores_stale_seq_response` (Review Focus 4: resolve seq 7 then a delayed seq 6 → screen shows seq 7 data); `answer_box_for_everyone` (`waiting_answer` as participant → answer box under the question, submitting calls `workspacePost` with `replyTo`); `offline_owner_notice` (`queued` → `주인의 PC 가 연결되면 시작합니다.`).
- [ ] **Step 2:** `cd app && npm test` → FAIL. **Step 3:** implement. **Step 4:** `npm test && npm run check` → PASS; `cd app && npm run shots` → 14 new PNGs in `$APP_SHOTS_DIR` (no page exceptions); open two (`workspace-running-owner`, `workspace-waiting_answer-participant`) and check text ≥14px, Korean copy, no emoji.
- [ ] **Step 5:** Commit `feat(app): shared workspace screen and mock screenshots`.

### Task 14: e2e — three participants see identical state
Model: opus
**Preflight P1:** item bodies use non-marker first lines; markers only inside the body block.

**Files:** Create `crates/cli/tests/workspace_e2e.rs` (copy harness pieces from `crates/cli/tests/e2e.rs`: `mock_github`, `web_repo`, `join`, `serve_opts`, `fake_agent`); `crates/cli/Cargo.toml` dev-dep on `appcore` if not present.

**Interfaces — Consumes:** Tasks 5, 8, 9, 10. Owner `web` runs `cli::serve` with the fake agent template; participants `a`, `b`, `c` and non-participant `d` each run `serve` (own home, `mcp_port: 0`) so each has a local MCP; every member also keeps an event stream and records the highest `WorkspaceChanged.seq`.

- [ ] **Step 1: Write** `three_participants_see_identical_state` (`#[tokio::test(flavor = "multi_thread", worker_threads = 4)]`):
  1. `web` creates `결제 화면 개편` on `web` capability inviting `a,b,c`.
  2. `a`, `b`, `c` send concurrently (`tokio::join!`): `QUESTION_FIRST\nTOUCH a.txt`, `TOUCH b.txt`, `TOUCH c.txt`.
  3. When the question appears: `b` answers via `workspace_post{reply_to}` → OK; `c` answers the same id → `409 already_answered`.
  4. Checkpoints: after create, after 3 requests, while `phase waiting_answer`, after first item done, after all done, after `web` finishes (PR). At each (R17): loop ≤10 s until every client's last event seq == the seq inside all four `workspace_raw` bodies; then `assert_eq!` the four byte vectors; for each participant the local MCP `get_workspace` result == `serde_json::from_slice(raw)`; `appcore::workspaces::workspace_view(&snap)` equal across the four.
  5. Final: history order == arrival order on the host (positions); `changes.files` paths ⊇ {`a.txt`,`b.txt`,`c.txt`,`birth-year.txt`}; mock GitHub recorded exactly one PR create.
  6. `d`: `workspace_raw` → `unknown_workspace`; `task(item)` → `unknown_task`; `d`'s MCP `get_workspace` → error text; `d` received no `WorkspaceChanged`.
- [ ] **Step 2:** `cargo test -p cli --test workspace_e2e` → PASS (it exercises finished code; if it fails, fix the owning crate in this task and say which).
- [ ] **Step 3:** Run it 3 times in a row to check for flakiness → 3× PASS; full suite → PASS.
- [ ] **Step 4:** Commit `test(cli): shared workspace e2e with three participants`.

### Task 15: restart robustness and sandbox check
Model: opus

**Files:** Modify `crates/cli/tests/robust.rs`, `crates/runner/tests/sandbox.rs`.

- [ ] **Step 1: Write tests:** `owner_serve_restart_reruns_item_once` (item `SLEEP\nTOUCH r.txt` is running; shut serve down; `ManualClock`/`sweep_now` or `LEASE_MS` wait expires lease → item back at front with requeue system message; restart serve → item re-runs from `head`, exactly one commit touching `r.txt`); `host_restart_mid_item_keeps_seq_and_reruns` (shut host down while an item runs, reopen on same data dir → seq ≥ previous, item re-runs once, final snapshot bytes equal across owner and a participant); in `sandbox.rs` `workspace_item_is_sandboxed` (workspace item with `PROBE_WRITE <outside worktree>` and `PROBE_READ ~/.ssh/id_rsa`-style private path from the existing probe list → both `denied`; write inside the workspace worktree → `ok`).
- [ ] **Step 2:** Run `cargo test -p cli --test robust` and `cargo test -p runner --test sandbox` → PASS; if a test exposes a bug, fix it in the owning module within this task.
- [ ] **Step 3:** Full suite → PASS. **Step 4:** Commit `test: workspace restart robustness and sandbox coverage`.

### Task 16: docs
Model: sonnet

**Files:** Modify `docs/security.md` (new section "공동 작업 공간": participants can see requests, conversation, worklog, cumulative diff, branch name, repo name; cannot see working-folder path, other requests, files on the PC; sandbox unchanged; host checks all permissions), `docs/manual-checks.md` (spec §12.5 three checks with steps), `docs/specs/2026-12-18-agent-room-desktop-app.md` (IPC table rows for the 14 commands and `workspace-updated`). Write Korean prose following the existing docs' tone (use the `fluent-korean-docs` skill).

- [ ] **Step 1:** Edit the three docs; every command/endpoint name matches Global Constraints (grep each name).
- [ ] **Step 2:** Full suite → PASS (docs-only, sanity).
- [ ] **Step 3:** Commit `docs: shared workspace security notes, manual checks, IPC table`.

---

## Execution notes

- Order is strict: 1 → 16. Tasks 6 and 9 only need their listed predecessors and may run in parallel with neighbours if the controller wants, but commit with pathspecs (shared index).
- After Task 16: whole-branch review against the spec and this plan's Global Constraints, then `superpowers:finishing-a-development-branch` (no push without the user).
