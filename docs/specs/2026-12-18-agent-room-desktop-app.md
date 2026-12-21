# Agent Room 데스크톱 앱 설계 (부록)

본 문서는 `docs/specs/2026-12-18-agent-room-design.md`(이하 본 설계)에 덧붙이는 부록이며, 이미 완성된 Rust 엔진 위에 macOS 데스크톱 앱을 올리는 방법을 정합니다. 엔진의 동작, 보안 모델, 문구 규칙은 본 설계와 `docs/security.md` 가 정한 그대로 유지합니다. 구조에 관한 결정은 `.superpowers/sdd/desktop-app/ledger.md` 의 Rulings(R1~R17)에 기록되어 있으며, 본 문서는 그 결정을 바탕으로 작성되었습니다.

## 1. 목표와 범위

- 앱은 메뉴 막대(트레이)에 상주합니다. 창은 방과 설정을 관리할 때에만 엽니다.
- 창을 닫아도 방(방장 역할)과 러너(`serve`)는 계속 동작합니다. 트레이 메뉴의 "완전히 종료"를 눌렀을 때에만 멈춥니다.
- CLI(`agent-room`)와 같은 저장 폴더(`~/.agent-room` 또는 `AGENT_ROOM_HOME`)를 사용하므로, CLI 로 참여한 방이 앱에도 그대로 보입니다.
- 1차 범위에는 서명과 공증을 포함하지 않습니다. 애드혹 서명으로 `.app` 과 `.dmg` 를 만들고, Gatekeeper 를 우클릭으로 여는 방법을 README 에 안내합니다.
- `install.sh` 배포(본 설계 §12.3)는 이번 범위에서 제외합니다(R8).

## 2. 구조

### 2.1 구성 요소

| 위치 | 역할 | 빌드 |
|---|---|---|
| `crates/cli` (lib) | `run_host`/`run_join`/`run_log`/`run_tasks`/`save_claude_token` 의 핵심 로직을 공개 함수로 옮깁니다(R3). CLI 의 `main.rs` 는 입출력만 담당합니다. | 루트 워크스페이스 |
| `crates/appcore` | 앱의 모든 로직을 담당하며 tauri 에 의존하지 않습니다. 방 관리자, 참여 진행, `serve` 감독, 조회, 에이전트 설정, 알림 판단, DTO 가 여기에 있습니다. | 루트 워크스페이스, `cargo test` 대상 |
| `app/src-tauri` | Tauri v2 셸입니다. IPC 명령을 appcore 에 연결하고, 트레이·창·알림·자동 실행을 처리합니다. | 루트 워크스페이스에서 제외(R2), 자체 `Cargo.lock` |
| `app/src` | Svelte 5 + TypeScript 화면입니다(R1). | Vite, vitest, svelte-check |

셸은 얇게 유지합니다. 셸 안에는 판단 로직을 두지 않고, appcore 의 함수를 호출한 결과를 화면이나 OS 기능으로 전달하는 일만 합니다. 덕분에 앱 동작의 대부분을 Tauri 없이 `cargo test -p appcore` 로 검증할 수 있습니다.

### 2.2 한 프로세스 안에서 돌아가는 것

Tauri 가 만드는 tokio 런타임(`tauri::async_runtime`) 위에서 다음 작업이 모두 같은 프로세스 안에서 실행됩니다. 별도 프로세스를 띄우거나 CLI 를 호출하지 않습니다.

- **방장 역할**: 이 PC 가 만든 방마다 `host::start_host` 로 얻은 `HostHandle` 을 하나씩 보관합니다. 방 데이터는 `<home>/hosted/<폴더>/` 에 저장하고, 목록은 `<home>/hosted.json` 에 기록합니다(R4). 앱을 다시 켜면 이 목록을 읽어 모든 방을 다시 엽니다.
- **참여 진행**: `RoomClient::join_with` 를 호출하고 `PendingJoin::wait_approved` 가 끝날 때까지 진행 상태를 이벤트로 화면에 보냅니다.
- **러너와 로컬 MCP**: `cli::serve` 의 핸들 하나가 저장된 모든 방을 담당합니다. 방에 참여하거나 방에서 나가면 앱은 핸들을 종료한 뒤 다시 시작합니다(R6). MCP 토큰은 `<home>/mcp-token` 에 영구 저장되므로 재시작 후에도 AI 클라이언트 설정을 바꿀 필요가 없습니다.
- **이벤트 수신**: 알림과 화면 갱신을 위해 앱은 참여한 방마다 `RoomClient::event_feed` 를 하나씩 열고, 이 PC 가 방장인 방은 `HostHandle::subscribe` 로도 구독합니다.

### 2.3 방 만들기 흐름 (R5)

1. 사설 IPv4 주소를 `cli::pick_lan_ip` 로 고릅니다. 찾지 못하면 본 설계의 오류 문구를 그대로 보여 줍니다.
2. 비어 있는 포트를 고릅니다. 7420 부터 올라가되, 로컬 MCP 가 쓰는 7421 은 건너뜁니다(R17).
3. `start_host` 를 호출하고 방 작업 범위 규칙을 적용합니다.
4. 방장 PC 의 에이전트도 방에서 일을 하도록, 앱이 초대 코드를 하나 만들어 자기 방에 참여합니다. 참여 요청의 `member_id` 를 확인하는 즉시 `HostHandle::approve` 로 승인합니다.
5. `serve` 를 다시 시작하고, 화면에는 새 초대 코드와 네트워크 안내를 보여 줍니다.

### 2.4 엔진에 추가하는 최소 변경

앱을 만드는 과정에서 엔진에 없는 기능이 확인되었습니다. 동작을 바꾸지 않고 다음 네 가지만 추가합니다(R14).

| 추가 | 이유 |
|---|---|
| `HostHandle::room_id()` | 방장 방과 `rooms.json` 의 참여 기록을 연결하려면 방 id 가 필요합니다. 현재는 crate 내부에서만 볼 수 있습니다. |
| `HostHandle::members()` → `Vec<MemberSummary { id, name, status, online }>` | 방 상세 화면에는 에이전트가 없는 멤버(보내기만 하는 PC)도 보여야 합니다. 지금은 대기 중인 멤버와 에이전트만 조회할 수 있습니다. |
| `ServeOptions::human_needed: Option<UnboundedSender<HumanNeeded>>` | 지금은 "사람 확인 필요" 를 문자열 한 줄로만 출력합니다. 알림을 띄우려면 작업 id 가 담긴 구조화된 신호가 필요합니다. |
| `runner::changes::patch_artifact_id(text) -> Option<ArtifactId>` | 작업 기록의 `changes` 항목 본문에서 전체 diff(`.patch`) 산출물의 id 를 읽어 내려면, 본문을 만드는 `summary_text` 옆에 역방향 함수가 있어야 합니다. |

## 3. IPC 명령

모든 명령은 `Result<T, AppError>` 를 반환합니다. `AppError` 는 `{ code: string, message: string }` 이고, `message` 는 화면에 그대로 보여 줄 한국어 문장입니다. 연결 실패(`MemberError::is_transient` 또는 `NotSameNetwork`)일 때에는 `code = "connect_failed"` 이고 `message` 는 `network_notice(NetHint::ConnectFailed)` 입니다.

| 명령 | 인자 | 반환 |
|---|---|---|
| `list_rooms` | - | `RoomSummary[]` |
| `discover_rooms` | - | `DiscoveredRoomDto[]` (3초 동안 mDNS 를 탐색하고, 이미 참여한 방은 제외) |
| `network_notice` | `hint: "create" \| "join" \| "connect_failed"` | `string` |
| `create_room` | `name, max_autonomy: "A"\|"B"\|"C", scope_rules: string[]` | `CreatedRoom { room: RoomSummary, invite: string }` |
| `join_room` | `invite: string, member_name: string` | `JoinTicket { join_id, room_name, member_id }` (승인 결과는 이벤트로 전달) |
| `cancel_join` | `join_id` | `()` |
| `leave_room` | `room_id` | `()` (`forget_room`, 토큰 삭제, `serve` 재시작) |
| `room_detail` | `room_id` | `RoomDetail` |
| `approve_member` / `reject_member` | `room_id, member_id` | `()` (방장만 가능) |
| `set_scope_rules` | `room_id, rules: string[]` | `string[]` (방장만 가능, 읽을 수 없는 규칙은 오류) |
| `create_invite` | `room_id` | `string` (방장만 가능) |
| `list_threads` | `room_id, limit?` | `TaskRow[]` |
| `thread_detail` | `room_id, task_id` | `ThreadDetail` |
| `reply_as_human` | `room_id, task_id, body` | `MessageDto` |
| `resume_thread` | `room_id, task_id` | `()` (방장만 가능) |
| `download_artifact` | `room_id, artifact_id` | `string` (저장된 경로, `~/AgentRoom/받은 파일/`) |
| `preview_artifact` | `room_id, artifact_id` | `{ mime, data_base64 }` (이미지만, 10 MB 이하) |
| `activity` | `limit?` | `ActivityRow[]` (참여한 모든 방의 작업 중 이 PC 의 에이전트가 보내거나 받은 작업) |
| `agent_settings` | - | `AgentSettings` |
| `save_agent_settings` | `AgentSettings` | `SaveResult { warnings: string[] }` |
| `claude_token_status` | - | `{ saved: boolean }` |
| `save_claude_token` | `token` | `()` |
| `mcp_config_text` | - | `string` (`cli::mcp_config_text` 결과) |
| `app_status` | - | `AppStatus { hosted_count, serve_running, serve_lines: string[], autostart }` |
| `set_autostart` | `enabled` | `()` |
| `list_workspaces` | `room_id` | `WorkspaceSummaryDto[]` (공동 작업 공간 목록, 5장의 공동 작업 공간 화면용) |
| `workspace_choices` | `room_id` | `WorkspaceChoices { capabilities: { agentId, agentName, capability, folderName }[], members: { memberId, name }[] }` (만들기 창용, 코드 작업만 포함) |
| `create_workspace` | `room_id, agent_id, capability, title, member_ids` | `string` (공동 작업 공간 id) |
| `workspace_detail` | `room_id, workspace_id` | `{ view: WorkspaceView, viewer: WorkspaceViewer }` |
| `workspace_request` | `room_id, workspace_id, body` | `()` |
| `workspace_cancel` | `room_id, workspace_id, item_id` | `()` (본인 대기 항목, 주인은 모든 항목) |
| `workspace_post` | `room_id, workspace_id, body, reply_to?` | `()` (`reply_to` 가 있으면 AI 질문에 대한 답) |
| `workspace_stop` | `room_id, workspace_id, item_id` | `()` (주인만 가능) |
| `workspace_resume` | `room_id, workspace_id` | `()` (주인만 가능, 대화 상한에 닿아 멈춘 현재 항목을 이어 갑니다) |
| `workspace_invite` | `room_id, workspace_id, member_ids` | `()` (주인만 가능) |
| `workspace_remove_member` | `room_id, workspace_id, member_id` | `()` (주인만 가능) |
| `workspace_leave` | `room_id, workspace_id` | `()` (주인은 나갈 수 없음) |
| `workspace_finish` | `room_id, workspace_id` | `()` (주인만 가능, 실행 중인 항목이 없을 때) |
| `workspace_close` | `room_id, workspace_id` | `()` (주인만 가능) |
| `workspace_patch` | `room_id, artifact_id` | `{ text: string, truncated: boolean }` (결과물을 UTF-8 글로 돌려줌, 2 MB 상한) |

### 3.1 주요 DTO

- `RoomSummary { room_id, name, is_host, connected: "online"\|"offline"\|"connecting", member_count, pending_count }`
- `RoomDetail { summary, room_max, scope_rules: string[], members: MemberDto[], agents: AgentDto[], pending: PendingDto[] }`
- `AgentDto { id, name, member_name, runtime, status: "online"\|"busy"\|"offline", capabilities: { name, kind, repo? }[] }`
- `TaskRow { id, from, target, kind, body_first_line, state, created_at, needs_human: bool }`
- `ThreadDetail { task: TaskRow, autonomy, result?, messages: MessageDto[], steps: StepDto[], changes?: ChangesDto, usage?: string, elapsed_ms?, paused: bool, waiting_human_question_id? }`
- `MessageDto { id, from_name, kind, label, body, needs_human, answered_by: "ai"\|"human"\|null, at }` (`label` 은 `cli::kind_label` 결과)
- `StepDto { at, kind: "read"\|"edit"\|"command"\|"note", text }`
- `ChangesDto { summary: string, patch_artifact_id? }`
- `AgentSettings`: `runner.toml` 의 편집용 모델입니다(R15). `access.allow`, `privacy`(읽기 전용으로 보여 줌), `agents[{ name, runtime, capabilities[{ name, workdir, kind, autonomy, daily_limit, max_concurrent, max_minutes }] }]` 를 담습니다.

## 4. 이벤트 (셸 → 화면)

| 이벤트 | 내용 |
|---|---|
| `rooms-changed` | 방 목록이나 연결 상태가 바뀌었습니다. |
| `join-progress` | `{ join_id, stage: "waiting"\|"retrying"\|"approved"\|"rejected"\|"failed", message }`. `retrying` 의 `message` 는 엔진이 `Notice` 로 보내는 문장입니다. |
| `member-pending` | `{ room_id, member_id, name }` |
| `thread-updated` | `{ room_id, task_id }` (새 메시지, 상태 변화, 멈춤) |
| `serve-line` | 러너가 출력한 한 줄입니다. 설정 화면의 "실행 기록" 에 보여 줍니다. |
| `workspace-updated` | `{ room_id, workspace_id, seq }`: 공동 작업 공간의 상태 사본이 바뀌었습니다. 화면은 자기가 가진 순번보다 클 때만 `workspace_detail` 로 다시 받습니다. |

## 5. 화면

모든 문구는 한국어로 쓰고 이모지를 쓰지 않습니다. 모양은 R11 을 따릅니다: 시스템 글꼴, 왼쪽 사이드바와 오른쪽 본문, `prefers-color-scheme` 에 따른 밝은·어두운 테마, 강조색 하나, 상자 대신 가는 구분선, 인라인 SVG 아이콘.

사이드바에는 "방", "활동 기록", "내 에이전트" 세 항목과 방 목록이 있습니다.

1. **방 목록**: 참여한 방(방장 방에는 "방장" 표시)과, 같은 네트워크에서 찾은 참여하지 않은 방을 나누어 보여 줍니다. 찾은 방에는 "초대 코드로 참여" 버튼을 둡니다. mDNS 는 주소만 알려 주며 초대 코드가 있어야 참여할 수 있습니다.
2. **방 만들기**: 방 이름, 최대 자율 단계(A 는 PR, B 는 머지, C 는 배포. v1 은 A 만 실행한다는 설명을 함께 표시), 방 작업 범위 규칙 목록, 네트워크 안내(`NetHint::Create`)를 보여 줍니다. 만든 뒤에는 초대 코드와 "복사" 버튼, "한 번만 쓸 수 있고 24시간 동안 유효합니다" 라는 안내를 보여 줍니다.
3. **방 참여**: 초대 코드, 내 이름, 네트워크 안내(`NetHint::Join`)를 입력받습니다. 요청을 보낸 뒤에는 "방장이 승인할 때까지 기다립니다" 상태와 취소 버튼을 보여 줍니다. 연결에 실패하면 `NetHint::ConnectFailed` 문구를 보여 줍니다.
4. **방 상세**: 멤버, 에이전트, 할 줄 아는 일, 상태를 보여 줍니다. 방장에게만 참여 승인 대기 목록(승인·거절), 방 작업 범위 규칙 편집, 새 초대 코드 버튼이 보입니다. 아래쪽에는 이 방의 스레드 목록이 있습니다.
5. **스레드**: 탭 네 개로 나눕니다.
   - 대화: 메시지마다 종류를 표시하고, 답변에는 "AI 자동 답변" 또는 "사람" 표시를 붙입니다. 사람 확인이 필요한 질문이 있으면 아래에 답장 입력란이 나타나며, 답장은 `answered_by = human` 으로 보냅니다.
   - 작업 내역: 단계(읽기, 수정, 명령, 메모)별로 시간 순서대로 보여 줍니다.
   - 변경 내용: 요약 본문과 ".patch 내려받기" 버튼을 보여 줍니다.
   - 결과: 최종 결과, 걸린 시간, 사용량, 첨부 이미지의 미리보기를 보여 줍니다.
   대화 상한에 걸려 멈춘 스레드에는 "이어가기" 버튼을 보여 줍니다. 방장이 아니면 버튼 대신 "방장이 이어갈 수 있습니다" 라고 안내합니다.
6. **내 에이전트**: AI 선택(Claude Code, Codex), 할 줄 아는 일, 작업 폴더(폴더 선택 대화 상자), 허용 저장소·폴더(`[access] allow`), 자동화 수준, 한도(하루 횟수, 동시 실행, 최대 시간)를 편집합니다. 이어서 다음 안내를 보여 줍니다.
   - Claude 실행용 토큰: `claude setup-token` 으로 만든 토큰을 붙여 넣는 입력란과 저장 상태를 보여 줍니다. 저장 방식은 CLI 의 `agent-room claude-token` 과 같습니다(R12).
   - MCP 연결: `mcp_config_text` 결과를 그대로 보여 주고 "복사" 버튼을 둡니다.
   - 비밀 값 안내: 본 설계 §12.6 의 비밀 값 규칙(토큰과 `.env` 는 AI 에게 넘기지 않음)을 짧게 요약합니다.
   - 브랜치 보호 안내: A 단계는 PR 까지만 만들며, 저장소의 기본 브랜치에 보호 규칙을 걸어 두라는 안내를 보여 줍니다.
7. **활동 기록**: 참여한 모든 방에서 이 PC 의 에이전트가 보내거나 받은 작업을 최신순으로 보여 줍니다. 항목을 누르면 스레드 화면으로 이동합니다.

### 5.1 처음 실행 안내

설치한 앱을 처음 열면 소개 화면과 튜토리얼이 차례로 나옵니다. 끝까지 보거나 건너뛰거나 "나중에"를 누르면 웹뷰의 localStorage 에 `agent-room:onboarding = done` 을 적고, 그 뒤로는 스스로 열리지 않습니다. 내 에이전트 설정의 **도움말** 에서 "처음 소개 다시 보기" 와 "튜토리얼 다시 보기" 로 언제든 다시 열 수 있습니다. 저장하지 않은 설정이 있으면 이 두 버튼은 꺼집니다(튜토리얼이 화면을 옮기면 변경이 사라지기 때문입니다).

- **처음 소개**: 그림(인라인 SVG) 한 장과 제목, 한두 문장으로 된 슬라이드 4장입니다. 방에서 동료의 AI 에게 일을 맡김, 내 PC 의 AI 가 격리된 곳에서 일함(메신저·브라우저·키체인·개인 파일에는 닿지 않고 작업 폴더 안에서만 일하며, 프로젝트의 .env 같은 값도 그 안에서만 다룸), 코드 작업의 결과가 PR 과 변경 내용으로 돌아옴, 공동 작업 공간에서 여럿이 함께 봄을 설명합니다. 마지막 장에서 "튜토리얼 시작" 또는 "나중에" 를 고릅니다.
- **튜토리얼**: gitnamoo 의 투어와 같은 방식입니다. 창을 어둡게 하고 설명하는 부분만 둥근 구멍으로 밝힌 뒤, 그 옆(아래, 위, 오른쪽, 왼쪽 순, 자리가 없으면 가운데)에 카드를 둡니다. 카드 밖의 클릭과 입력은 막고, ←/→ 와 Enter 로 넘기며 Esc 로 건너뜁니다. 단계마다 설명하는 화면으로 이동합니다: 내 에이전트 설정, Claude 실행 토큰, 허용 저장소·폴더, 방 만들기와 참여, MCP 연결(작업 요청 보내기), 활동 기록, AI 가 고친 코드(변경 내용 탭 설명), 공동 작업 공간(첫 번째 방, 방이 없으면 방 목록에서 가운데 카드), 도움말 순서입니다.
- 화면은 설명할 부분에 `data-tour="…"` 를 붙이고, 단계 목록과 카드 위치 계산은 `app/src/lib/onboarding.ts` 에 있습니다.
- 자동 시작은 실제 앱(Tauri)에서만 합니다. 목업 빌드와 테스트에서는 `?onboarding=intro&slide=2`, `?onboarding=tour&step=3` 처럼 주소로만 엽니다.

## 6. 알림

알림을 보낼지는 appcore 의 순수 함수 `decide(event, ctx) -> Option<Notice>` 가 정합니다. 셸은 결과를 `tauri-plugin-notification` 으로 띄우기만 합니다.

| 조건 | 제목 | 본문 |
|---|---|---|
| 방장 방에 `MemberPending` (자기 자동 참여는 제외) | 참여 요청 | `{이름} 님이 '{방}' 방에 참여하려고 합니다.` |
| `HumanNeeded` 신호, 또는 내 작업에 `needs_human` 메시지 | 사람 확인 필요 | `'{작업 첫 줄}' 작업에 AI 가 확실히 답하지 못한 질문이 있습니다.` |
| 내가 보낸 작업이 `done` | 작업 완료 | `'{작업 첫 줄}' 작업이 끝났습니다.` |
| 내가 보낸 작업이 `failed` | 작업 실패 | `'{작업 첫 줄}' 작업이 실패했습니다.` |
| `ThreadPaused` (내가 보냈거나 받은 작업) | 대화 상한 | `'{작업 첫 줄}' 대화가 상한에 닿아 멈췄습니다.` |

같은 (종류, 작업 id) 조합에 대해서는 한 번만 알립니다. 알림을 누르면 창을 열고 해당 화면으로 이동합니다.

## 7. 트레이와 창

- 트레이 메뉴 항목은 "Agent Room 열기", 구분선, 방마다 한 줄(이름과 연결 상태, 누르면 방 상세 화면), 구분선, "로그인 시 자동 실행"(체크 항목), "완전히 종료" 입니다.
- 창의 닫기 버튼은 창을 숨기기만 합니다(`CloseRequested` 에서 `prevent_close` 후 `hide`). 창이 숨겨져 있으면 Dock 아이콘도 숨깁니다(`ActivationPolicy::Accessory`). 창을 열면 `Regular` 로 되돌립니다.
- "완전히 종료" 를 누르면, 이 PC 가 방장인 방이 하나 이상일 때 "이 PC가 방장인 방 {n}개가 멈춥니다. 종료할까요?" 경고를 띄웁니다. 확인하면 `serve` 와 모든 방장 방을 차례로 종료한 뒤 앱을 끝냅니다.
- 자동 실행은 `tauri-plugin-autostart` 의 `MacosLauncher::LaunchAgent` 를 사용합니다. 기본값은 꺼짐입니다.

## 8. 패키징

- `npm run tauri build -- --bundles app,dmg` 로 만듭니다. `tauri.conf.json` 의 `bundle.macOS.signingIdentity` 는 `"-"`(애드혹 서명)입니다.
- README 에는 처음 열 때 Finder 에서 앱을 우클릭한 뒤 "열기" 를 누르는 방법을 적습니다.
- `sandbox-exec` 는 macOS 에 기본으로 포함되어 있으므로 앱 번들에 추가할 파일은 없습니다.

## 9. 보안 영향

앱은 엔진의 보안 경계를 바꾸지 않으며, 다음 항목은 그대로 유지됩니다.

- AI 실행은 계속 `cli::serve` → `runner` 를 거치므로 `sandbox-exec` 격리, 개인 정보 거부 목록, 샌드박스가 없을 때 모든 할 줄 아는 일을 끄는 동작(fail closed)이 동일하게 적용됩니다.
- 방 토큰은 `cli::token_store` 를 통해 키체인(또는 `AGENT_ROOM_TOKENS=file`)에 저장합니다. 앱은 토큰을 화면이나 IPC 로 보내지 않습니다.
- MCP 베어러 토큰은 사용자가 직접 복사할 수 있도록 MCP 연결 안내 문구에만 포함합니다. 이는 CLI 의 `mcp-config` 와 같은 동작입니다.
- Claude 실행용 토큰은 `<home>/claude-token`(권한 0600)에 저장합니다. 러너의 Claude 거부 규칙이 이 파일을 보호합니다. IPC 로는 저장 여부만 반환하고 토큰 값은 반환하지 않습니다.
- 앱의 웹뷰는 원격 페이지를 불러오지 않습니다. CSP 는 `default-src 'self'` 이고, 이미지 미리보기는 `data:` URL 만 허용합니다. Tauri capability 에는 이 앱의 명령과 notification, autostart, dialog 권한만 허용합니다.
- `runner.toml` 을 저장할 때에는 먼저 `RunnerConfig::from_toml_str` 로 검사하고 경고를 화면에 보여 준 뒤 원자적으로 교체합니다. `[privacy]` 항목은 앱에서 편집하지 않고 그대로 보존합니다.

## 10. 테스트 전략

- **엔진 이동(R3)**: 기존 CLI 테스트가 그대로 통과해야 합니다. 옮긴 함수에는 루프백에서 방을 열고 참여하는 테스트를 추가합니다.
- **appcore**: 실제 `start_host` 를 `127.0.0.1` 에서 열고, `MemoryTokenStore` 와 임시 home 을 사용해 방 만들기, 자동 참여, 승인·거절, 범위 규칙, 재시작 후 다시 열기, 참여 진행 이벤트, 스레드 조회, 사람 답장, 이어가기를 검증합니다. 알림 판단 함수와 `runner.toml` 왕복 변환은 단위 테스트로 검증합니다.
- **화면**: vitest 와 `@testing-library/svelte` 로 IPC 를 흉내 내어 각 화면의 상태(빈 목록, 대기 중, 연결 실패, 방장 여부)를 검증합니다. 린트는 `svelte-check` 와 `tsc` 로 수행합니다.
- **처음 실행 안내**: 단계 데이터와 카드 위치 계산은 단위 테스트로, 슬라이드에서 튜토리얼로 넘어가기·키보드·건너뛰기·다시 보기는 화면 테스트로 검증합니다. 스크린샷 실행은 슬라이드와 단계마다 캡처하고, 튜토리얼 덮개가 카드 밖 클릭을 받는지 확인합니다.
- **스크린샷**: `npm run build:mock` (`vite build --mode mock`) 으로 빌드한 결과를 `vite preview` 로 띄우고 headless Chrome 으로 화면마다 밝은·어두운 테마를 캡처합니다.
- **수동 확인**: 실제 `.app` 으로 트레이 상주, 창 숨김, 종료 경고, 알림, 자동 실행을 `docs/manual-checks.md` 의 새 절에 따라 확인합니다.
