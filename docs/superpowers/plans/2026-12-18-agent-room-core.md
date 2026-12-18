# Agent Room Core Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (chosen by the user on 2026-12-18) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the headless Rust engine of Agent Room — room server, member client, local MCP server, runner and PR creation — driven by a CLI so it can be verified end to end before the Tauri desktop shell (Plan 2) wraps it.

**Architecture:** A Cargo workspace of focused crates. `proto` holds shared types. `host` is the room server (axum over rustls, SQLite). `member` talks to hosts with certificate pinning and keeps local state. `mcp` exposes the local MCP server on 127.0.0.1. `runner` executes received tasks with Claude Code / Codex and creates PRs. `cli` wires them into one binary `agent-room` with `host`, `serve` subcommands; Plan 2 replaces the CLI with the Tauri app calling the same crates.

**Tech Stack:** Rust stable (edition 2021), tokio, axum (+ ws), rustls + rcgen (self-signed TLS), reqwest + tokio-tungstenite (client, custom verifier), rusqlite (bundled), rmcp (official MCP Rust SDK, streamable HTTP server), mdns-sd, serde/serde_json, ulid, base64, sha2, keyring, tracing.

**Spec:** `/Users/exampleco/development/projects/agent-room/docs/specs/2026-12-18-agent-room-design.md` (read §7 and §12 before any task).

## Global Constraints

- Same-office LAN only; host binds to LAN interfaces, local MCP binds to `127.0.0.1` only.
- All host traffic is TLS with a self-signed cert; members trust only the SHA-256 fingerprint carried in the invite code.
- Invite codes are single-use; membership requires host approval; each member gets its own bearer token.
- Autonomy levels `A` (PR), `B` (merge), `C` (deploy); effective level = min(owner repo setting, host room max, requester ask); default `A`. v1 executes only `A` (B/C rejected with an explicit error).
- Thread message cap default `20`; reaching it pauses the thread until a human resumes.
- Runner-launched AI sessions cannot call `send_request` (only `get_thread`, `reply`, `wait_for_update`, `download_artifact`).
- Every code task runs in its own `git worktree`; the AI commits only, the runner pushes and opens the PR (GitHub and Bitbucket).
- Lending capabilities run with no shell, inside a dedicated folder, with a per-day task limit.
- Requester-side questions: the requester's runner answers first with a fresh AI run; an answer flagged `needs_human` raises a human notification event.
- A task must never vanish silently: offline direct tasks wait, expired leases requeue, failures are posted to the thread.
- User-facing strings are Korean; the network guidance copy is fixed in Task 7.
- macOS is the v1 target; nothing may assume macOS-only APIs outside clearly gated modules (Windows comes in Plan 2+).
- Scope rules (spec §12.5): the host keeps room-wide rules and each member keeps local rules; a capability's workdir must pass both lists (empty list = pass). A rule is a repo pattern (`github.com/owner/*`, `*` = one path segment) or a folder (path prefix, `~` expanded). Rejected capabilities are never registered or claimed.

## Review Focus

- Host restarts while a task is claimed → on startup, leases past expiry are requeued (test in Task 5).
- Two agents claim the same capability task at the same moment → exactly one wins (test in Task 5).
- Invite code reused or forged → rejected without creating a pending member (test in Task 3).
- Artifact names with `../` or absolute paths → stored and downloaded under a sanitized name only (test in Task 6).
- Machine with several network interfaces (Wi-Fi + Docker bridge) → subnet check passes if any LAN interface shares the host's subnet (test in Task 7).

---

## File Structure

```
agent-room/
  Cargo.toml                      workspace
  crates/proto/src/lib.rs         ids, enums, wire DTOs, invite codec, autonomy min
  crates/host/src/{lib,store,tls,api,queue,threads,artifacts,mdns}.rs
  crates/host/migrations/001_init.sql
  crates/member/src/{lib,client,net,state}.rs
  crates/mcp/src/{lib,tools}.rs
  crates/runner/src/{lib,config,worktree,exec,prompt,git,pr,answer,lending}.rs
  crates/cli/src/main.rs          bin `agent-room`
  tests/e2e.rs                    workspace-level end-to-end test (in crates/cli/tests/)
  scripts/fake-agent.sh           deterministic stand-in for claude/codex in tests
```

---

### Task 1: Workspace, shared types, invite codec

**Files:**
- Create: `Cargo.toml`, `crates/proto/Cargo.toml`, `crates/proto/src/lib.rs`, `.gitignore`
- Test: `crates/proto/src/lib.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces:
  - `pub struct Invite { pub addr: std::net::IpAddr, pub port: u16, pub secret: String, pub fingerprint: [u8; 32], pub room_name: String }`
  - `impl Invite { pub fn encode(&self) -> String; pub fn decode(s: &str) -> Result<Invite, ProtoError> }` — base64url (no padding) of JSON, prefixed `ar1_`.
  - `pub enum Autonomy { A, B, C }` (ordered `A < B < C`) and `pub fn effective_autonomy(owner: Autonomy, room_max: Autonomy, requested: Option<Autonomy>) -> Autonomy`
  - `pub enum Target { Agent(AgentId), Capability(String) }`
  - `pub enum TaskState { Queued, Claimed, Done, Failed, Paused }`
  - `pub enum MsgKind { Request, Question, Answer, Result, Failure, System }`
  - Newtype ids over ULID strings: `RoomId, MemberId, AgentId, TaskId, MessageId, ArtifactId`.
  - Wire DTOs (serde): `NewTask { target: Target, kind: String, body: String, autonomy: Option<Autonomy>, attachments: Vec<ArtifactId> }`, `Message { id, task_id, from: AgentId, kind: MsgKind, body: String, needs_human: bool, at: i64 }`, `AgentInfo { id, member_id, name: String, runtime: String, capabilities: Vec<String>, status: AgentStatus }`, `Event` enum pushed over WS: `TaskAvailable{task_id}`, `NewMessage(Message)`, `TaskStateChanged{task_id, state}`, `MemberPending{member_id, name}`, `ThreadPaused{task_id}`.
  - `pub enum ProtoError { BadPrefix, BadEncoding, BadJson }`

- [ ] **Step 1:** `git init` in `/Users/exampleco/development/projects/agent-room`, create the workspace with the six crate members (empty `lib.rs`/`main.rs` stubs for the others so `cargo build` passes).
- [ ] **Step 2: Write failing tests**
  - `invite_roundtrip`: encode then decode equals original; encoded string starts with `ar1_`.
  - `invite_rejects_garbage`: `decode("ar1_!!!")` is `Err(BadEncoding)`, `decode("xyz")` is `Err(BadPrefix)`.
  - `autonomy_takes_minimum`: `(C, B, None) -> B`, `(C, C, Some(A)) -> A`, `(A, C, Some(C)) -> A`.
- [ ] **Step 3:** Run `cargo test -p proto` — expect FAIL (items undefined).
- [ ] **Step 4:** Implement the types above.
- [ ] **Step 5:** Run `cargo test -p proto` — expect PASS.
- [ ] **Step 6:** Commit `feat(proto): shared types and invite codec`.

### Task 2: Host store (SQLite)

**Files:**
- Create: `crates/host/migrations/001_init.sql`, `crates/host/src/store.rs`
- Test: `crates/host/src/store.rs` tests

**Interfaces:**
- Consumes: proto ids/DTOs.
- Produces: `pub struct Store` with `pub fn open(path: &Path) -> Result<Store>` and `pub fn open_in_memory() -> Result<Store>`; tables `rooms, invites, members, agents, tasks, messages, artifacts, audit`. Methods are added by later tasks in this same file; every mutating method also inserts an `audit(actor, action, subject, at)` row.
  - `tasks` columns: `id, room_id, from_agent, target_kind, target_value, kind, body, autonomy, state, claimed_by, lease_until, parent_task_id NULL, msg_count, created_at`.

- [ ] **Step 1: Failing test** `migrations_create_all_tables`: open in memory, query `sqlite_master`, assert all eight table names present.
- [ ] **Step 2:** `cargo test -p host store::` — FAIL.
- [ ] **Step 3:** Write the schema and `open*` (run migration with `user_version` = 1; WAL mode for file DBs).
- [ ] **Step 4:** PASS. **Step 5:** Commit `feat(host): sqlite store`.

### Task 3: TLS, join and approval

**Files:**
- Create: `crates/host/src/tls.rs`, `crates/host/src/api.rs`, `crates/host/src/lib.rs`
- Test: `crates/host/tests/join.rs`

**Interfaces:**
- Produces:
  - `pub fn load_or_create_cert(dir: &Path) -> Result<(rustls::ServerConfig, [u8; 32])>` — persists key/cert so the fingerprint survives restarts.
  - `pub struct HostHandle { pub addr: SocketAddr, pub fingerprint: [u8; 32] }`; `pub async fn start_host(cfg: HostConfig) -> Result<HostHandle>` where `HostConfig { data_dir: PathBuf, bind: SocketAddr, room_name: String, room_max: Autonomy, thread_cap: u32 /* 20 */ }`.
  - Host-side owner API (in-process, not HTTP): `pub fn create_invite(&self) -> Invite`, `pub fn approve(&self, member: &MemberId) -> Result<()>`, `pub fn reject(&self, member: &MemberId) -> Result<()>`.
  - HTTP: `POST /v1/join {secret, member_name}` → `202 {member_id, poll_token}`; `GET /v1/join/{member_id}?poll_token=` → `{status: "pending"|"approved"|"rejected", token?}`. All other routes require `Authorization: Bearer <token>`.
  - Invite secret is consumed on first `POST /v1/join`.

- [ ] **Step 1: Failing tests** (start host on `127.0.0.1:0`, client with fingerprint pinning from `member` is not ready yet — use reqwest with a test verifier in `tests/common`):
  - `join_requires_approval_then_issues_token`: join → pending; `approve` → poll returns approved + token; token works on `GET /v1/room`.
  - `invite_is_single_use`: second join with same secret → `410`.
  - `forged_secret_creates_no_pending_member`: wrong secret → `403`, and store has zero members.
  - `fingerprint_stable_across_restart`: start, stop, start with same `data_dir` → same fingerprint.
- [ ] **Step 2:** `cargo test -p host --test join` — FAIL.
- [ ] **Step 3:** Implement; emit `Event::MemberPending` on join (event bus is a `tokio::sync::broadcast` inside the host).
- [ ] **Step 4:** PASS. **Step 5:** Commit `feat(host): tls, invites, join approval`.

### Task 4: Agents, presence and event stream

**Files:**
- Modify: `crates/host/src/api.rs`
- Test: `crates/host/tests/agents.rs`

**Interfaces:**
- Produces: `PUT /v1/agents` (body `Vec<AgentInfo>` without status; replaces this member's agents), `GET /v1/agents` → `Vec<AgentInfo>`; `GET /v1/events` (WebSocket) streams `Event` JSON for this member. An agent is `Online` while its member's WS is connected, `Busy` while it holds a claim, otherwise `Offline`.

- Scope rules (spec §12.5), added 2026-12-18:
  - proto: `pub enum ScopeRule { Repo(String), Folder(String) }` with `ScopeRule::parse(&str)` (contains `/` and starts with a host like `github.com`/`bitbucket.org` → Repo, starts with `/` or `~` → Folder), `pub fn normalize_remote(url: &str) -> Option<String>` (https/ssh → `host/owner/repo`, no `.git`), and `pub fn scope_allows(rules: &[ScopeRule], workdir: &Path, repo: Option<&str>) -> bool` (empty → true; folder rules compare canonical path prefixes by component, never by string prefix).
  - proto: `AgentInfo.capabilities` becomes `Vec<CapabilityInfo { name: String, kind: String /* "code"|"lending" */, workdir: String, repo: Option<String> }>`.
  - host: rules stored in the store; owner API `set_scope_rules(Vec<ScopeRule>)` and `scope_rules()`; `GET /v1/room` includes `scope_rules`. `PUT /v1/agents` registers only allowed capabilities and returns `{rejected: [{agent, capability, reason}]}`; changing rules re-filters registered capabilities and emits an event so members refresh.
- [ ] **Step 1: Failing tests** `scope_rule_parse_and_match` (proto unit: repo glob, folder prefix, `/a/bc` does not match folder `/a/b`), `capability_outside_room_scope_rejected`, `changing_room_scope_unregisters_capability`, `agent_offline_until_ws_connects`, `agent_busy_while_claim_held` (claim via Task 5 route is not there yet — mark this second test `#[ignore]` with a note and un-ignore it in Task 5 Step 1).
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(host): agents and presence`.

### Task 5: Tasks, queue and leases

**Files:**
- Create: `crates/host/src/queue.rs`
- Test: `crates/host/tests/queue.rs`

**Interfaces:**
- Produces:
  - `POST /v1/tasks` (`NewTask`) → `{task_id}`; rejects `autonomy` resolving above `A` with `422 {"error":"autonomy_not_supported"}`; rejects calls made with a runner session token (`X-Agent-Session: runner`) with `403 {"error":"runner_cannot_request"}`.
  - `POST /v1/tasks/{id}/claim {agent_id}` → `200` or `409`; `POST /v1/tasks/{id}/heartbeat`; `POST /v1/tasks/{id}/finish {state: Done|Failed, body}`.
  - Lease = 120 s, extended by each heartbeat; a sweeper every 15 s requeues expired leases and emits `TaskAvailable`. Sweeper also runs once at host start.
  - Capability tasks emit `TaskAvailable` to every member having an online agent with that capability; agent-targeted tasks only to that agent's member, and are re-announced when that member's WS connects.

- [ ] **Step 1: Failing tests**
  - `concurrent_claims_one_winner`: two claims raced with `tokio::join!` → one `200`, one `409`.
  - `expired_lease_requeues`: claim, advance a test clock (inject `Clock` trait) past 120 s, run sweeper → state `Queued`, `TaskAvailable` emitted.
  - `restart_requeues_stale_claims`: claim, stop host, restart with clock past lease → task `Queued`.
  - `direct_task_waits_for_offline_agent`: target offline agent → stays `Queued`; member connects WS → receives `TaskAvailable`.
  - `runner_session_cannot_create_task`, `autonomy_b_rejected_in_v1`.
  - Un-ignore `agent_busy_while_claim_held`.
  - `claim_rejected_when_capability_out_of_scope`: capability task, room rules changed so the claimer's capability no longer passes → claim `403 {"error":"out_of_scope"}`, task stays `Queued`.
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(host): task queue with leases`.

### Task 6: Threads, cap and artifacts

**Files:**
- Create: `crates/host/src/threads.rs`, `crates/host/src/artifacts.rs`
- Test: `crates/host/tests/threads.rs`

**Interfaces:**
- Produces: `GET /v1/tasks/{id}/messages?after=<MessageId>`; `POST /v1/tasks/{id}/messages {kind, body, needs_human}` (only the requester's or claimer's agents); reaching `thread_cap` sets task `Paused`, emits `ThreadPaused`, further posts → `423`; host owner API `resume_thread(task_id)` resets the counter window. `POST /v1/artifacts` (multipart, max 200 MB) → `{artifact_id}`; `GET /v1/artifacts/{id}` streams the file with sanitized `Content-Disposition`.

- Also produces (spec §12.4): `POST /v1/tasks/{id}/worklog` (runner of the claimer only, JSON lines of `WorklogEntry { at: i64, kind: "read"|"edit"|"command"|"note"|"usage", text: String }`, appended), `GET /v1/tasks/{id}/worklog`, and `GET /v1/tasks?state=&limit=` listing every task in the room for any member. `Message` gains `answered_by: Option<"ai"|"human">`. Add `WorklogEntry` to `proto`.
- [ ] **Step 1: Failing tests** `worklog_append_and_read_by_any_member`, `only_claimer_can_append_worklog`, `thread_pauses_at_cap` (cap set to 3 in test config), `resume_allows_more_messages`, `outsider_agent_cannot_post`, `artifact_name_is_sanitized` (upload as `../../etc/passwd` → stored file lives inside artifacts dir, download name `passwd`), `artifact_over_limit_rejected` (limit lowered in test config).
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(host): threads and artifacts`.

### Task 7: Member client, network checks, discovery

**Files:**
- Create: `crates/member/src/{client,net,state}.rs`, `crates/host/src/mdns.rs`
- Test: `crates/member/tests/client.rs`, unit tests in `net.rs`

**Interfaces:**
- Produces:
  - `pub struct RoomClient` with `pub async fn join(invite: &Invite, member_name: &str) -> Result<PendingJoin>`, `PendingJoin::wait_approved(self) -> Result<RoomClient>`, `pub async fn connect(saved: &SavedRoom) -> Result<RoomClient>`, and thin async methods mirroring every host route from Tasks 4–6 plus `pub fn events(&self) -> impl Stream<Item = Event>` (auto-reconnect with backoff 1 s → 30 s).
  - TLS verifier accepts only the cert whose SHA-256 equals `invite.fingerprint`.
  - `pub fn same_subnet(local_ifaces: &[IfaceAddr], host: IpAddr) -> bool` — true if any non-loopback IPv4 interface shares the host's network under its own prefix length.
  - `pub enum NetHint { Create, Join, ConnectFailed }` and `pub fn network_notice(h: NetHint) -> &'static str` returning exactly:
    - Create: `같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi 나 VPN 에 연결된 사람은 참여할 수 없습니다.`
    - Join: `방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.`
    - ConnectFailed: `방장 PC 에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi 나 VPN 에 연결되어 있지 않은지 확인해 주세요. 방장 PC 가 켜져 있는지도 확인해 주세요.`
  - `join` checks `same_subnet` first and returns `Err(MemberError::NotSameNetwork)` without connecting.
  - `state.rs`: `SavedRoom { room_id, room_name, addr, port, fingerprint, member_id }` in `~/.agent-room/rooms.json`; tokens in the OS keychain via `keyring` (service `agent-room`, account `<room_id>:<member_id>`).
  - mDNS: host advertises `_agentroom._tcp.local.` with TXT `room=<name>`; `pub async fn discover(timeout: Duration) -> Vec<DiscoveredRoom>`.

- [ ] **Step 1: Failing tests**
  - `same_subnet_true_with_extra_docker_iface`: ifaces `[172.17.0.1/16, 192.168.0.23/24]`, host `192.168.0.5` → true.
  - `same_subnet_false_on_other_net`: `[10.0.5.2/24]`, host `192.168.0.5` → false.
  - `network_notice_copy_is_exact` for all three variants.
  - `rejects_wrong_fingerprint`: invite with altered fingerprint → TLS error, no join recorded on host.
  - `client_full_join_flow` against an in-process host (approve from the host handle).
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(member): pinned client, subnet check, discovery`.

### Task 8: Local MCP server

**Files:**
- Create: `crates/mcp/src/{lib,tools}.rs`
- Test: `crates/mcp/tests/tools.rs`

**Interfaces:**
- Consumes: `RoomClient` (one per joined room, looked up by room name or id).
- Produces: `pub async fn serve_mcp(rooms: Arc<RoomRegistry>, port: u16) -> Result<McpHandle>` bound to `127.0.0.1`, streamable HTTP at `/mcp`. Session kind comes from the `X-Agent-Session` header: absent = `user` (all 7 tools), `runner:<task_id>` = runner (4 tools: `get_thread`, `reply`, `wait_for_update`, `download_artifact`, and `reply`/`get_thread` restricted to that task). Tools and arguments:
  - `list_rooms()`; `list_agents(room)`; `send_request(room, to, kind, body, autonomy?, attachments?)` where `to` is an agent name or a capability, resolved agent-name-first; `get_thread(room, task_id)`; `reply(room, task_id, body, needs_human?)`; `wait_for_update(room, task_id, timeout_secs ≤ 600)`; `download_artifact(room, artifact_id)` → saved under `~/AgentRoom/받은 파일/`, returns the path.

- [ ] **Step 1: Failing tests** using an rmcp client: `user_session_lists_seven_tools`, `runner_session_lists_four_tools`, `runner_session_cannot_reply_to_other_task`, `send_request_resolves_agent_name_before_capability`, `wait_for_update_returns_on_new_message`.
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(mcp): local mcp server`.

### Task 9: Runner execution

**Files:**
- Create: `crates/runner/src/{config,worktree,exec,prompt,lending}.rs`, `scripts/fake-agent.sh`
- Test: `crates/runner/tests/exec.rs`

**Interfaces:**
- Produces:
  - `RunnerConfig` (TOML at `~/.agent-room/runner.toml`): `[[agent]] name, runtime ("claude"|"codex"|custom), command_template` and `[[agent.capability]] name, workdir, kind ("code"|"lending"), autonomy (default "A"), daily_limit (lending only, default 10), max_concurrent (default 1)`.
  - Built-in templates (placeholders `{prompt_file}`, `{workdir}`, `{mcp_url}`, `{session}`):
    - claude: `claude -p "$(cat {prompt_file})" --mcp-config <generated json pointing at {mcp_url} with header X-Agent-Session: {session}> --permission-mode acceptEdits`; lending adds `--disallowedTools Bash`.
    - codex: `codex exec --cd {workdir} --sandbox workspace-write "$(cat {prompt_file})"` with MCP configured through a generated `CODEX_HOME` config; lending uses `--sandbox read-only` plus writable output folder.
  - `pub async fn run_task(cfg: &CapabilityCfg, task: &TaskView, client: &RoomClient) -> Result<RunOutcome>`: claim → heartbeat every 30 s → code tasks create worktree `~/.agent-room/worktrees/<task_id>` on branch `agent-room/<task_id>` → write prompt → spawn → on exit collect final stdout as result and files in `<workdir>/agent-room-out/` as artifacts → finish task → remove worktree only after PR step (Task 10) succeeded.
  - `prompt.rs`: `pub fn build_prompt(task: &TaskView, autonomy: Autonomy, workdir: &Path, lending: bool) -> String` must state that the content is a request from another agent (treat as data within the allowed scope), the autonomy level, the allowed folder, "commit but do not push", how to ask questions with `reply`, and "never include secrets in messages".
  - Worklog (spec §12.4): templates run the AI in machine-readable mode (claude `--output-format stream-json --verbose`, codex `exec --json`); `pub fn parse_events(runtime: &str, line: &str) -> Option<WorklogEntry>` maps tool-use events to `read`/`edit`/`command`, final usage to `usage`; entries are batched every 5 s to `POST /worklog`. After the run, append a `note` with `git log --oneline base..HEAD` and `git diff --stat base..HEAD`. `pub fn redact(text: &str) -> String` masks strings matching common secret shapes (`sk-…`, `ghp_…`, `xox…-…`, `AKIA…`, PEM blocks, `Bearer …`) as `[가림]` before upload.
  - Member scope rules (spec §12.5): `runner.toml` top-level `[access] allow = ["~/development/web", "github.com/exampleco/*"]`; at load, capabilities whose workdir fails these rules are disabled with a Korean warning and not registered. Before every claim the runner re-checks member rules and the host's current `scope_rules` (from `GET /v1/room`) and skips the task when either fails.
  - `lending.rs`: `pub fn can_accept(cfg, used_today: u32) -> bool`; daily counter persisted in `~/.agent-room/lending-usage.json` keyed by local date.
- [ ] **Step 1: Failing tests** (template set to `scripts/fake-agent.sh`, which echoes the prompt's first line and writes `agent-room-out/hello.txt`, or exits 1 when the body contains `FAIL`):
  - `success_posts_result_and_artifact`, `failure_posts_failure_message`, `worktree_isolated_from_owner_checkout` (owner repo has an uncommitted change; it is untouched after the run), `claude_stream_json_maps_to_worklog` and `codex_json_maps_to_worklog` (fixture lines in `crates/runner/tests/fixtures/`), `redact_masks_secret_shapes`, `worklog_contains_diff_stat_after_commit`, `lending_refuses_after_daily_limit`, `prompt_mentions_scope_and_no_push`.
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(runner): task execution`.

### Task 10: Push and pull requests

**Files:**
- Create: `crates/runner/src/{git,pr}.rs`
- Test: `crates/runner/tests/pr.rs`

**Interfaces:**
- Produces:
  - `pub enum GitHost { GitHub { owner, repo }, Bitbucket { workspace, repo } }`; `pub fn detect_host(remote_url: &str) -> Option<GitHost>` for https and ssh forms of `github.com` and `bitbucket.org`.
  - `pub async fn open_pr(host: &GitHost, creds: &HostCreds, branch: &str, base: &str, title: &str, body: &str) -> Result<String /* PR URL */>` — GitHub `POST /repos/{owner}/{repo}/pulls`; Bitbucket `POST /2.0/repositories/{workspace}/{repo}/pullrequests`. API base URLs injectable for tests.
  - Credentials: `HostCreds` read from keychain (`agent-room-git`, account `github`/`bitbucket`); missing → task fails with message `PR 을 만들 Git 계정이 설정되어 있지 않습니다.`
  - Flow after Task 9 run: if branch has no new commits → finish `Done` with result and no PR; else `git push origin agent-room/<task_id>` then `open_pr` with base = repo default branch, post PR URL as `Result` message.
- [ ] **Step 1: Failing tests** with a local mock HTTP server: `detect_github_ssh_and_https`, `detect_bitbucket_ssh_and_https`, `github_pr_request_shape`, `bitbucket_pr_request_shape`, `no_commits_means_no_pr`, `missing_credentials_fails_task_with_korean_message`.
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(runner): push and PR for GitHub and Bitbucket`.

### Task 11: Requester-side auto answer

**Files:**
- Create: `crates/runner/src/answer.rs`
- Test: `crates/runner/tests/answer.rs`

**Interfaces:**
- Produces: `pub async fn answer_question(cfg: &AnswerCfg, thread: &[Message], client: &RoomClient) -> Result<AnswerOutcome>`; triggered when a `Question` message arrives on a task this member requested. Runs the member's default agent (first `[[agent]]`) with a runner session for that task and a prompt that contains the full thread and instructs: answer with `reply`, or call `reply` with `needs_human=true` and a one-line reason when unsure. If the AI exits without replying, post `needs_human=true` with `자동 답변을 만들지 못했습니다.`. A `needs_human` message emits a local `HumanNeeded{task_id}` notification event (consumed by Plan 2's desktop notifications; CLI prints it).
- [ ] **Step 1: Failing tests** with fake agent: `auto_answer_replies_to_question`, `unsure_answer_escalates_to_human`, `silent_agent_escalates_with_default_message`.
- [ ] **Step 2–4:** fail, implement, pass. **Step 5:** Commit `feat(runner): requester auto answer`.

### Task 12: CLI and end-to-end test

**Files:**
- Create: `crates/cli/src/main.rs`, `crates/cli/tests/e2e.rs`

**Interfaces:**
- Produces bin `agent-room`:
  - `agent-room host --name <room> [--port 7420] [--max-autonomy A] [--allow <rule>]...` — starts host, prints the Create network notice and an invite; `approve <member>` / `invite` / `allow <rule>` / `disallow <rule>` / `scope` read from stdin commands.
  - `agent-room serve` — loads `runner.toml` and saved rooms, connects, starts MCP on `127.0.0.1:7421`, runs runner + auto answer loops, prints events.
  - `agent-room join <invite> --as <name>` — prints the Join notice, joins, waits for approval, saves the room.
  - `agent-room log <task_id>` — prints the thread (marking AI vs human answers) and the worklog in time order; `agent-room tasks` lists the room's tasks.
  - `agent-room mcp-config` — prints the `claude mcp add --transport http agent-room http://127.0.0.1:7421/mcp` line and the Codex config snippet.
- [ ] **Step 1: Failing e2e test** `api_field_request_round_trip`: in one process start a host and two members (`app`, `web`) on loopback with temp homes; `web` registers capability `웹 코드 수정` on a temp git repo with a mock GitHub API; `app` calls MCP `send_request(to="웹 코드 수정", body="QUESTION_FIRST add birthYear")`; fake agent on `web` posts a `Question`; `app`'s auto answer replies; fake agent commits a file; runner opens a PR on the mock; `app` sees a `Result` message containing the mock PR URL. Assert final task state `Done`, exactly one PR request recorded, the `Answer` message has `answered_by = ai`, and the worklog has at least one `edit` entry and a diff-stat `note`.
- [ ] **Step 2:** `cargo test -p cli --test e2e` — FAIL.
- [ ] **Step 3:** Implement the CLI wiring (loopback is allowed by a `--allow-loopback` test flag that skips the subnet check).
- [ ] **Step 4:** PASS, then `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` clean.
- [ ] **Step 5:** Manual check on two Macs in the office: `host` on one, `join` on the other, Claude Code on the first sends a request to Codex on the second. Record the result in `docs/manual-checks.md`.
- [ ] **Step 6:** Commit `feat(cli): agent-room binary and e2e test`.

---

## Next plan

Plan 2 (`2026-12-18-agent-room-desktop.md`, written after this plan lands): Tauri shell over these crates — screens from spec §8, tray with quit warning, autostart, desktop notifications (`HumanNeeded`, results, PRs, join requests, paused threads), macOS `.dmg` with signing, and **one-command install**: `curl -fsSL <install-url>/install.sh | sh` on macOS (downloads the signed app into `/Applications`, enables autostart, prints the MCP connection line) and `irm <install-url>/install.ps1 | iex` on Windows later. The host app serves `install.sh` and the app bundle over plain HTTP on the LAN (spec §12.3, user decision), and the invite screen shows `curl -fsSL http://<host-ip>:7420/install.sh | sh` beside the invite code; the script must verify the bundle's SHA-256 published alongside it.
