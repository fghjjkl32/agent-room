# Agent Room Desktop App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tray-resident macOS app (Tauri v2) that hosts, joins and manages Agent Room rooms and this PC's agents on top of the finished Rust engine, with no change to the engine's security model.

**Architecture:** CLI logic moves into `crates/cli` lib (R3). A new tauri-free crate `crates/appcore` holds all app logic (room manager, join flow, serve supervisor, queries, settings, notification decisions) and is tested on loopback. `app/src-tauri` (excluded from the root workspace, R2) is a thin shell mapping IPC commands/events to appcore and OS features; `app/src` is Svelte 5 + TS.

**Tech Stack:** Rust 2021 workspace (tokio, host/member/runner/cli/mcp crates), Tauri v2 + tauri-plugin-notification + tauri-plugin-autostart + tauri-plugin-dialog, Svelte 5, TypeScript, Vite, vitest, @testing-library/svelte, svelte-check.

**Spec:** `docs/specs/2026-12-18-agent-room-desktop-app.md` (addendum) on top of `docs/specs/2026-12-18-agent-room-design.md` (§6–§9, §12.4–§12.6) and `docs/security.md`. Rulings: `.superpowers/sdd/desktop-app/ledger.md` (R1–R17).

**Toolchain (every shell):**
```bash
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:/opt/homebrew/bin:$PATH"
```
node/npm are at `/opt/homebrew/bin`. Tauri CLI is the npm devDependency `@tauri-apps/cli` (run via `npm run tauri ...` in `app/`). macOS has no `timeout`; wrap long commands with `run_in_background` instead.

## Global Constraints

- All UI copy Korean, no emoji anywhere (UI, notifications, tray). Look per R11: system font, sidebar + content, light/dark via `prefers-color-scheme`, one accent color, hairline separators, inline SVG icons.
- Network notice text in create/join/connect-failure comes only from `member::network_notice(NetHint::{Create,Join,ConnectFailed})`; never retyped in TS (fetch via `network_notice` command; mock mode copies the exact strings from `crates/member/src/net.rs` test `network_notice_copy_is_exact`).
- Quit warning copy: `이 PC가 방장인 방 {n}개가 멈춥니다. 종료할까요?`
- Same home as CLI: `absolute_home(&agent_room_home(None))`. Hosted rooms at `<home>/hosted/<dir>/`, index `<home>/hosted.json`. CLI's `<home>/host` is untouched.
- Hosted ports: 7420 upward, skipping 7421 (`cli::DEFAULT_MCP_PORT`) and any port that fails to bind (R17). MCP port stays 7421.
- Tokens never cross IPC: room tokens stay in `cli::token_store(home)`; claude token value is write-only over IPC; MCP token appears only inside `mcp_config_text` output.
- `[privacy]` in runner.toml is never edited by the app and must be preserved byte-for-byte in meaning on save.
- Webview: CSP `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'`; no remote URLs; capabilities limited to app commands + notification/autostart/dialog defaults.
- `cargo test --workspace` must keep passing after every Rust task; `app/` has its own `cargo` and `npm` checks.

## Review Focus

1. **Host PC has no private IPv4 (only Wi-Fi off / VPN)** — `create_room` must return the engine's Korean error, not panic or bind 0.0.0.0. Test in Task 4 (`create_room_without_lan_ip_errors`, via injectable `lan_ip` fn).
2. **App restarted while hosted rooms exist and port 7420 is now taken by another program** — reopen must pick the stored port first, then fall back to the next free one and rewrite `hosted.json`; invites issued before keep pointing at the old port (expected), saved members reconnect via rooms.json of the host's own auto-join being updated. Test in Task 4 (`reopen_falls_back_when_port_taken`).
3. **Same invite pasted twice / join cancelled mid-wait / host rejects** — `join-progress` must end in `rejected` or `failed` with a Korean message, and a cancelled join must not leave a rooms.json entry. Test in Task 5.
4. **runner.toml hand-edited with comments, unknown keys or an invalid workdir** — load must not fail the whole settings screen; save must keep `[privacy]` and return the engine's warnings. Test in Task 8 (`roundtrip_preserves_privacy_and_reports_warnings`).
5. **Events burst (lagged broadcast) while many tasks finish** — notifications must still fire once per (kind, task) and never twice. Test in Task 9 (`dedupes_repeated_events`) and Task 5's pending catch-up via `pending_lister`.

---

## File Structure

```
crates/cli/src/lib.rs            (modify: re-export new modules)
crates/cli/src/hosting.rs        (create: parse_autonomy, parse_rule, rule_text, reopen_notice, host_command logic)
crates/cli/src/join.rs           (create: join_room(home, invite, name, allow_loopback, tokens, notice))
crates/cli/src/query.rs          (create: connect_saved, task_log_text, tasks_text)
crates/cli/src/claude_token.rs   (create: save_claude_token(home, token), claude_token_saved(home))
crates/cli/src/main.rs           (modify: thin I/O only)
crates/host/src/lib.rs           (modify: room_id(), members())
crates/host/src/store.rs         (modify: members query)
crates/runner/src/changes.rs     (modify: patch_artifact_id)
crates/cli/src/lib.rs serve      (modify: ServeOptions.human_needed)
crates/appcore/                  (create: Cargo.toml, src/{lib,dto,error,hosted,rooms,join,serve_sup,queries,settings,notify}.rs, tests/*.rs)
app/                             (create: package.json, vite.config.ts, svelte.config.js, tsconfig.json, index.html, src/**, src-tauri/**)
scripts/app-shots.mjs            (create: screenshot script)
README.md, docs/manual-checks.md (modify)
```

---

### Task 1: Move CLI host/join/log/tasks/claude-token logic into the cli lib

**Files:**
- Create: `crates/cli/src/hosting.rs`, `crates/cli/src/join.rs`, `crates/cli/src/query.rs`, `crates/cli/src/claude_token.rs`
- Modify: `crates/cli/src/lib.rs` (add `pub mod` + re-exports), `crates/cli/src/main.rs` (keep clap, stdin/stdout loops only)
- Test: `crates/cli/tests/lib_moved.rs`

**Interfaces:**
- Produces:
  - `cli::parse_autonomy(&str) -> anyhow::Result<proto::Autonomy>`
  - `cli::parse_rule(&str) -> anyhow::Result<proto::ScopeRule>` and `cli::rule_text(&ScopeRule) -> &str`
  - `cli::reopen_notice(&host::HostHandle) -> Option<String>`
  - `cli::host_bind_ip(allow_loopback: bool, ifaces: &[member::IfaceAddr]) -> anyhow::Result<IpAddr>` (error copy: `사무실 네트워크(사설 IPv4 주소)를 찾지 못했습니다. 사내 Wi-Fi 나 유선망에 연결해 주세요.`)
  - `cli::start_room(data_dir: PathBuf, ip: IpAddr, port: u16, name: String, room_max: Autonomy, rules: Vec<ScopeRule>, mdns: bool) -> anyhow::Result<HostHandle>`
  - `cli::join_room(home: &Path, invite: &str, name: &str, allow_loopback: bool, tokens: Arc<dyn TokenStore>, notice: Option<member::Notice>) -> anyhow::Result<member::PendingJoin>` (decodes invite; error copy `초대 코드를 읽을 수 없습니다: {e}`)
  - `cli::connect_saved(home: &Path, room: Option<&str>, tokens: &dyn TokenStore) -> anyhow::Result<RoomClient>`
  - `cli::task_log_text(client: &RoomClient, task_id: &TaskId, fmt_time: &dyn Fn(i64)->String) -> anyhow::Result<String>`, `cli::tasks_text(client, fmt_time) -> anyhow::Result<String>`
  - `cli::save_claude_token(home: &Path, token: &str) -> anyhow::Result<PathBuf>` (validates non-empty, no whitespace; writes 0600 atomically), `cli::claude_token_saved(home: &Path) -> bool`

- [ ] **Step 1: Write failing tests** in `crates/cli/tests/lib_moved.rs`:
  - `parse_autonomy_accepts_abc_case_insensitive` (`"b"` → `B`; `"D"` errs with message containing `A, B, C`).
  - `save_claude_token_writes_0600_and_rejects_whitespace` (tempdir; `"abc def"` errs; `"tok"` → file `claude-token` contains `"tok\n"`, mode `0o600`; `claude_token_saved` true).
  - `host_bind_ip_without_private_ip_errors` (ifaces `[100.64.0.1/10]` → Err containing `사설 IPv4`); loopback flag → `127.0.0.1`.
  - `start_join_approve_on_loopback` (start_room on 127.0.0.1:0, `join_room` with `allow_loopback`, `MemoryTokenStore`, approve via `HostHandle::approve(pending.member_id())`, `wait_approved` OK, then `tasks_text` returns `작업이 없습니다.`).
- [ ] **Step 2:** `cargo test -p cli --test lib_moved` → FAIL (unresolved imports).
- [ ] **Step 3:** Move bodies from `main.rs` into the new modules unchanged in behavior; `main.rs` keeps printing and the stdin command loop calling `cli::*`.
- [ ] **Step 4:** `cargo test -p cli` → all pass (old `e2e.rs`, `robust.rs` included); `cargo build -p cli --bin agent-room`.
- [ ] **Step 5:** Commit `refactor(cli): move host/join/log/tasks/claude-token logic into lib`.

### Task 2: Engine additions for the app (R14)

**Files:**
- Modify: `crates/host/src/lib.rs`, `crates/host/src/store.rs`, `crates/runner/src/changes.rs`, `crates/cli/src/lib.rs` (ServeOptions + serve), `crates/runner/src/lib.rs` (re-export)
- Test: `crates/host/tests/join.rs` (add), `crates/runner/src/changes.rs` (unit), `crates/cli/tests/robust.rs` (add)

**Interfaces:**
- Produces:
  - `HostHandle::room_id(&self) -> &proto::RoomId`
  - `host::MemberSummary { pub id: MemberId, pub name: String, pub status: String /* "pending"|"approved"|"rejected" */, pub online: bool }` and `HostHandle::members(&self) -> anyhow::Result<Vec<MemberSummary>>` (approved + pending, ordered by created_at; `online` from `connections`)
  - `runner::changes::patch_artifact_id(summary: &str) -> Option<proto::ArtifactId>` (inverse of the `PatchRef::Uploaded` line written by `summary_text`)
  - `cli::ServeOptions.human_needed: Option<tokio::sync::mpsc::UnboundedSender<runner::HumanNeeded>>` (default `None`; when set, each `HumanNeeded` is forwarded in addition to the existing output line)

- [ ] **Step 1: Failing tests:** `members_lists_pending_and_approved_with_online_flag` (host test: two joins, approve one, connect its event socket → `[approved online=true, pending online=false]`); `room_id_matches_room_info` (`client.room().await.id == h.room_id()`); unit `patch_artifact_id_roundtrips` for `summary_text(&c, &PatchRef::Uploaded{id: ArtifactId("art1".into()), truncated: false})` and `truncated: true` → `Some(ArtifactId("art1"))`, `PatchRef::Failed` → `None`; `serve_forwards_human_needed` (reuse the e2e harness question path in `robust.rs` that already asserts the `[사람 확인 필요]` line; assert the channel receives the same task id).
- [ ] **Step 2:** `cargo test -p host -p runner -p cli` → FAIL.
- [ ] **Step 3:** Implement. `members()` adds `Store::members()` (`SELECT id, name, status FROM members WHERE status IN ('pending','approved') ORDER BY created_at, id`).
- [ ] **Step 4:** `cargo test --workspace` → PASS.
- [ ] **Step 5:** Commit `feat(engine): room_id, members, patch_artifact_id, structured human-needed signal`.

### Task 3: appcore crate skeleton, DTOs, errors

**Files:**
- Create: `crates/appcore/Cargo.toml` (deps: anyhow, serde, serde_json, tokio full, toml, chrono, futures-util, host, member, proto, runner, cli, mcp; dev: tempfile), `crates/appcore/src/{lib.rs,dto.rs,error.rs}`
- Modify: root `Cargo.toml` members += `"crates/appcore"`
- Test: `crates/appcore/src/dto.rs` (unit)

**Interfaces:**
- Produces (all `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]`, `#[serde(rename_all = "camelCase")]` — the TS types in Task 12 mirror these names): `RoomSummary`, `RoomDetail`, `MemberDto`, `AgentDto`, `CapabilityDto`, `PendingDto`, `DiscoveredRoomDto`, `CreatedRoom`, `JoinTicket`, `JoinProgress`, `TaskRow`, `ThreadDetail`, `MessageDto`, `StepDto`, `ChangesDto`, `ActivityRow`, `AgentSettings`, `SaveResult`, `AppStatus` with fields exactly as spec §3.1.
  - `AppError { code: String, message: String }` with `From<anyhow::Error>` (code `"error"`) and `AppError::from_member(&MemberError)` → `code = "connect_failed"`, `message = network_notice(NetHint::ConnectFailed)` when `is_transient()` or `NotSameNetwork`.
  - Converters: `fn message_dto(m: &Message, names: &HashMap<AgentId,String>) -> MessageDto` (label = `cli::kind_label`), `fn task_row(t: &TaskView, names, needs_human: bool) -> TaskRow`, `fn steps(worklog: &[WorklogEntry]) -> (Vec<StepDto>, Option<ChangesDto>, Option<String> /*usage*/)`.
- [ ] **Step 1: Failing tests:** `message_dto_marks_ai_and_human_answers` (`answered_by` → `"ai"`/`"human"`, label `답변 (AI 자동 답변)`); `steps_split_changes_and_usage` (worklog with read/edit/usage/changes → 2 steps, usage text, `ChangesDto.patch_artifact_id == Some("art1")`); `connect_failed_error_uses_network_notice`.
- [ ] **Step 2:** `cargo test -p appcore` → FAIL. **Step 3:** implement. **Step 4:** PASS + `cargo test --workspace`.
- [ ] **Step 5:** Commit `feat(appcore): crate skeleton, DTOs and error mapping`.

### Task 4: Hosted rooms manager (create, reopen, invites, approve/reject, scope, resume)

**Files:**
- Create: `crates/appcore/src/hosted.rs`
- Test: `crates/appcore/tests/hosted.rs`

**Interfaces:**
- Consumes: `cli::start_room`, `cli::host_bind_ip`, `cli::parse_rule`, `cli::parse_autonomy`, `HostHandle::{room_id,members,approve,reject,create_invite,scope_rules,set_scope_rules,resume_thread,subscribe,pending_lister,shutdown}`.
- Produces:
  - `HostedIndex` file `<home>/hosted.json`: `[{ "dir": "room-<ulid>", "port": u16, "name": String, "room_max": "A" }]`
  - `pub struct HostedRooms` with `HostedRooms::new(home: PathBuf, net: NetCfg) -> Self` where `NetCfg { allow_loopback: bool, mdns: bool, first_port: u16 /*7420; 0 = any free port in tests*/, ifaces: Option<Vec<member::IfaceAddr>> /*None = member::local_ifaces()*/ }`
  - `async fn create(&self, name: &str, room_max: Autonomy, rules: &[String]) -> Result<(RoomId, Invite), AppError>`
  - `async fn reopen_all(&self) -> Vec<(String, Result<RoomId, AppError>)>`
  - `fn count(&self) -> usize`, `fn is_host(&self, room: &RoomId) -> bool`, `fn with<R>(&self, room: &RoomId, f: impl FnOnce(&HostHandle) -> R) -> Result<R, AppError>` (error `이 PC 가 방장인 방이 아닙니다.`)
  - `fn set_scope(&self, room, rules: &[String]) -> Result<Vec<String>, AppError>`
  - `async fn shutdown_all(&self)`
- [ ] **Step 1: Failing tests** (all `NetCfg { allow_loopback: true, mdns: false, first_port: 0 }` except port tests): `create_writes_index_and_issues_invite`; `reopen_all_restores_same_room_id_and_name`; `set_scope_rejects_unreadable_rule` (`"not a rule"` → Err, message contains `읽을 수 없습니다`); `approve_and_reject_pending_member`; `ports_skip_mcp_port` (pure fn `next_port(start: 7420, used: &[7420]) == 7422`); `reopen_falls_back_when_port_taken` (bind a std listener on the stored port, reopen → new port saved in hosted.json); `create_room_without_lan_ip_errors` (`allow_loopback: false` with an injected empty iface list via `NetCfg.ifaces: Option<Vec<IfaceAddr>>`).
- [ ] **Step 2:** `cargo test -p appcore --test hosted` → FAIL. **Step 3:** implement (store handles in `tokio::sync::Mutex<HashMap<RoomId, HostHandle>>`; write `hosted.json` via tmp+rename). **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(appcore): hosted room manager`.

### Task 5: Join flow with progress events and self-join of hosted rooms

**Files:**
- Create: `crates/appcore/src/join.rs`
- Test: `crates/appcore/tests/join.rs`

**Interfaces:**
- Consumes: `cli::join_room`, `PendingJoin::{member_id, wait_approved}`, `HostedRooms::with`.
- Produces:
  - `pub type ProgressSink = Arc<dyn Fn(JoinProgress) + Send + Sync>`; `JoinProgress { join_id, stage: "waiting"|"retrying"|"approved"|"rejected"|"failed", message }`
  - `pub struct Joins` with `fn start(&self, invite: &str, name: &str, sink: ProgressSink) -> Result<JoinTicket, AppError>` (spawns waiting task; `Notice` lines become `retrying`), `fn cancel(&self, join_id: &str)` (aborts; removes any saved room for that member id via `member::forget_room`)
  - `async fn self_join(home, hosted: &HostedRooms, room: &RoomId, name: &str, tokens) -> Result<(), AppError>` (invite from the host, join with `allow_loopback` when host bound to loopback, approve immediately by member id) — R5.
- [ ] **Step 1: Failing tests:** `join_emits_waiting_then_approved` (collect sink into `Arc<Mutex<Vec<_>>>`; approve from test → last stage `approved`, `load_saved_rooms` has the room); `rejected_join_ends_rejected`; `bad_invite_is_immediate_error` (`"xyz"` → Err message starts `초대 코드를 읽을 수 없습니다`); `cancel_leaves_no_saved_room`; `self_join_is_auto_approved_and_saved`; `reused_invite_fails` (second join with same code → `failed` / Err).
- [ ] **Step 2–4:** run `cargo test -p appcore --test join` FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(appcore): join flow with progress and host self-join`.

### Task 6: Serve supervisor

**Files:**
- Create: `crates/appcore/src/serve_sup.rs`
- Test: `crates/appcore/tests/serve_sup.rs`

**Interfaces:**
- Consumes: `cli::serve`, `cli::ServeOptions` (with `human_needed`, `output`), `runner::KeychainCreds`.
- Produces: `pub struct ServeSupervisor` — `new(opts_factory: Box<dyn Fn() -> ServeOptions + Send + Sync>) -> Self`, `async fn start(&self) -> Result<(), AppError>`, `async fn restart(&self) -> Result<(), AppError>` (shutdown then start; serialised by a `tokio::sync::Mutex`), `async fn stop(&self)`, `fn running(&self) -> bool`, `fn recent_lines(&self) -> Vec<String>` (ring buffer of last 200 output lines), `fn line_sink(&self) -> cli::Output`.
- [ ] **Step 1: Failing tests** (tempdir home, `mcp_port: 0`, `FileTokenStore`, creds stub from cli tests): `start_then_restart_keeps_mcp_token` (token before == after); `lines_are_buffered` (after start, `recent_lines()` contains a line starting `로컬 MCP:`); `restart_picks_up_new_saved_room` (join a loopback room between start and restart → line `방 '<name>' 에 연결했습니다.`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(appcore): serve supervisor`.

### Task 7: Room/thread/activity queries, human reply, artifacts

**Files:**
- Create: `crates/appcore/src/rooms.rs`, `crates/appcore/src/queries.rs`
- Test: `crates/appcore/tests/queries.rs`

**Interfaces:**
- Consumes: Task 3 converters, `HostedRooms`, `cli::connect_saved` semantics (by room id), `RoomClient::{room, agents, list_tasks, task, messages, worklog, post_message, download_artifact_into}`, `member::discover`.
- Produces (on `pub struct App { home, tokens, hosted: HostedRooms, joins: Joins, serve: ServeSupervisor, clients: Mutex<HashMap<RoomId, RoomClient>> }` in `lib.rs`):
  - `list_rooms() -> Vec<RoomSummary>`, `discover_rooms() -> Vec<DiscoveredRoomDto>` (3 s, excludes saved addr:port), `room_detail(room) -> RoomDetail` (members from `HostHandle::members` when host, else derived from agents' `member_name`)
  - `list_threads(room, limit) -> Vec<TaskRow>`, `thread_detail(room, task) -> ThreadDetail` (`elapsed_ms` = last terminal message `at` − `created_at`; `paused = state == Paused`; `waiting_human_question_id` = last `Question` with no later `Answer`, or last `Answer` with `needs_human`)
  - `reply_as_human(room, task, body) -> MessageDto` (posts `PostMessage { from: task.from_agent, kind: Answer, needs_human: false, answered_by: Some(Human) }`; error `이 PC 의 에이전트가 보낸 작업에만 답할 수 있습니다.` when `from_agent` is not one of my agent ids)
  - `resume_thread(room, task)` (host only), `download_artifact(room, id) -> PathBuf` (`~/AgentRoom/받은 파일/`), `preview_artifact(room, id) -> (mime, base64)` (png/jpeg/gif/webp by magic bytes, ≤10 MB else error `미리보기는 10MB 이하 이미지에만 됩니다.`)
  - `activity(limit) -> Vec<ActivityRow>` (all saved rooms; tasks where `from_agent` or `claimed_by` ∈ my agent ids (agents whose `member_id` == saved `member_id`); sorted desc by `created_at`)
- [ ] **Step 1: Failing tests** on a loopback host with two members (sender, worker) driven directly through `RoomClient`: `thread_detail_shows_messages_steps_changes`; `reply_as_human_marks_human`; `reply_rejected_for_foreign_task`; `resume_only_for_host_and_paused` (pause by sending `thread_cap` messages with `HostConfig.thread_cap = 2`); `activity_lists_sent_and_received_only`; `preview_rejects_non_image`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(appcore): room, thread and activity queries`.

### Task 8: Agent settings (runner.toml), claude token, MCP text

**Files:**
- Create: `crates/appcore/src/settings.rs`
- Test: `crates/appcore/tests/settings.rs`

**Interfaces:**
- Consumes: `runner::RunnerConfig::from_toml_str`, `cli::save_claude_token`, `cli::claude_token_saved`, `cli::mcp_config_text`, `mcp::load_or_create_mcp_token`.
- Produces: `load_settings(home, user_home) -> Result<(AgentSettings, Vec<String>), AppError>` (missing file → empty settings, no error); `save_settings(home, user_home, &AgentSettings) -> Result<SaveResult, AppError>` (serialize editable model with `toml`, re-insert the original `[privacy]` table parsed as `toml::Table`, validate with `RunnerConfig::from_toml_str`, keep `runner.toml.bak`, tmp+rename); `mcp_text(home) -> Result<String, AppError>` using `DEFAULT_MCP_PORT`.
- Editable model (R15): `RunnerToml { access: { allow: Vec<String> }, privacy: toml::Table (opaque), agent: Vec<{ name, runtime, command_template: Option<String>, capability: Vec<{ name, workdir: String /* as written, ~ kept */, kind, autonomy, daily_limit, max_concurrent, max_minutes }> }> }` with `#[serde(default)]` everywhere.
- [ ] **Step 1: Failing tests:** `roundtrip_preserves_privacy_and_reports_warnings` (file with `[privacy] extra_deny=["~/x"]`, comments and a missing workdir → load OK; save → file still has `extra_deny = ["~/x"]`, `SaveResult.warnings` contains `작업 폴더`); `save_rejects_unknown_runtime_without_template` (Err contains `command_template`, original file unchanged); `missing_file_is_empty_settings`; `mcp_text_contains_claude_mcp_add` (`claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp`).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(appcore): agent settings, claude token and MCP text`.

### Task 9: Notification decisions and event bridge

**Files:**
- Create: `crates/appcore/src/notify.rs`
- Test: unit tests in `notify.rs`, `crates/appcore/tests/bridge.rs`

**Interfaces:**
- Produces:
  - `pub enum AppEvent { HostEvent { room: RoomId, room_name: String, event: proto::Event }, MemberEvent { room: RoomId, event: proto::Event }, HumanNeeded { task: TaskId } }`
  - `pub struct NotifyCtx { pub self_member_ids: HashSet<MemberId>, pub my_agents: HashSet<AgentId>, pub tasks: HashMap<TaskId, TaskView> }`
  - `pub struct Notice { pub kind: &'static str, pub title: String, pub body: String, pub room: Option<RoomId>, pub task: Option<TaskId> }`
  - `pub struct Decider { seen: HashSet<(&'static str, String)> }` with `fn decide(&mut self, ev: &AppEvent, ctx: &NotifyCtx) -> Option<Notice>` — titles/bodies exactly per spec §6 (task first line truncated to 40 chars + `…`).
  - `App::spawn_bridge(&self, on_notice: Arc<dyn Fn(Notice)+Send+Sync>, on_ui: Arc<dyn Fn(UiEvent)+Send+Sync>)` where `UiEvent = RoomsChanged | MemberPending{room,member_id,name} | ThreadUpdated{room,task}`; feeds host `subscribe()` (with `pending_lister` catch-up on Lagged) and `RoomClient::event_feed` per saved room, re-spawned after `serve` restart.
- [ ] **Step 1: Failing tests:** `member_pending_notifies_host_except_self_join`; `done_and_failed_only_for_my_sent_tasks`; `thread_paused_for_sent_or_claimed`; `needs_human_message_notifies_once`; `dedupes_repeated_events`; bridge test `bridge_emits_member_pending_and_thread_updated` on loopback.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(appcore): notification decisions and event bridge`.

### Task 10: Tauri shell scaffolding (Vite + Svelte + TS), excluded from workspace

**Files:**
- Create: `app/package.json` (scripts: `dev`, `build`, `preview`, `test` = vitest run, `check` = `svelte-check --tsconfig ./tsconfig.json && tsc --noEmit`, `tauri`), `app/vite.config.ts`, `app/svelte.config.js`, `app/tsconfig.json`, `app/index.html`, `app/src/main.ts`, `app/src/App.svelte`, `app/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json,icons/*,src/main.rs,src/lib.rs}`
- Modify: root `Cargo.toml` add `exclude = ["app/src-tauri"]`; `.gitignore` add `app/node_modules`, `app/dist`, `app/src-tauri/target`
- Test: `app/src/App.test.ts`

**Interfaces:**
- Produces: `app/src-tauri` crate `agent-room-app` depending on `appcore = { path = "../../crates/appcore" }`, `tauri = { version = "2", features = ["tray-icon"] }`, `tauri-plugin-notification = "2"`, `tauri-plugin-autostart = "2"`, `tauri-plugin-dialog = "2"`. `tauri.conf.json`: `productName "Agent Room"`, `identifier "dev.agentroom.app"`, one window `main` (`visible: false`, 1040×700, min 820×560, title `Agent Room`), CSP from Global Constraints, `bundle.targets ["app","dmg"]`, `bundle.macOS.signingIdentity "-"`, `bundle.macOS.minimumSystemVersion "12.0"`.
- [ ] **Step 1:** `cd app && npm install -D @tauri-apps/cli@^2 vite svelte@^5 @sveltejs/vite-plugin-svelte typescript svelte-check vitest jsdom @testing-library/svelte && npm install @tauri-apps/api@^2 @tauri-apps/plugin-notification @tauri-apps/plugin-autostart @tauri-apps/plugin-dialog`.
- [ ] **Step 2: Failing test** `App.test.ts`: renders sidebar items `방`, `활동 기록`, `내 에이전트`.
- [ ] **Step 3:** Minimal `App.svelte`; `src-tauri/src/lib.rs` `run()` builds with the three plugins and `generate_context!()`.
- [ ] **Step 4:** `npm test && npm run check && npm run build` PASS; `cd src-tauri && cargo build` PASS; root `cargo test --workspace` still PASS.
- [ ] **Step 5:** Commit `feat(app): Tauri v2 + Svelte shell scaffolding`.

### Task 11: Shell wiring — IPC commands, events, tray, close-to-hide, quit warning, autostart, notifications

**Files:**
- Create: `app/src-tauri/src/{commands.rs,tray.rs}`
- Modify: `app/src-tauri/src/lib.rs`
- Test: `crates/appcore/src/lib.rs` unit `quit_warning_text` (pure fn `appcore::quit_warning(hosted: usize) -> Option<String>`; `0 → None`, `2 → "이 PC가 방장인 방 2개가 멈춥니다. 종료할까요?"`), tray label fn `appcore::tray_room_label(&RoomSummary) -> String` (`"{name} · 연결됨|연결 끊김|연결 중"`)

**Interfaces:**
- Consumes: every `App` method from Tasks 4–9.
- Produces: one `#[tauri::command] async fn` per row of spec §3 with the same snake_case name and argument names, each `-> Result<T, appcore::AppError>`; event names `rooms-changed`, `join-progress`, `member-pending`, `thread-updated`, `serve-line`; a `navigate` event `{ route: string }` emitted when a tray room item or notification is clicked.
- Behaviour (APIs verified via Context7 for Tauri v2):
  - Setup: `app.manage(Arc<App>)`; `tauri::async_runtime::spawn` → `hosted.reopen_all()`, `serve.start()`, `spawn_bridge(...)`. `#[cfg(target_os="macos")] app.set_activation_policy(tauri::ActivationPolicy::Accessory)`.
  - Tray: `TrayIconBuilder::with_id("main").icon(...).icon_as_template(true).menu(&menu).show_menu_on_left_click(true).on_menu_event(|app, ev| match ev.id().as_ref() { "open" => show_main(app), "autostart" => toggle, "quit" => quit_flow(app), id if id.starts_with("room:") => { show_main; emit navigate } , _ => {} })`. Rebuild the menu on `rooms-changed` via `tray.set_menu(...)`.
  - Close: `window.on_window_event(|w, e| if let WindowEvent::CloseRequested { api, .. } = e { api.prevent_close(); w.hide(); set Accessory })`; `show_main` sets `Regular`, `show()`, `set_focus()`.
  - Keep resident: `.build(ctx)?.run(|h, e| if let RunEvent::ExitRequested { api, code: None, .. } = e { api.prevent_exit() })`.
  - Quit: `quit_warning(count)` → `app.dialog().message(text).title("Agent Room").kind(MessageDialogKind::Warning).buttons(MessageDialogButtons::OkCancelCustom("종료".into(), "취소".into())).show(move |ok| ...)`; on ok: `serve.stop().await; hosted.shutdown_all().await; app.exit(0)`.
  - Autostart: `tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None)`; `set_autostart` → `app.autolaunch().enable()/disable()`; menu check item reflects `is_enabled()`.
  - Notifications: `app.notification().builder().title(&n.title).body(&n.body).show()`; also emit `navigate`.
- [ ] **Step 1:** Failing unit tests for `quit_warning` and `tray_room_label` (`cargo test -p appcore`).
- [ ] **Step 2:** Implement pure fns; PASS.
- [ ] **Step 3:** Implement shell wiring; `cd app/src-tauri && cargo clippy -- -D warnings` PASS.
- [ ] **Step 4:** Manual smoke: `cd app && npm run tauri dev` → tray icon appears, no Dock icon, window opens from tray, close hides, quit with no hosted rooms exits without dialog. Record result in the task report.
- [ ] **Step 5:** Commit `feat(app): IPC commands, tray, close-to-hide, quit warning, autostart, notifications`.

### Task 12: Frontend IPC layer and mock mode

**Files:**
- Create: `app/src/lib/types.ts` (mirror of Task 3 DTOs, camelCase), `app/src/lib/ipc.ts`, `app/src/lib/mock.ts`, `app/src/lib/router.ts`
- Test: `app/src/lib/ipc.test.ts`

**Interfaces:**
- Produces: `ipc` object with one async fn per command (camelCase names, e.g. `ipc.createRoom(name, maxAutonomy, scopeRules)`), `onEvent(name, cb) -> unsubscribe`; when `import.meta.env.VITE_MOCK_IPC === "1"` or `window.__TAURI_INTERNALS__` is absent, calls route to `mock.ts` (fixture: 2 joined rooms, one hosted with 1 pending member; 1 discovered room; 4 threads covering queued/claimed/done with changes+usage/paused with a needs-human question; settings with one Claude agent and two capabilities). `router.ts`: Svelte store `route` with variants `rooms | createRoom | joinRoom | room/{id} | thread/{roomId}/{taskId} | agents | activity`.
- [ ] **Step 1: Failing tests:** `uses mock without tauri`; `network notices are the engine strings` (mock `networkNotice("create")` equals the exact Create string); `AppError surfaces message`.
- [ ] **Step 2–4:** `npm test` FAIL → implement → PASS; `npm run check` PASS.
- [ ] **Step 5:** Commit `feat(app): typed IPC layer with mock mode`.

### Task 13: Layout shell and design tokens

**Files:**
- Create: `app/src/styles/tokens.css`, `app/src/components/{Sidebar.svelte,Icon.svelte,Button.svelte,Field.svelte,Notice.svelte,EmptyState.svelte}`
- Modify: `app/src/App.svelte`
- Test: `app/src/components/Sidebar.test.ts`

**Interfaces:**
- Produces: CSS variables `--bg, --bg-sidebar, --text, --text-secondary, --separator, --accent, --danger, --radius (6px)`, light + `@media (prefers-color-scheme: dark)`; font stack `-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif`, base 13px. `Icon` takes `name: "room"|"activity"|"agent"|"plus"|"join"|"copy"|"download"|"check"|"x"` (inline SVG, 16px, `currentColor`). `Notice` renders an info line (used for network notices).
- [ ] **Step 1: Failing test:** Sidebar shows joined rooms with `방장` badge for hosted ones and highlights the active route.
- [ ] **Step 2–4:** FAIL → implement → PASS; `npm run check`.
- [ ] **Step 5:** Commit `feat(app): layout shell and design tokens`.

### Task 14: 방 목록 / 방 만들기 / 방 참여 screens

**Files:**
- Create: `app/src/screens/{RoomList.svelte,CreateRoom.svelte,JoinRoom.svelte}`
- Test: `app/src/screens/rooms.test.ts`

- [ ] **Step 1: Failing tests:** RoomList shows `참여한 방` and `같은 네트워크에서 찾은 방` sections, empty state copy `아직 참여한 방이 없습니다.`; CreateRoom shows Create network notice, validates empty name (`방 이름을 입력해 주세요.`), autonomy help `A: PR 까지, B: 머지까지, C: 배포까지. 지금 버전은 A 단계만 실행합니다.`, after submit shows invite + copy button + `한 번만 쓸 수 있고 24시간 동안 유효합니다.`; JoinRoom shows Join notice, then `방장이 승인할 때까지 기다립니다…` with `취소`, on `connect_failed` shows the ConnectFailed notice, on `rejected` shows `방장이 참여를 거절했습니다.`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `npm run check`.
- [ ] **Step 5:** Commit `feat(app): room list, create and join screens`.

### Task 15: 방 상세 screen

**Files:**
- Create: `app/src/screens/RoomDetail.svelte`, `app/src/components/{MemberList.svelte,AgentList.svelte,ScopeEditor.svelte,PendingList.svelte}`
- Test: `app/src/screens/roomDetail.test.ts`

- [ ] **Step 1: Failing tests:** non-host sees members/agents/capabilities/status but no `승인`, `거절`, `규칙 추가`, `새 초대 코드`; host sees pending list with both buttons calling `approveMember`/`rejectMember`; scope editor rejects via AppError message inline; `새 초대 코드` shows code; empty scope shows `제한 없음 (모든 저장소와 폴더 허용)`; thread list rows link to thread route.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(app): room detail screen`.

### Task 16: 스레드 screen

**Files:**
- Create: `app/src/screens/Thread.svelte`, `app/src/components/{MessageList.svelte,StepList.svelte,ChangesView.svelte,ResultView.svelte,HumanReply.svelte}`
- Test: `app/src/screens/thread.test.ts`

- [ ] **Step 1: Failing tests:** tabs `대화`, `작업 내역`, `변경 내용`, `결과`; answers show `AI 자동 답변` / `사람` marks; `HumanReply` appears only when `waitingHumanQuestionId` set, sends `replyAsHuman`; `.patch 내려받기` calls `downloadArtifact` and shows `저장했습니다: {path}`; result tab shows `걸린 시간 {m}분 {s}초` and usage text and an `<img>` with `data:` src for image attachments; paused thread shows `이어가기` for host and `방장이 이어갈 수 있습니다.` for others; refreshes on `thread-updated` for the same task.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat(app): thread screen`.

### Task 17: 내 에이전트 settings and 활동 기록 screens

**Files:**
- Create: `app/src/screens/{Agents.svelte,Activity.svelte}`, `app/src/components/{CapabilityEditor.svelte,ClaudeTokenBox.svelte,McpBox.svelte}`
- Test: `app/src/screens/agents.test.ts`, `app/src/screens/activity.test.ts`

- [ ] **Step 1: Failing tests:** AI select options `Claude Code` (`claude`), `Codex` (`codex`); choosing Codex with a `lending` capability shows the engine warning after save; folder picker uses `@tauri-apps/plugin-dialog` `open({ directory: true })` (mocked); save shows returned warnings list; ClaudeTokenBox shows `저장됨`/`저장되지 않음`, input is `type="password"`, clears after save, guidance includes `claude setup-token`; McpBox shows `mcpConfigText` in a `<pre>` with copy button; secret note `토큰, 비밀번호, .env 같은 비밀 값은 AI 에게 넘기지 않습니다.`; branch note `A 단계는 PR 까지만 만듭니다. 저장소 기본 브랜치에 보호 규칙을 걸어 두세요.`; autostart toggle `로그인 시 자동 실행` calls `setAutostart`; serve lines list under `실행 기록`. Activity lists rows newest first with room name, direction `보냄`/`받음`, state label, and navigates to thread.
- [ ] **Step 2–4:** FAIL → implement → PASS; `npm run check`.
- [ ] **Step 5:** Commit `feat(app): agent settings and activity screens`.

### Task 18: Packaging and docs

**Files:**
- Modify: `app/src-tauri/tauri.conf.json` (icons, bundle), `README.md` (section `데스크톱 앱`: build, first open via 우클릭 → 열기, `xattr -dr com.apple.quarantine "/Applications/Agent Room.app"` as alternative, CLI/app concurrent hosting conflict note from R4), `docs/manual-checks.md` (new section: tray, close hides, quit warning with 1 hosted room, notification on join request, autostart toggle survives relogin, sandbox still active: run a task and confirm `sandbox-exec` in `ps`)
- [ ] **Step 1:** `cd app && npm run tauri build -- --bundles app,dmg` (run in background).
- [ ] **Step 2:** Verify: `codesign -dv "app/src-tauri/target/release/bundle/macos/Agent Room.app" 2>&1 | grep -E "Signature=adhoc"`; `ls app/src-tauri/target/release/bundle/dmg/*.dmg`.
- [ ] **Step 3:** Commit `build(app): ad-hoc signed .app/.dmg and Gatekeeper docs`.

### Task 19: Screenshot script (mock mode)

**Files:**
- Create: `scripts/app-shots.mjs`; Modify: `app/package.json` (`"shots": "vite build --mode mock && node ../scripts/app-shots.mjs"`)
- Behaviour: starts `vite preview --port 4318 --strictPort`, launches `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --headless=new --mute-audio --window-size=1040,700 --force-device-scale-factor=2`, visits each route via `#/route` hash for light and dark (`--force-dark-mode` second pass), writes `<tmp>/agent-room-app-shots/<route>-<light|dark>.png`, then kills Chrome and preview it started (by PID).
- [ ] **Step 1:** `cd app && npm run shots`; Expected: 14 PNGs (7 routes × 2) exist, each > 20 KB.
- [ ] **Step 2:** Look at every PNG; fix layout issues (overflow, cut Korean text, emoji, boxed cards) in the owning screen task's files.
- [ ] **Step 3:** Commit `chore(app): mock-mode screenshot script`.

### Task 20: Final verification

- [ ] `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace` PASS.
- [ ] `cd app && npm test && npm run check && npm run build` PASS; `cd app/src-tauri && cargo clippy -- -D warnings` PASS.
- [ ] `grep -rnP "[\x{1F300}-\x{1FAFF}\x{2600}-\x{27BF}]" app/src crates/appcore` → no matches (no emoji).
- [ ] `grep -rn "TODO\|todo!\|unimplemented!\|\.skip\|\.only" crates/appcore app/src app/src-tauri/src` → no matches.
- [ ] Manual checks from Task 18 section run against the built `.app`; results noted.
- [ ] Update ledger Progress; commit `docs: desktop app verification`.
