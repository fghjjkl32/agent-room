# Agent Room 공동 작업 공간 설계 (부록)

이 문서는 [핵심 설계](2026-12-18-agent-room-design.md)와 [데스크톱 앱 설계](2026-12-18-agent-room-desktop-app.md)에 덧붙이는 부록입니다. 요청 원문은 [docs/ideas/shared-workspace.md](../ideas/shared-workspace.md)에 있습니다. [보안 안내](../security.md)의 원칙(모든 AI 실행은 Seatbelt 격리 안에서, 개인 정보는 절대 닿지 않게, 프로젝트 비밀 값은 공유 가능)은 이 기능에도 그대로 적용됩니다.

---

## 1. 목적과 사용 흐름

### 1.1 목적

PC 주인 한 명과 방 멤버 최대 3명, 모두 4명이 **같은 저장소의 작업 복사본 하나**를 두고 함께 일하게 합니다. 실제 작업은 PC 주인의 AI 가 격리 안에서 차례로 실행하고, 네 사람은 **같은 상태**를 실시간으로 봅니다. 다른 사람이 PC 주인의 셸이나 파일에 직접 닿는 길은 만들지 않습니다.

### 1.2 사용 예시

1. 웹 개발자 민지(PC 주인)는 앱에서 방 `예시팀` 를 열고 "공동 작업 공간 만들기"를 누릅니다. 자기 에이전트의 코드 작업 `웹 코드 수정`(작업 폴더 `~/development/web`)을 고르고, 제목 "결제 화면 개편"을 적고, 방 멤버 준호·서연·태민을 초대합니다.
2. 세 사람의 앱 사이드바에 "결제 화면 개편" 공동 작업 공간이 나타납니다. 네 사람 모두 같은 화면을 봅니다: 참여자 4명, 빈 대기열, 아직 변경 없음.
3. 준호가 "결제 버튼 색을 브랜드 색으로 바꿔줘"를 보내고, 곧이어 서연이 "결제 실패 문구를 친절하게 바꿔줘"를 보냅니다. 대기열에는 준호 → 서연 순서로 쌓입니다.
4. 민지 PC 의 러너가 준호의 요청을 가져가 공동 작업 공간 전용 작업 복사본에서 AI 를 실행합니다. 네 사람 화면의 "지금 처리 중"에 준호의 요청이 보이고, 작업 기록(읽은 파일, 고친 파일, 실행한 명령)이 몇 초 간격으로 늘어납니다.
5. AI 가 "브랜드 색이 `#3B5BDB` 와 `#4C6EF5` 중 무엇인가요?" 라고 묻습니다. 공동 대화에 질문이 강조되어 나타나고, 태민이 먼저 "`#4C6EF5` 입니다" 라고 답합니다. AI 는 그 답을 받고 작업을 이어 갑니다.
6. 준호의 작업이 끝나면 러너가 커밋하고, "변경 내용"이 갱신됩니다. 네 사람 모두 같은 파일 목록, 같은 줄 수, 같은 diff 를 봅니다. 이어서 서연의 요청이 시작됩니다.
7. 태민의 AI(Claude Code)는 MCP 도구 `get_workspace` 로 같은 상태를 읽고, `workspace_request` 로 다음 요청을 대기열에 넣습니다.
8. 모든 요청이 끝나면 민지가 "마무리"를 누릅니다. 민지 PC 의 러너가 브랜치를 올리고 PR 하나를 만듭니다. PR 링크는 네 사람 화면과 공동 대화에 함께 표시됩니다.

---

## 2. 용어

| 용어 | 뜻 |
|---|---|
| 공동 작업 공간 (Workspace) | 저장소 하나, 작업 복사본 하나, 브랜치 하나를 여러 사람이 함께 쓰는 단위입니다. 방 안에 만들어집니다. |
| 주인 (Owner) | 공동 작업 공간을 만든 멤버입니다. 그 PC 의 에이전트와 러너가 모든 요청을 실행합니다. 방장(Host)과 같은 사람일 필요는 없습니다. |
| 참여자 (Participant) | 주인이 초대한 방 멤버입니다. 최대 3명입니다. 이 문서에서 "참여자 전원"이라고 하면 주인도 포함합니다. |
| 요청 항목 (Item) | 참여자가 보낸 요청 하나입니다. 방 서버에서는 `workspace_id` 가 붙은 일반 요청(Task)으로 저장되고, 항목 id 는 그 요청의 `TaskId` 입니다. |
| 대기열 (Queue) | 아직 시작하지 않은 항목의 목록입니다. 먼저 들어온 항목부터 하나씩 실행합니다. |
| 상태 사본 (Snapshot) | 방 서버가 만드는, 공동 작업 공간의 모든 공개 상태를 담은 JSON 문서 하나입니다. 앱과 MCP 는 이 문서만 보고 화면과 답을 만듭니다. |
| 순번 (seq) | 상태 사본이 바뀔 때마다 1씩 늘어나는 정수입니다. 순번이 같으면 상태 사본의 바이트가 같습니다. |
| 공동 대화 (Conversation) | 공동 작업 공간 하나에 딸린 대화입니다. 참여자끼리 주고받는 말, 요청, AI 질문과 답, 결과가 모두 여기에 쌓입니다. |
| 기준 커밋 (base) | 공동 작업 공간을 만들 때 주인 저장소의 `HEAD` 입니다. 변경 내용은 항상 이 커밋과 비교합니다. |
| 현재 커밋 (head) | 마지막으로 끝난 항목까지 반영된 브랜치 끝 커밋입니다. 방 서버가 공식 값을 보관합니다. |

---

## 3. 결정 사항

오케스트레이터가 정한 것과 이 문서를 쓰면서 정한 것을 함께 적습니다. 형식은 `Ruling: 무엇 — 이유 — 틀렸을 때 비용` 입니다.

### 3.1 구조

1. Ruling: 공동 작업 공간의 상태는 **방 서버**(방장 PC 의 SQLite)에 저장하고, 실행은 주인 PC 의 러너가 맡습니다. 참여자는 기존 방 채널(HTTPS API 와 `/v1/events` WebSocket)로만 통신합니다. — 지금 구조에서 공유 상태는 모두 방 서버에 있고, 멤버끼리 직접 연결하는 길은 없습니다. 기존 구조와 일치합니다. — 방장 PC 가 꺼지면 공동 작업 공간도 멈춥니다. 방 전체가 이미 같은 제약을 갖고 있으므로 추가 비용은 없습니다.
2. Ruling: 요청 항목은 새 테이블이 아니라 기존 `tasks` 행에 `workspace_id` 를 붙여 저장합니다. 가져가기(claim), 작업 중 신호(heartbeat), 완료(finish), 작업 기록(worklog), 결과물(artifact), 질문 대화가 모두 기존 경로를 그대로 씁니다. — 러너의 실행·격리·기록 코드를 다시 만들지 않기 위해서입니다. — 일반 요청 목록과 섞이지 않도록 걸러 내는 조건(3.3절)을 빠뜨리면 다른 방 멤버에게 항목이 보입니다. 테스트로 막습니다.
3. Ruling: 항목 요청의 `from_agent` 와 `target` 은 둘 다 **주인의 에이전트**(`Target::Agent(owner_agent)`)로 채우고, 실제로 요청한 사람은 `workspace_items.requested_by`(멤버 id)에 따로 적습니다. — 참여자에게 등록된 에이전트가 없어도 요청할 수 있어야 하고, 요청 행의 외래 키와 권한 검사를 그대로 쓰기 위해서입니다. — 요청자의 에이전트를 기준으로 동작하는 코드(자동 답변 `answer.rs`, `reply_as_human`)가 주인을 요청자로 착각할 수 있습니다. 그래서 그런 코드는 `workspace_id` 가 있는 요청을 건너뛰게 합니다(5장, 6장).

### 3.2 같은 상태 보장

4. Ruling: 방 서버는 공동 작업 공간마다 상태 사본 하나와 순번 `seq` 하나를 둡니다. 상태를 바꾸는 모든 쓰기는 같은 SQLite 트랜잭션 안에서 `seq` 를 1 올리고, 그 순번의 상태 사본 바이트를 만들어 메모리에 보관합니다. `GET /v1/workspaces/{id}` 는 그 바이트를 그대로 돌려줍니다. — 순번이 같으면 바이트가 같다는 사실을 방 서버 한 곳에서 보장하면, 클라이언트가 몇 개든 같은 상태를 봅니다. e2e 테스트는 바이트를 직접 비교할 수 있습니다. — 큰 공동 작업 공간에서 작업 기록이 5초마다 늘 때마다 상태 사본 전체를 다시 받으므로 전송량이 늘어납니다. 사무실 LAN 에서 상한(3.6절)을 지키면 수십 KB 수준이고, 문제가 되면 나중에 차분 전송을 추가합니다.
5. Ruling: 상태 사본에는 **보는 사람에 따라 달라지는 값을 넣지 않습니다**(예: "내가 주인인가", "내 요청인가"). 앱과 MCP 는 상태 사본의 `owner.member_id` 와 자기 `member_id` 를 비교해 버튼을 정합니다. — 넣으면 바이트 비교가 깨집니다. — 없음.
6. Ruling: 변경 알림은 새 이벤트 `Event::WorkspaceChanged { workspace_id, seq }` 하나로 보내고, 받는 쪽은 자기가 가진 순번보다 크면 상태 사본을 다시 받습니다. 연결이 다시 이어지면(`EventItem::Resync`) 항상 다시 받습니다. — 이벤트에 상태를 실어 보내면 놓친 이벤트 때문에 화면이 어긋날 수 있습니다. 알림과 데이터를 나누면 마지막 상태 사본만 맞으면 됩니다. — 없음. 기존 멤버 앱은 모르는 이벤트를 조용히 버리므로(`client.rs` 의 `if let Ok(ev)`), 버전이 섞여도 연결이 끊기지 않습니다.
7. Ruling: 상태 사본에는 전체 diff 내용을 넣지 않고, diff 결과물 id(`patch_artifact_id`)만 넣습니다. diff 내용은 `GET /v1/artifacts/{id}` 로 받습니다. — 결과물은 id 가 같으면 바이트가 같으므로 같은 상태 보장이 유지되고, 최대 2 MB 인 diff 를 5초마다 다시 받지 않아도 됩니다. — 화면이 diff 를 따로 한 번 더 받아야 합니다.

### 3.3 공개 범위

8. Ruling: 항목 요청과 그 대화·작업 기록·결과물은 **그 공동 작업 공간의 참여자에게만** 보입니다. `GET /v1/tasks` 목록에서 빼고, `/v1/tasks/{id}`, `/messages`, `/worklog`, `/artifacts`, 그리고 그 요청에 딸린 `/v1/artifacts/{id}` 는 참여자가 아니면 `404 unknown_task`(결과물은 `404 unknown_artifact`)로 답합니다. `TaskAvailable` 은 주인 멤버에게만 보냅니다. — 요청 원문에 "참여자는 이 공동 작업 공간의 데이터만 본다"는 조건이 있고, 거꾸로 공동 작업 공간 밖의 사람에게 그 안의 코드가 퍼지지 않아야 합니다. `403` 대신 `404` 로 답해 존재 자체를 숨깁니다. — 방장도 참여자가 아니면 볼 수 없으므로, 방장이 문제를 조사하려면 참여자로 초대받아야 합니다.
9. Ruling: 참여자는 공동 작업 공간 API 로 주인의 다른 요청, 다른 에이전트 설정, 작업 폴더 경로를 볼 수 없습니다. 상태 사본에는 저장소를 원격 주소(`repo`)와 폴더 이름(`folder_name`)으로만 적고 절대 경로는 넣지 않습니다. — 홈 폴더 경로에는 사용자 이름 같은 개인 정보가 들어 있습니다. — 없음. (에이전트 목록 API 는 원래 방 멤버 모두에게 열려 있고, 이 기능이 바꾸지 않습니다.)

### 3.4 실행

10. Ruling: 공동 작업 공간마다 작업 복사본 하나(`<AGENT_ROOM_HOME>/workspaces/<workspace_id>/`)와 브랜치 하나(`agent-room/ws-<workspace_id>`)를 두고, 공동 작업 공간이 끝날 때까지 지우지 않습니다. 격리 규칙은 바꾸지 않고, 이 작업 복사본이 기존의 "그 작업의 작업 폴더" 자리에 들어갑니다. — 요청이 차례로 쌓여야 하므로 작업 복사본이 이어져야 합니다. — 없음.
11. Ruling: 실행은 공동 작업 공간 안에서 **한 번에 하나**이고, 순서는 들어온 순서(FIFO)입니다. 방 서버가 대기열의 맨 앞 항목만 가져가게 허락합니다(그 밖은 `409 not_your_turn`). — 순서를 러너가 아니라 방 서버가 지켜야, 러너가 다시 시작하거나 여러 번 연결해도 순서가 흔들리지 않습니다. — 없음.
12. Ruling: 공동 작업 공간 항목도 그 "할 줄 아는 일"의 `max_concurrent` 에 포함해 셉니다. — 주인 PC 의 AI 사용량과 CPU 를 일반 요청과 나눠 쓰기 때문입니다. — 일반 요청이 많으면 공동 작업 공간 항목이 늦게 시작합니다. 화면의 "대기 중" 안내로 알립니다.
13. Ruling: 러너는 항목을 시작하기 직전에 작업 복사본을 방 서버가 보관한 `head`(없으면 `base`)로 되돌립니다(`git reset --hard <head>` 후 `git clean -fd`, `agent-room-in/`·`agent-room-out/` 제외). 실패하거나 중단된 항목의 변경은 남기지 않습니다. — 중단, 실패, 러너 비정상 종료, 작업 중 신호 만료 후 재시도를 한 규칙으로 처리할 수 있습니다. 공식 상태가 방 서버에 있으므로 화면과 작업 복사본이 어긋나지 않습니다. — 실패한 항목이 남긴 쓸 만한 수정이 사라집니다. 요청자는 같은 요청을 다시 보내야 합니다.
14. Ruling: 성공한 항목은 러너가 항목마다 커밋합니다(기존 `commit_all` 과 비밀 값 파일 보류 규칙을 그대로 사용). 커밋 메시지는 `agent-room: <요청 첫 줄>` 이고 본문에 요청자 이름과 항목 id 를 적습니다. 항목 실행 중에는 push 와 PR 을 하지 않습니다. — 항목 단위로 되돌리고 비교할 수 있어야 하고, PR 은 마무리 때 하나만 만들기로 했기 때문입니다. — 커밋 수가 많아집니다. PR 에서 squash merge 하면 됩니다.
15. Ruling: 항목의 자동화 수준은 항상 `A`(PR 까지)로 고정합니다. 방 최대치가 더 높아도 머지·배포는 하지 않습니다. — 여러 사람의 요청을 한 브랜치에 모은 다음 사람이 한 번 검토하는 것이 이 기능의 목적입니다. — 없음.
16. Ruling: 작업 기록은 공동 작업 공간 항목에서 2초마다 올립니다(일반 요청은 지금처럼 5초). — 네 사람이 함께 지켜보는 화면이라 더 촘촘한 갱신이 필요합니다. — 방 서버 쓰기가 늘어나지만 항목은 한 번에 하나라서 부담이 작습니다.

### 3.5 질문, 중단, 참여자 관리

17. Ruling: AI 의 질문은 공동 대화에 강조해서 보여 주고, **참여자 누구나** 답할 수 있습니다. 첫 답이 질문을 닫고, 이후 같은 질문에 대한 답은 `409 already_answered` 로 거절합니다. 공동 작업 공간 항목의 질문에는 자동 답변 AI 를 실행하지 않습니다. — 사람들이 함께 지켜보는 상황이라 사람이 답하는 것이 자연스럽고, 답이 여러 개 들어오면 AI 가 어느 답을 따를지 정할 수 없습니다. — 아무도 답하지 않으면 AI 가 기다리다 시간 제한에 걸립니다. 질문 알림(6.4절)으로 줄입니다.
18. Ruling: 주인의 "중단"은 방 서버가 그 항목의 점유(lease)를 취소하는 방식으로 구현합니다. 러너는 `WorkspaceChanged` 를 받으면 바로 작업 중 신호를 한 번 보내고, `409 stale_lease` 를 받으면 기존 경로대로 AI 프로세스 그룹을 종료합니다. — 새 제어 채널 없이 기존 "점유를 잃으면 멈춘다" 경로를 재사용합니다. — 러너가 이벤트를 놓치면 다음 정기 작업 중 신호(30초)까지 늦어집니다.
19. Ruling: 대기열 항목은 요청한 본인이 취소할 수 있고, 주인은 누구의 항목이든 취소할 수 있습니다. 실행 중인 항목은 주인만 중단할 수 있습니다. 대기 중인 요청 내용을 고치는 기능은 두지 않습니다. — 범위를 좁게 유지합니다. — 오타를 고치려면 취소 후 다시 보내야 합니다.
20. Ruling: 초대는 별도 수락 단계 없이 바로 참여자로 추가합니다. 참여자는 언제든 "나가기"를 할 수 있습니다. 주인은 참여자를 내보낼 수 있고, 내보내거나 나간 참여자의 대기 항목은 자동으로 취소됩니다(실행 중인 항목은 그대로 끝까지 실행). — 같은 방 멤버는 이미 서로 신뢰하는 관계이고, 수락 단계는 상태와 화면을 하나씩 더 늘립니다. — 원치 않는 초대를 받은 사람이 나가기를 눌러야 합니다. 필요하면 나중에 `invited` 상태를 추가합니다.
21. Ruling: 참여자는 주인을 포함해 최대 4명이고, 방에서 승인된 멤버만 초대할 수 있습니다. "할 줄 아는 일" 하나에는 열린 공동 작업 공간을 하나만 둘 수 있습니다. 한 멤버는 여러 공동 작업 공간에 동시에 참여할 수 있습니다. — 요청 원문이 3명을 기준으로 했고, 한 작업 폴더에 공동 작업 공간이 둘이면 사용량과 저장소 잠금이 겹칩니다. — 없음.

### 3.6 크기 제한

22. Ruling: 요청과 대화 한 개의 본문은 기존 메시지 상한(`MAX_BODY_BYTES` = 64 KB)을 따릅니다. 대기열은 공동 작업 공간 전체 20개, 참여자 한 명당 5개까지입니다(`409 queue_full`). 상태 사본에는 공동 대화를 최근 300개, 현재 항목의 작업 기록을 최근 500줄, 끝난 항목을 최근 50개까지 담습니다. 잘린 앞부분이 있으면 `conversation_truncated`, `worklog_truncated` 로 표시합니다. — 상태 사본 크기를 상한 안에 두어야 2초마다 다시 받아도 부담이 없습니다. — 오래된 대화를 화면에서 볼 수 없습니다. 전체 기록은 방 서버에 남아 있으므로 필요하면 나중에 "이전 대화 더 보기"를 추가합니다.
23. Ruling: 변경 내용과 diff 에는 일반 요청과 같은 제한을 적용합니다. 비밀 값 형태의 문자열을 가리고(`redact`), 파일 목록은 50개, 커밋 목록은 20개까지 적고, diff 는 2 MB 를 넘으면 자르고 잘랐다고 표시합니다. — diff 는 프로젝트 데이터라 공유할 수 있지만(보안 안내 3장) 토큰 모양 값은 기존처럼 가려서 보냅니다. — 없음.

### 3.7 마무리와 종료

24. Ruling: 마무리(PR 만들기)는 주인만 시작할 수 있고, 실행 중인 항목이 없을 때만 가능합니다. 마무리를 시작하면 남은 대기 항목은 자동으로 취소하고 새 요청을 받지 않습니다. PR 은 주인 PC 의 러너가 기존 `pr.rs` 와 Git 계정(키체인)으로 만듭니다. — 브랜치를 바꾸는 쓰기와 push 가 동시에 일어나지 않게 하기 위해서입니다. — 마무리 직전에 들어온 요청이 취소됩니다. 공동 대화에 취소 안내를 남깁니다.
25. Ruling: "닫기"는 PR 없이 끝내는 기능입니다. 닫으면 러너가 작업 복사본과 로컬 브랜치를 지웁니다. 마무리로 PR 을 만든 뒤에는 작업 복사본만 지우고 로컬 브랜치는 남깁니다. 방 서버의 기록(대화, 항목, 작업 기록)은 끝난 뒤에도 지우지 않고 읽기 전용으로 남깁니다. — 끝난 공동 작업 공간도 무슨 일이 있었는지 다시 볼 수 있어야 합니다. — 방 서버 DB 가 조금씩 커집니다.

---

## 4. 방 서버 데이터 모델

새 마이그레이션 `crates/host/migrations/006_workspaces.sql` 을 추가합니다.

```sql
-- 공동 작업 공간 하나
CREATE TABLE workspaces (
    id             TEXT PRIMARY KEY,
    room_id        TEXT NOT NULL REFERENCES rooms(id),
    title          TEXT NOT NULL,
    owner_member   TEXT NOT NULL REFERENCES members(id),
    agent_id       TEXT NOT NULL REFERENCES agents(id),
    capability     TEXT NOT NULL,          -- "할 줄 아는 일" 이름 (kind = code 만 허용)
    repo           TEXT,                   -- 원격 저장소 주소 (등록 정보에서 복사)
    folder_name    TEXT NOT NULL,          -- 작업 폴더의 마지막 이름만
    branch         TEXT NOT NULL,          -- agent-room/ws-<id>
    base_commit    TEXT,                   -- 러너가 처음 항목을 시작할 때 채움
    head_commit    TEXT,                   -- 마지막으로 끝난 항목 뒤의 커밋
    state          TEXT NOT NULL,          -- open | finishing | finished | closed
    seq            INTEGER NOT NULL,       -- 상태 사본 순번
    changes        TEXT,                   -- WorkspaceChanges JSON (마지막 보고)
    pr_url         TEXT,
    end_note       TEXT,                   -- 마무리 실패 사유, 닫은 이유
    created_at     INTEGER NOT NULL,
    ended_at       INTEGER
);

CREATE TABLE workspace_members (
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    member_id    TEXT NOT NULL REFERENCES members(id),
    role         TEXT NOT NULL,            -- owner | participant
    joined_at    INTEGER NOT NULL,
    left_at      INTEGER,                  -- 나가거나 내보내지면 채움
    PRIMARY KEY (workspace_id, member_id)
);

-- 요청 항목. task_id 가 항목 id 입니다.
CREATE TABLE workspace_items (
    task_id      TEXT PRIMARY KEY REFERENCES tasks(id),
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    requested_by TEXT NOT NULL REFERENCES members(id),
    position     INTEGER NOT NULL,         -- 들어온 순서 (공동 작업 공간 안에서 증가)
    end_reason   TEXT,                     -- done | failed | cancelled | stopped
    ended_at     INTEGER
);
CREATE INDEX workspace_items_order ON workspace_items(workspace_id, position);

-- 공동 대화
CREATE TABLE workspace_messages (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    position     INTEGER NOT NULL,
    by_member    TEXT,                     -- 사람이 쓴 글이면 그 멤버, AI·방 서버가 쓴 글이면 NULL
    kind         TEXT NOT NULL,            -- chat | request | question | answer | result | failure | system
    item_id      TEXT,                     -- 관련 항목 (request·question·answer·result·failure)
    reply_to     TEXT,                     -- answer 가 답하는 question 의 id
    thread_msg   TEXT,                     -- 미러링한 요청 스레드 메시지 id
    body         TEXT NOT NULL,
    answered     INTEGER NOT NULL DEFAULT 0, -- question 이 이미 답을 받았는지
    at           INTEGER NOT NULL
);
CREATE INDEX workspace_messages_order ON workspace_messages(workspace_id, position);

ALTER TABLE tasks ADD COLUMN workspace_id TEXT REFERENCES workspaces(id);
```

- `WorkspaceId` 는 `proto` 의 `id_type!` 에 추가하는 새 id 형식입니다. 만드는 방식은 `TaskId` 와 같고, `proto::is_safe_id` 를 통과해야 합니다(폴더 이름과 브랜치 이름에 들어가기 때문입니다).
- 상태 사본 순번은 `workspaces.seq` 에 저장하므로 방 서버가 다시 시작해도 줄어들지 않습니다.
- 감사 기록: 만들기, 초대, 내보내기, 중단, 마무리, 닫기는 기존 `Store::audit` 으로 남깁니다.

### 4.1 상태 사본을 바꾸는 쓰기

아래 쓰기는 모두 같은 트랜잭션 안에서 `seq = seq + 1` 을 실행하고, 끝나면 `WorkspaceChanged` 를 참여자에게 보냅니다.

| 쓰기 | 위치 |
|---|---|
| 만들기, 초대, 나가기, 내보내기 | `workspaces.rs` |
| 요청 추가, 취소 | `workspaces.rs` (요청 행 생성은 `queue.rs` 의 `create_task` 재사용) |
| 항목 가져가기, 완료, 점유 만료로 대기열 복귀 | `queue.rs` 의 `claim_task`, `finish_task`, `requeue_expired` 에서 `workspace_id` 가 있으면 함께 올림 |
| 작업 기록 추가 (현재 항목) | `threads.rs` 의 `append_worklog` |
| 항목 스레드의 질문·답 (미러링) | `threads.rs` 의 `post_message` |
| 공동 대화 글 | `workspaces.rs` |
| 변경 내용 보고, 마무리 시작·결과, 닫기 | `workspaces.rs` |
| 참여자의 온라인 상태 변화 | `lib.rs` 의 `connections` 증감 지점에서, 그 멤버가 참여한 열린 공동 작업 공간마다 올림 |

### 4.2 상태 사본 만드는 방법

`workspaces.rs` 의 `fn snapshot(store, id) -> WorkspaceSnapshot` 은 DB 만 읽는 순수 함수입니다. 목록은 모두 `position` 오름차순으로 정렬하고, 시각은 저장된 값을 그대로 씁니다(만드는 시점의 현재 시각을 넣지 않습니다). 직렬화는 `serde_json::to_vec` 로 한 번만 하고, `HostState.ws_cache: Mutex<HashMap<WorkspaceId, (u64, Arc<Vec<u8>>)>>` 에 `(seq, 바이트)` 로 보관합니다. `GET` 은 캐시의 순번이 DB 의 순번과 같으면 캐시를 돌려주고, 다르면 새로 만듭니다.

`phase` 는 방 서버가 아래 순서로 정합니다.

| phase | 조건 |
|---|---|
| `closed` | `state = closed` |
| `finished` | `state = finished` |
| `finishing` | `state = finishing` |
| `waiting_answer` | 실행 중인 항목이 있고, 답을 받지 않은 질문이 있음 |
| `running` | 실행 중인 항목이 있음 (`tasks.state = claimed`) |
| `queued` | 실행 중인 항목은 없고 대기 항목이 있음 |
| `idle` | 실행 중인 항목도 대기 항목도 없음 |

---

## 5. 와이어 API 와 이벤트

### 5.1 proto 타입 (`crates/proto/src/lib.rs`)

기존 규칙을 따릅니다: 필드는 snake_case, 열거형은 `#[serde(rename_all = "snake_case")]`, 시각은 Unix 밀리초입니다.

```rust
id_type!(RoomId, MemberId, AgentId, TaskId, MessageId, ArtifactId, WorkspaceId);

// TaskView 에 추가. 옛 방 서버가 보낸 JSON 에는 없으므로 기본값 None.
#[serde(default, skip_serializing_if = "Option::is_none")]
pub workspace_id: Option<WorkspaceId>,

pub enum Event {
    // ... 기존 변형 ...
    /// 공동 작업 공간 상태가 바뀌었습니다. 참여자에게만 보냅니다.
    WorkspaceChanged { workspace_id: WorkspaceId, seq: u64 },
}

/// POST /v1/workspaces
pub struct NewWorkspace {
    pub agent_id: AgentId,       // 호출한 멤버의 에이전트여야 함
    pub capability: String,      // 그 에이전트의 kind = code 인 "할 줄 아는 일"
    pub title: String,           // 1..=80 자
    pub members: Vec<MemberId>,  // 초대할 참여자, 0..=3 명
}

#[serde(rename_all = "snake_case")]
pub enum WorkspaceState { Open, Finishing, Finished, Closed }

#[serde(rename_all = "snake_case")]
pub enum WorkspacePhase { Idle, Queued, Running, WaitingAnswer, Finishing, Finished, Closed }

#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole { Owner, Participant }

pub struct WorkspaceMember {
    pub member_id: MemberId,
    pub name: String,
    pub role: WorkspaceRole,
    pub online: bool,
}

#[serde(rename_all = "snake_case")]
pub enum ItemState { Queued, Running, Done, Failed, Cancelled, Stopped }

pub struct WorkspaceItem {
    pub id: TaskId,
    pub requested_by: MemberId,
    pub body: String,
    pub state: ItemState,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// 끝난 항목의 결과 문장 (Done·Failed), 비밀 값은 가린 상태
    pub result: Option<String>,
    /// 이 항목이 끝난 뒤의 커밋 (Done 만)
    pub commit: Option<String>,
}

#[serde(rename_all = "snake_case")]
pub enum WsMsgKind { Chat, Request, Question, Answer, Result, Failure, System }

pub struct WorkspaceMessage {
    pub id: MessageId,
    pub kind: WsMsgKind,
    pub by_member: Option<MemberId>,
    pub item_id: Option<TaskId>,
    pub reply_to: Option<MessageId>,
    pub body: String,
    /// question 만 의미가 있음
    pub answered: bool,
    pub at: i64,
}

pub struct WorkspaceFileChange {
    pub path: String,             // changes::escape_path 를 거친 값
    pub status: String,           // added | modified | deleted | renamed
    pub added: Option<u64>,       // 바이너리 파일은 None
    pub removed: Option<u64>,
}

pub struct WorkspaceCommit { pub sha: String, pub subject: String }

pub struct WorkspaceChanges {
    pub head: String,
    pub files: Vec<WorkspaceFileChange>,   // 50 개까지
    pub files_omitted: u32,                // "외 N개"
    pub total_added: u64,
    pub total_removed: u64,
    pub commits: Vec<WorkspaceCommit>,     // 20 개까지
    pub patch_artifact_id: Option<ArtifactId>,
    pub patch_truncated: bool,
    pub patch_error: Option<String>,       // 올리기 실패 사유
    pub after_item: TaskId,                // 어느 항목이 끝난 뒤의 보고인지
    pub at: i64,
}

pub struct WorkspaceSnapshot {
    pub id: WorkspaceId,
    pub room_id: RoomId,
    pub seq: u64,
    pub title: String,
    pub state: WorkspaceState,
    pub phase: WorkspacePhase,
    pub owner: WorkspaceMember,
    pub agent_id: AgentId,
    pub agent_name: String,
    pub capability: String,
    pub repo: Option<String>,
    pub folder_name: String,
    pub branch: String,
    pub base_commit: Option<String>,
    pub members: Vec<WorkspaceMember>,     // 주인 포함, 남아 있는 참여자만, 참여 순서
    pub current: Option<WorkspaceItem>,
    /// 현재 항목의 스레드가 메시지 상한에 닿아 멈췄는지. 주인이 `POST …/resume` 으로 풉니다.
    #[serde(default)]
    pub paused: bool,
    pub queue: Vec<WorkspaceItem>,         // 대기 순서
    pub history: Vec<WorkspaceItem>,       // 최근 50 개, 오래된 것부터
    pub worklog: Vec<WorklogEntry>,        // current 가 있으면 그 항목, 없으면 마지막으로 끝난 항목
    pub worklog_item: Option<TaskId>,
    pub worklog_truncated: bool,
    pub conversation: Vec<WorkspaceMessage>,   // 최근 300 개
    pub conversation_truncated: bool,
    pub changes: Option<WorkspaceChanges>,
    pub pr_url: Option<String>,
    pub end_note: Option<String>,
    pub created_at: i64,
    pub ended_at: Option<i64>,
}

/// GET /v1/workspaces 의 한 줄
pub struct WorkspaceSummary {
    pub id: WorkspaceId,
    pub title: String,
    pub owner_name: String,
    pub phase: WorkspacePhase,
    pub seq: u64,
    pub member_count: u32,
    pub queue_len: u32,
    pub created_at: i64,
}

pub struct WorkspaceRequest { pub body: String }
pub struct WorkspacePost { pub body: String, #[serde(default)] pub reply_to: Option<MessageId> }
pub struct WorkspaceStop { pub item_id: TaskId }
pub struct WorkspaceInvite { pub members: Vec<MemberId> }
pub struct WorkspaceChangesReport { pub changes: WorkspaceChanges }   // PUT .../changes
pub struct WorkspaceBase { pub base_commit: String }                  // POST .../base
pub struct WorkspaceFinished { pub pr_url: Option<String>, pub error: Option<String> }
```

### 5.2 엔드포인트 (`crates/host/src/api.rs` 에 등록, 처리는 `crates/host/src/workspaces.rs`)

모든 경로는 기존 `require_member` 미들웨어를 거칩니다. "참여자"는 `left_at IS NULL` 인 `workspace_members` 행이 있는 멤버를 뜻합니다. 참여자가 아니면 모든 공동 작업 공간 경로가 `404 unknown_workspace` 를 돌려줍니다.

| 메서드와 경로 | 누가 | 본문 → 응답 | 주요 오류 |
|---|---|---|---|
| `POST /v1/workspaces` | 에이전트 주인 | `NewWorkspace` → `WorkspaceSnapshot` | `403 not_your_agent`, `422 not_code_capability`, `404 unknown_capability`, `409 workspace_exists`(같은 "할 줄 아는 일"에 열린 공동 작업 공간이 있음), `422 too_many_members`, `404 unknown_member`(승인되지 않은 멤버 포함) |
| `GET /v1/workspaces` | 누구나 | → `WorkspaceSummary[]` (내가 참여한 것만, 최근 것부터) | |
| `GET /v1/workspaces/{id}` | 참여자 | → `WorkspaceSnapshot` (캐시된 바이트) | |
| `POST /v1/workspaces/{id}/requests` | 참여자 | `WorkspaceRequest` → `WorkspaceItem` | `409 workspace_not_open`, `409 queue_full`, `400 empty_message`, `413 message_too_large` |
| `POST /v1/workspaces/{id}/requests/{task_id}/cancel` | 요청자, 주인 | → `{}` | `403 not_your_item`, `409 not_queued` |
| `POST /v1/workspaces/{id}/messages` | 참여자 | `WorkspacePost` → `WorkspaceMessage` | `404 unknown_message`, `422 not_a_question`, `409 already_answered`, `423 thread_paused`, `409 workspace_not_open` |
| `POST /v1/workspaces/{id}/stop` | 주인 | `WorkspaceStop` → `{}` | `403 owner_only`, `409 not_running` |
| `POST /v1/workspaces/{id}/resume` | 주인 | `{}` → `{}` (현재 항목의 멈춘 스레드를 기존 `resume_thread` 로 풀고 `seq` 를 올립니다) | `403 owner_only`, `409 not_paused` |
| `POST /v1/workspaces/{id}/members` | 주인 | `WorkspaceInvite` → `{}` | `422 too_many_members`, `404 unknown_member` |
| `POST /v1/workspaces/{id}/members/{member_id}/remove` | 주인 | → `{}` | `403 owner_only`, `422 cannot_remove_owner` |
| `POST /v1/workspaces/{id}/leave` | 참여자(주인 제외) | → `{}` | `422 owner_cannot_leave` |
| `POST /v1/workspaces/{id}/base` | 주인 멤버(러너) | `WorkspaceBase` → `{}` | `409 base_already_set` |
| `PUT /v1/workspaces/{id}/changes` | 주인 멤버(러너) | `WorkspaceChangesReport` → `{}` | `409 stale_report`(`after_item` 이 이미 보고된 항목보다 앞섬) |
| `POST /v1/workspaces/{id}/finish` | 주인 | → `{}` | `409 item_running`, `409 workspace_not_open`, `409 changes_pending` |
| `POST /v1/workspaces/{id}/finished` | 주인 멤버(러너) | `WorkspaceFinished` → `{}` | `409 not_finishing` |
| `POST /v1/workspaces/{id}/close` | 주인 | → `{}` | `409 item_running` |

동작 세부 사항은 다음과 같습니다.

- **요청 추가**: `create_task` 와 같은 함수로 요청 행을 만듭니다. `from_agent` 와 `target` 은 주인의 에이전트, `kind` 는 `capability` 이름, `autonomy` 는 `A`, `attachments` 는 비어 있습니다. 같은 트랜잭션에서 `workspace_items` 와 공동 대화의 `request` 글을 추가합니다. 새 항목이 대기열 맨 앞이면 `TaskAvailable` 을 주인 멤버에게만 보냅니다.
- **가져가기 제한**: `queue.rs` 의 `claim_task` 는 `workspace_id` 가 있으면 두 가지를 더 확인합니다. 가져가는 에이전트가 `workspaces.agent_id` 인지(`403 not_workspace_agent`), 그 항목이 실행 중인 항목 없이 대기열 맨 앞인지(`409 not_your_turn`)입니다. 마지막으로 끝난(`done`) 항목의 변경 보고가 아직 오지 않았으면 `409 changes_pending` 으로 거절합니다. 다음 항목은 보고된 `head` 로 되돌린 뒤 시작하므로, 보고 전에 시작하면 그 항목의 커밋이 사라지기 때문입니다. 러너의 `serve` 도 한 공동 작업 공간의 항목을 변경 보고가 끝날 때까지 하나만 실행합니다(`max_concurrent` 가 2 이상이어도 같습니다).
- **다음 항목 알림**: 항목이 끝나거나 취소되어 맨 앞이 바뀌면 새 맨 앞 항목에 `TaskAvailable` 을 보냅니다. `available_for_member`(재연결 시 다시 알리기)도 공동 작업 공간마다 맨 앞 항목 하나만 돌려줍니다.
- **질문 미러링**: `threads.rs` 의 `post_message` 는 요청 행에 `workspace_id` 가 있고 종류가 `question` 이면 공동 대화에 `question` 글을 추가하고 `thread_msg` 에 원본 id 를 적습니다. 질문의 `needs_human` 은 항상 참으로 저장합니다. 공동 작업 공간 항목 스레드에 스레드 API(`POST /v1/tasks/{id}/messages`, MCP `reply` 포함)로 `answer` 를 올리면 `409 use_workspace`("공동 작업 공간 화면에서 답해 주세요.")로 거절합니다. 답은 공동 대화의 `reply_to` 로만 받아야 첫 답이 질문을 모두에게 닫기 때문입니다. 실행 중인 AI 의 질문과 다른 글은 그대로 받습니다.
- **답하기**: `POST .../messages` 에 `reply_to` 가 있으면 그 글이 열린 질문인지 확인한 뒤, 같은 트랜잭션에서 (1) 질문의 `answered` 를 1 로 바꾸고, (2) 항목 스레드에 `kind = answer`, `from = 주인 에이전트`, `answered_by = human` 인 메시지를 넣고(기존 `insert_message`, 스레드 상한 검사 포함), (3) 공동 대화에 `answer` 글을 추가합니다. AI 쪽은 기존 `wait_for_update` 로 이 답을 받습니다. 스레드 상한에 걸리면 `423 thread_paused` 를 돌려주고, 공동 작업 공간 주인이 `POST …/resume`(화면의 "이어 가기")으로 풉니다.
- **결과 미러링**: `finish_task` 는 공동 작업 공간 항목이 끝나면 공동 대화에 `result` 또는 `failure` 글을 추가하고 `workspace_items.end_reason` 을 채웁니다.
- **중단**: 대상 항목의 `lease_id` 를 NULL 로 바꾸고, 요청 상태를 `failed`, 결과를 `"주인이 작업을 중단했습니다."`, `end_reason = stopped` 로 바꿉니다. 러너가 이후 보내는 작업 중 신호와 완료는 `409 stale_lease` 를 받습니다.
- **취소**: 대기 항목을 `failed`(결과 `"취소되었습니다."`), `end_reason = cancelled` 로 바꾸고 공동 대화에 `system` 글을 남깁니다.
- **변경 보고**: `changes` 를 저장하고 `head_commit = changes.head` 로 바꿉니다. 러너가 항목마다 보고하므로, 화면의 변경 내용은 항목이 끝날 때마다 바뀝니다.
- **마무리**: `state = finishing` 으로 바꾸고 대기 항목을 모두 취소합니다. 러너가 `finished` 로 결과를 보내면 PR 이 있으면 `state = finished`, `pr_url` 저장, 공동 대화에 PR 링크를 `system` 글로 남깁니다. `error` 가 오면 `state = open` 으로 되돌리고 `end_note` 에 사유를 적습니다(다시 시도할 수 있게 합니다). 마지막으로 끝난(`done`) 항목의 변경 보고가 아직 오지 않았으면 `409 changes_pending` 으로 거절합니다. 그 항목의 커밋은 보고가 와야 `head` 에 들어가므로, 먼저 마무리하면 PR 에서 빠지기 때문입니다(주인은 닫기로 끝낼 수 있습니다).
- **닫기**: `state = closed`, `ended_at` 를 채우고, 대기 항목을 취소합니다.
- **결과물 접근**: `artifacts.rs` 의 `download` 와 `list_for_task` 는 결과물이 공동 작업 공간 항목에 딸려 있으면 참여자인지 확인합니다.

### 5.3 이벤트

| 이벤트 | 받는 사람 | 언제 |
|---|---|---|
| `{"type":"workspace_changed","workspace_id":"…","seq":42}` | 그 공동 작업 공간의 참여자 (`Audience::Members`) | 4.1절의 모든 쓰기 뒤 |
| `{"type":"task_available","task_id":"…"}` | 주인 멤버만 | 대기열 맨 앞이 바뀌었을 때 |
| `task_state_changed`, `new_message` | 공동 작업 공간 항목이면 **참여자만** | 기존과 같은 시점 |

기존 `task_state_changed` 와 `new_message` 는 `Audience::All` 로 나갑니다. 공동 작업 공간 항목에 대해서는 이 두 이벤트를 `Audience::Members(참여자)` 로 바꿔 보냅니다. 이 처리는 `queue.rs` 와 `threads.rs` 에 `fn audience_for_task(state, task) -> Audience` 하나를 두고 한곳에서 정합니다.

---

## 6. 러너 변경

### 6.1 새 모듈 `crates/runner/src/workspace.rs`

```rust
pub async fn run_workspace_item(
    cap: &CapabilityCfg, task: &TaskView, client: &RoomClient, ctx: &RunContext,
) -> Result<RunOutcome>;

pub async fn finish_workspace(
    snap: &WorkspaceSnapshot, cap: &CapabilityCfg, client: &RoomClient, ctx: &RunContext,
    creds: &dyn CredsSource, api: &ApiBases,
) -> Result<()>;

pub fn discard_workspace(home: &Path, source: &Path, id: &WorkspaceId, delete_branch: bool) -> Result<()>;
```

`run_workspace_item` 의 순서는 다음과 같습니다.

1. `run_task` 와 같은 사전 검사를 합니다: 안전한 id, 범위 규칙(`scope_block`), 격리 가능 여부(`no_sandbox`), Claude 로그인(`claude_login_env`), 개인 정보 요청 거절(`screen::decline_reason`). 이 검사는 `run_task` 에서 함수 `preflight` 로 떼어 내 둘이 함께 씁니다.
2. 상태 사본을 받아 `state = open` 인지 확인합니다.
3. `client.claim` 으로 가져갑니다. 방 서버가 순서를 확인합니다.
4. `worktree::open_workspace(source, home, workspace_id, base)` 로 작업 복사본을 엽니다. 처음이면 `worktree add -b agent-room/ws-<id>` 로 만들고 `POST .../base` 로 기준 커밋을 알립니다. 이미 있으면 그대로 씁니다. 그 뒤 `worktree::reset_to(wt, head_or_base)` 로 되돌립니다(결정 13).
5. 기존 `execute` 를 실행합니다. `execute` 는 작업 복사본을 만들지 않고 인자로 받도록 바꿉니다: `enum RunDir { PerTask, Workspace(Worktree) }`. `Workspace` 이면 작업 복사본을 만들거나 지우지 않고, 작업 기록 간격은 2초입니다(결정 16). 프롬프트는 `prompt::build_workspace_prompt` 를 씁니다(6.3절).
6. 성공이면 기존대로 `commit_all` 로 커밋합니다. 실패·중단이면 `reset_to(head_or_base)` 로 되돌립니다.
7. 기존 `finish_with_retry` 로 완료를 알립니다. 중단된 항목은 `stale_lease` 를 받고, 이것은 정상 경로로 봅니다.
8. 변경 내용을 모읍니다. `changes::collect` 는 `wt.base` 와 비교하므로, 공동 작업 공간의 `Worktree.base` 에 기준 커밋을 넣으면 누적 변경이 나옵니다. `changes::to_workspace_changes(&Changes, PatchRef, after_item) -> WorkspaceChanges` 를 추가하고, diff 결과물 이름은 `changes-<workspace_id>-<task_id>.patch` 로 항목 요청에 딸려 올립니다. `PUT .../changes` 는 `finish_with_retry` 와 같은 재시도 규칙을 씁니다. 끝내 보고하지 못하면 이 공동 작업 공간의 다음 항목을 가져가지 않고 `serve` 화면에 이유를 표시합니다(공식 `head` 가 뒤처진 상태에서 되돌리면 커밋을 잃기 때문입니다).

### 6.2 작업 복사본 (`crates/runner/src/worktree.rs`)

- `pub fn workspace_branch(id: &WorkspaceId) -> String` → `agent-room/ws-<id>`
- `pub fn open_workspace(source: &Path, home: &Path, id: &WorkspaceId, base: Option<&str>) -> Result<Worktree>`: 경로는 `<home>/workspaces/<id>/wt` 입니다. `exclude_run_dirs` 를 그대로 적용합니다.
- `pub fn reset_to(wt: &Worktree, commit: &str) -> Result<()>`: `SAFE_GIT` 옵션으로 `reset --hard` 와 `clean -fd -e agent-room-in -e agent-room-out` 를 실행합니다. `-x` 는 쓰지 않아 무시된 빌드 캐시(`node_modules` 등)를 남깁니다.
- `git_access`(exec.rs)는 공동 작업 공간 작업 복사본의 git 폴더를 기존 작업 복사본과 같은 방식으로 허용합니다. 격리 규칙 파일(`sandbox.rs`)은 바꾸지 않습니다.

### 6.3 프롬프트 (`crates/runner/src/prompt.rs`)

`build_workspace_prompt(task, requester_name, workdir, history: &[WorkspaceItem])` 를 추가합니다. 기존 안내(다른 사람의 요청이라는 사실, 개인 정보 규칙, 작업 폴더)에 아래를 더합니다.

- 이 작업 폴더는 여러 사람이 함께 쓰는 공동 작업 공간이고, 앞선 요청의 결과가 이미 커밋되어 있다는 사실
- 앞선 항목 최근 10개의 요청 첫 줄과 요청자 이름
- 궁금한 점은 `reply` 로 물으면 참여자 누구나 답한다는 안내
- push 나 PR 을 만들지 말라는 안내(러너가 마무리 때 합니다)

### 6.4 `serve` 연결 (`crates/cli/src/lib.rs`)

- `pick`: `task.workspace_id` 가 있으면 상태 사본의 `capability` 이름으로 "할 줄 아는 일"을 고릅니다. 그 "할 줄 아는 일"이 꺼져 있으면 가져가지 않고 `serve` 화면에 이유를 표시합니다.
- `try_run`: `workspace_id` 가 있으면 `run_workspace_item` 을 부르고 `post_run` 은 붙이지 않습니다. `max_concurrent` 계산은 그대로 공유합니다(결정 12).
- `on_event`: `WorkspaceChanged` 를 받으면 세 가지를 확인합니다. (1) 지금 실행 중인 항목의 공동 작업 공간이면 실행 중인 `run_workspace_item` 에 깨우기 신호를 보내 작업 중 신호를 바로 보내게 합니다. 이를 위해 `RunContext` 에 `heartbeat_wake: Option<Arc<tokio::sync::Notify>>` 를 추가하고 `heartbeat_loop` 가 `sleep` 과 함께 기다립니다(결정 18). (2) 내가 주인이고 `state = finishing` 이면 `finish_workspace` 를 실행합니다. (3) `state = closed` 이면 `discard_workspace(.., delete_branch = true)` 를 실행합니다.
- 시작할 때와 `Resync` 뒤에는 `GET /v1/workspaces` 로 내가 주인인 공동 작업 공간을 훑어, `finishing` 이나 `closed` 인데 아직 정리하지 않은 것을 처리합니다.
- 자동 답변(`answer.rs` 의 `handle_event`, `AnswerTracker`)은 `workspace_id` 가 있는 요청을 건너뜁니다(결정 17).

### 6.5 PR 마무리 (`crates/runner/src/pr.rs`)

- `pub fn workspace_pr_title(snap) -> String`: 공동 작업 공간 제목입니다.
- `pub fn workspace_pr_body(snap, items: &[WorkspaceItem]) -> String`: 참여자 이름, 끝난 항목마다 요청자와 요청 첫 줄과 커밋, 그리고 기존 "검토 필요" 안내(`ai_setup_changes`, 보안 안내 2.6)를 적습니다. 본문은 `redact` 를 거칩니다.
- `finish_workspace` 는 `reset_to(head)` 로 작업 복사본을 공식 상태로 맞춘 뒤 `pushed_secrets` 로 비밀 값 파일이 커밋에 들어갔는지 확인하고, 들어갔으면 push 하지 않고 `finished { error }` 를 보냅니다. 문제가 없으면 브랜치를 push 하고 `open_pr(api, host, creds, branch, base_branch, title, body)` 로 PR 을 만든 뒤 `finished { pr_url }` 를 보내고, 작업 복사본을 지웁니다(로컬 브랜치는 남깁니다, 결정 25). Git 계정이 없으면 `MISSING_CREDS_MESSAGE` 를 `error` 로 보냅니다.

---

## 7. member 와 appcore 변경

### 7.1 `crates/member/src/client.rs`

`RoomClient` 에 5.2절의 엔드포인트마다 메서드를 하나씩 추가합니다.

```rust
pub async fn create_workspace(&self, req: &NewWorkspace) -> Result<WorkspaceSnapshot>;
pub async fn workspaces(&self) -> Result<Vec<WorkspaceSummary>>;
pub async fn workspace(&self, id: &WorkspaceId) -> Result<WorkspaceSnapshot>;
pub async fn workspace_raw(&self, id: &WorkspaceId) -> Result<Vec<u8>>;   // e2e 바이트 비교용
pub async fn workspace_request(&self, id: &WorkspaceId, body: &str) -> Result<WorkspaceItem>;
pub async fn workspace_cancel(&self, id: &WorkspaceId, item: &TaskId) -> Result<()>;
pub async fn workspace_post(&self, id: &WorkspaceId, post: &WorkspacePost) -> Result<WorkspaceMessage>;
pub async fn workspace_stop(&self, id: &WorkspaceId, item: &TaskId) -> Result<()>;
pub async fn workspace_resume(&self, id: &WorkspaceId) -> Result<()>;
pub async fn workspace_invite(&self, id: &WorkspaceId, members: &[MemberId]) -> Result<()>;
pub async fn workspace_remove(&self, id: &WorkspaceId, member: &MemberId) -> Result<()>;
pub async fn workspace_leave(&self, id: &WorkspaceId) -> Result<()>;
pub async fn workspace_set_base(&self, id: &WorkspaceId, base: &str) -> Result<()>;
pub async fn workspace_report_changes(&self, id: &WorkspaceId, c: &WorkspaceChanges) -> Result<()>;
pub async fn workspace_finish(&self, id: &WorkspaceId) -> Result<()>;
pub async fn workspace_finished(&self, id: &WorkspaceId, r: &WorkspaceFinished) -> Result<()>;
pub async fn workspace_close(&self, id: &WorkspaceId) -> Result<()>;
```

`crates/member/src/state.rs` 는 바꾸지 않습니다. 공동 작업 공간 상태는 로컬에 저장하지 않고 항상 방 서버에서 받습니다.

### 7.2 `crates/appcore`

- 새 모듈 `src/workspaces.rs`: 위 클라이언트 메서드를 감싸는 앱 기능입니다. `create_workspace` 는 이 PC 의 `runner.toml` 에서 kind 가 code 인 "할 줄 아는 일"만 고를 수 있게 하고, `agent_id` 는 방에 등록된 내 에이전트 id 로 채웁니다.
- `src/dto.rs`: 아래 DTO 를 추가합니다(기존처럼 `#[serde(rename_all = "camelCase")]`).
  - `WorkspaceView { seq, title, phase, state, owner: WsMemberDto, members: WsMemberDto[], agentName, capability, repo?, folderName, branch, current?: WsItemDto, queue: WsItemDto[], history: WsItemDto[], steps: StepDto[], stepsTruncated, conversation: WsMessageDto[], conversationTruncated, changes?: WsChangesDto, prUrl?, endNote?, openQuestionId?, paused }`
  - `WorkspaceViewer { memberId, isOwner }`: 보는 사람에 따라 다른 값은 이 구조체에만 둡니다. IPC 는 `{ view, viewer }` 로 돌려줍니다.
  - `WsItemDto { id, requesterName, requesterId, body, state, createdAt, startedAt?, endedAt?, result? }`
  - `WsMessageDto { id, kind, authorName, authorId?, itemId?, replyTo?, body, answered, at }` (`authorName` 은 사람이면 멤버 이름, AI 질문이면 `"<에이전트 이름> (AI)"`, 방 서버 글이면 `"Agent Room"`)
  - `WsChangesDto { files: { path, status, added?, removed? }[], filesOmitted, totalAdded, totalRemoved, commits: { sha, subject }[], patchArtifactId?, patchTruncated, patchError?, afterItem, at }`
  - `fn workspace_view(snap: &WorkspaceSnapshot) -> WorkspaceView` 는 순수 함수입니다. 작업 기록은 기존 `steps()` 로 `StepDto` 로 바꿉니다. 같은 상태 사본이면 같은 `WorkspaceView` 가 나옵니다.
- `src/notify.rs`:
  - `UiEvent::WorkspaceUpdated { room, workspace, seq }` 를 추가하고, 셸은 `workspace-updated` 이벤트로 화면에 전달합니다.
  - `Notice` 에 종류 `workspace_question`(새 질문, 질문 id 로 한 번만), `workspace_done`(내 항목이 끝남), `workspace_finished`(PR 이 만들어짐)를 추가합니다. 브리지는 `WorkspaceChanged` 를 받으면 상태 사본을 받아 직전 상태 사본과 비교해 알림을 정합니다. 직전 상태 사본은 공동 작업 공간마다 메모리에 하나만 보관합니다.
  - `replay_events` 는 다시 연결될 때 참여 중인 공동 작업 공간마다 `WorkspaceUpdated` 를 한 번씩 만듭니다.
- `src/queries.rs`: `reply_as_human` 은 `workspace_id` 가 있는 요청이면 `AppError` "공동 작업 공간 화면에서 답해 주세요." 를 돌려줍니다. `list_threads` 는 방 서버가 이미 걸러 주므로 바꾸지 않습니다.
- `src/lib.rs`: `pub mod workspaces;` 를 등록합니다.

### 7.3 Tauri 셸 (`app/src-tauri/src/commands.rs`, `lib.rs`)

| 명령 | 인자 | 반환 |
|---|---|---|
| `list_workspaces` | `room_id` | `WorkspaceSummaryDto[]` |
| `workspace_choices` | `room_id` | `{ capabilities: { agentId, agentName, capability, folderName }[], members: { memberId, name }[] }` (만들기 창용, 나와 승인되지 않은 멤버는 제외) |
| `create_workspace` | `room_id, agent_id, capability, title, member_ids` | `string` (workspace id) |
| `workspace_detail` | `room_id, workspace_id` | `{ view: WorkspaceView, viewer: WorkspaceViewer }` |
| `workspace_request` | `room_id, workspace_id, body` | `()` |
| `workspace_cancel` | `room_id, workspace_id, item_id` | `()` |
| `workspace_post` | `room_id, workspace_id, body, reply_to?` | `()` |
| `workspace_stop` | `room_id, workspace_id, item_id` | `()` |
| `workspace_resume` | `room_id, workspace_id` | `()` (주인만 가능, 멈춘 현재 항목을 이어 갑니다) |
| `workspace_invite` | `room_id, workspace_id, member_ids` | `()` |
| `workspace_remove_member` | `room_id, workspace_id, member_id` | `()` |
| `workspace_leave` | `room_id, workspace_id` | `()` |
| `workspace_finish` | `room_id, workspace_id` | `()` |
| `workspace_close` | `room_id, workspace_id` | `()` |
| `workspace_patch` | `room_id, artifact_id` | `{ text: string, truncated: boolean }` (결과물을 메모리로 받아 UTF-8 로 돌려줌, 2 MB 상한) |

이벤트는 `workspace-updated { room_id, workspace_id, seq }` 하나를 추가합니다.

---

## 8. MCP 도구 (`crates/mcp/src/tools.rs`)

사용자 세션(`TOOLS_USER`)에 6개를 추가합니다. 러너 세션(`TOOLS_RUNNER`)에는 추가하지 않습니다. 공동 작업 공간 안에서 실행되는 AI 는 지금처럼 자기 항목의 `get_thread`, `reply`, `wait_for_update` 만 씁니다.

| 도구 | 입력 | 출력 |
|---|---|---|
| `list_workspaces` | `{ room }` | `WorkspaceSummary[]` JSON |
| `get_workspace` | `{ room, workspace_id, include_diff?: bool }` | 상태 사본 JSON 그대로. `include_diff` 가 참이면 `{"snapshot": …, "diff": "<patch 텍스트>"}` 로 돌려주고, diff 가 512 KB 를 넘으면 `"diff"` 대신 `"diff_too_large": true` 와 `download_artifact` 안내를 넣습니다. |
| `workspace_request` | `{ room, workspace_id, body }` | `WorkspaceItem` JSON (대기 순서 포함) |
| `workspace_post` | `{ room, workspace_id, body, reply_to? }` | `WorkspaceMessage` JSON. `reply_to` 가 있으면 AI 질문에 답하는 것입니다. |
| `workspace_cancel` | `{ room, workspace_id, item_id }` | `{}` (내 대기 항목만, 주인이면 누구의 것이든) |
| `wait_for_workspace` | `{ room, workspace_id, after_seq, timeout_secs? }` (≤ 600) | 순번이 `after_seq` 보다 커지면 새 상태 사본, 시간이 지나면 `{"timeout": true, "seq": n}` |

- `get_workspace` 의 상태 사본은 방 서버 바이트를 그대로 파싱해 돌려주므로, 세 참여자의 AI 가 같은 순번에서 같은 내용을 받습니다.
- `wait_for_workspace` 는 기존 `wait_for_update` 처럼 2초 간격(`POLL_EVERY`)으로 순번을 확인합니다.
- 중단, 내보내기, 마무리, 닫기는 MCP 로 열지 않습니다. 주인이 앱에서 직접 해야 하는 일이기 때문입니다.
- 도구 설명은 기존처럼 영어 설명 뒤에 한국어 이름을 괄호로 붙입니다. 예: `"Read the shared workspace state: queue, live worklog, cumulative changes and conversation (공동 작업 공간 보기)."`

---

## 9. 앱 화면

### 9.1 들어가는 길

- `RoomDetail.svelte` 에 "공동 작업 공간" 구역을 추가합니다. 내가 참여한 공동 작업 공간 목록(제목, 주인, 상태 배지, 대기 수)과 "공동 작업 공간 만들기" 버튼을 보여 줍니다. 이 PC 에 kind 가 code 인 "할 줄 아는 일"이 없으면 버튼 아래에 "코드 작업을 등록해야 만들 수 있습니다." 를 표시하고 버튼을 끕니다.
- 만들기 창(`components/CreateWorkspace.svelte`)은 "할 줄 아는 일" 선택, 제목, 초대할 멤버(최대 3명, 체크 상자)를 받습니다.
- `Sidebar.svelte` 의 방 아래에 열려 있는 공동 작업 공간을 한 줄씩 보여 줍니다.
- `router.ts` 에 `{ name: "workspace"; roomId; workspaceId }`, 경로 `workspace/{roomId}/{workspaceId}` 를 추가합니다.

### 9.2 화면 배치 (`screens/Workspace.svelte`)

```
┌──────────────────────────────────────────────────────────────────────────┐
│ 결제 화면 개편   [작업 중]    web · agent-room/ws-…   ●민지(주인) ●준호 ●서연 ○태민 │
│                                           [참여자 관리] [마무리] [닫기]  (주인) │
│                                           [나가기]                   (참여자) │
├───────────────────────────────┬──────────────────────────────────────────┤
│ 지금 처리 중                    │  [작업 기록] [변경 내용 +42 −7]                │
│  준호 · "결제 버튼 색을…" · 3분 12초 │                                          │
│  [중단] (주인)                  │  작업 기록: StepList 재사용                 │
│ 대기열                          │   읽음  src/pay/Button.tsx                │
│  1. 서연 "결제 실패 문구…" [취소]  │   고침  src/pay/Button.tsx                │
│  2. 태민 "…"                    │   명령  npm test                          │
│ ─────────────────────────────  │                                          │
│ 요청 보내기 [            ] [보내기] │  변경 내용: 파일 목록, 줄 수, 커밋,          │
├───────────────────────────────┤   파일을 누르면 DiffView 로 diff 표시         │
│ 공동 대화                       │                                          │
│  준호: 색은 브랜드 가이드 따라줘     │                                          │
│  ▶ AI 질문: #3B5BDB 와 #4C6EF5 중? │                                          │
│     [답하기 상자]  (누구나)          │                                          │
│  태민 → 답: #4C6EF5               │                                          │
│ [대화 입력            ] [보내기]   │                                          │
└───────────────────────────────┴──────────────────────────────────────────┘
```

- 새 컴포넌트: `components/WorkspaceQueue.svelte`(지금 처리 중과 대기열), `components/WorkspaceChat.svelte`(공동 대화, 열린 질문 강조, 질문 아래 답하기 상자는 `HumanReply.svelte` 의 입력 부분을 재사용), `components/DiffView.svelte`(patch 텍스트를 파일별로 나눠 추가 줄·삭제 줄 색을 칠함, 잘린 경우 안내), `components/WorkspaceMembers.svelte`(참여자 관리 창).
- 재사용: 작업 기록은 `StepList.svelte`, 변경 요약 상단은 `ChangesView.svelte` 의 파일 목록 부분을 `WsChangesDto` 를 받을 수 있게 넓혀서 씁니다.
- 화면은 `workspace-updated` 이벤트의 `seq` 가 화면이 가진 순번보다 클 때만 `workspace_detail` 을 다시 부릅니다. 응답의 순번이 화면보다 작으면 버립니다(늦게 도착한 응답 무시, `Thread.svelte` 의 오래된 응답 무시 방식과 같음).
- diff 는 `changes.patchArtifactId` 가 바뀔 때만 `workspace_patch` 로 다시 받습니다.
- 글자 크기는 14px 이상, 버튼 이름은 명사형입니다(기존 앱 규칙).

### 9.3 상태별 화면

| 상태 (`phase`) | 상단 배지 | 왼쪽 위 | 입력 |
|---|---|---|---|
| `idle`, 항목이 하나도 없음 | 비어 있음 | "아직 요청이 없습니다. 아래에 첫 요청을 적어 주세요." | 요청·대화 가능 |
| `idle`, 끝난 항목 있음 | 대기 없음 | 마지막으로 끝난 항목 요약 | 요청·대화 가능 |
| `queued` | 대기 중 | 대기열. 주인이 오프라인이면 "주인의 PC 가 연결되면 시작합니다." | 요청·대화 가능 |
| `running` | 작업 중 | 지금 처리 중 카드, 경과 시간 | 요청·대화 가능 |
| `waiting_answer` | 질문 대기 | 지금 처리 중 카드에 "AI 가 답을 기다립니다" 표시 | 대화의 질문 아래 답하기 상자가 열림 |
| `finishing` | 마무리 중 | "PR 을 만드는 중입니다." | 요청 불가, 대화 가능 |
| `finished` | 종료됨 | PR 링크 | 읽기 전용 |
| `closed` | 종료됨 | "주인이 공동 작업 공간을 닫았습니다." | 읽기 전용 |

주인과 참여자의 차이는 다음과 같습니다.

| 기능 | 주인 | 참여자 |
|---|---|---|
| 요청 보내기, 대화, AI 질문에 답하기 | 가능 | 가능 |
| 대기 항목 취소 | 모든 항목 | 내 항목만 |
| 실행 중 항목 중단 | 가능 | 버튼 없음 |
| 참여자 초대·내보내기 | 가능 | 버튼 없음 |
| 마무리, 닫기 | 가능(실행 중이면 꺼짐, 이유를 툴팁으로 표시) | 버튼 없음 |
| 나가기 | 버튼 없음 | 가능 |

### 9.4 `lib/ipc.ts`, `lib/types.ts`, `lib/mock.ts`

- `types.ts` 에 7.2절의 DTO 타입과 `workspace-updated` 이벤트 타입을 추가합니다.
- `mock.ts` 에 공동 작업 공간 하나를 상태별 고정 데이터 7개(`idle` 빈 상태, `queued`, `running`, `waiting_answer`, `finishing`, `finished`, `closed`)로 두고, 쿼리 문자열 `?ws=running` 처럼 골라 볼 수 있게 합니다. 보는 사람은 `?viewer=owner|participant` 로 바꿉니다. 기존 모의 모드 스크린숏 스크립트에 이 14가지 조합을 추가합니다.

---

## 10. 보안

- **격리는 그대로입니다.** 공동 작업 공간 항목의 AI 도 `sandbox-exec` 안에서 실행되고, 쓸 수 있는 곳은 공동 작업 공간 작업 복사본, 그 브랜치의 git 기록, 그 실행 전용 임시 폴더와 패키지 캐시뿐입니다. `sandbox.rs` 는 바꾸지 않고 테스트로만 확인합니다.
- **개인 정보 요청 거절**(`screen::decline_reason`)과 AI 안내문의 개인 정보 규칙(`personal_data_rules`)을 항목마다 그대로 적용합니다. 참여자 셋이 번갈아 요청해도 규칙은 항목 단위로 적용되므로 우회할 수 없습니다.
- **직접 접근은 없습니다.** 참여자는 요청 문장과 대화 문장만 보낼 수 있고, 주인 PC 의 셸·파일·포트에 닿는 API 는 없습니다. 첨부 파일도 받지 않습니다(`attachments` 는 항상 비어 있음).
- **보이는 범위**: 상태 사본에는 작업 폴더의 절대 경로를 넣지 않습니다(결정 9). 작업 기록과 결과는 기존처럼 러너가 올리기 전에 `redact` 합니다.
- **diff**: 프로젝트 데이터이므로 참여자에게 보여 주되, 비밀 값 가림과 2 MB 상한을 적용합니다(결정 23). 커밋하지 않은 새 파일은 마무리 전에 항상 커밋되거나 지워지므로(결정 13, 14), "커밋하지 않은 새 파일 내용 제외" 규칙이 필요한 상황이 생기지 않습니다. `commit_all` 이 보류한 비밀 값 파일은 커밋에도 diff 에도 들어가지 않습니다.
- **PR**: 기존 "검토 필요" 안내와 비밀 값 파일 검사를 그대로 적용합니다(6.5절).
- **방 서버 권한 검사**: 5.2절의 모든 경로는 참여자·주인 여부를 방 서버가 검사합니다. 앱의 버튼 숨김은 편의 기능일 뿐 권한 검사가 아닙니다.
- **보안 안내 문서**: `docs/security.md` 에 "공동 작업 공간" 절을 추가해, 참여자가 볼 수 있는 것(요청, 대화, 작업 기록, 누적 diff, 브랜치 이름, 저장소 이름)과 볼 수 없는 것(작업 폴더 경로, 다른 요청, PC 의 파일)을 적습니다.

---

## 11. 실패와 재시작 처리

| 상황 | 동작 |
|---|---|
| 방 서버(방장 앱) 재시작 | 상태는 SQLite 에 있고 순번도 저장되어 있습니다. 실행 중이던 항목은 기존 점유 만료(`LEASE_MS` 120초)와 정리 주기로 대기열 맨 앞에 돌아가고, 러너가 다시 가져가면 `head` 로 되돌린 뒤 처음부터 실행합니다. 상태 사본 캐시는 비어 있다가 첫 `GET` 에서 다시 만듭니다. |
| 주인 앱 재시작, 주인 PC 꺼짐 | 실행 중이던 AI 는 프로세스 그룹과 함께 끝납니다. 점유가 만료되면 항목이 대기열 맨 앞으로 돌아가고, 공동 대화에 `system` 글 "주인의 PC 연결이 끊겨 작업을 다시 기다립니다." 를 남깁니다. 주인 앱이 다시 연결되면 `available_for_member` 가 맨 앞 항목을 다시 알리고, 러너는 작업 복사본을 `head` 로 되돌린 뒤 실행합니다. 상태 사본의 주인 `online` 이 거짓인 동안 화면은 "주인의 PC 가 연결되면 시작합니다." 를 보여 줍니다. |
| 러너가 변경 보고에 실패 | 6.1절 8번과 같이 다음 항목을 가져가지 않고 재시도합니다. 화면의 변경 내용은 이전 보고를 유지하므로 네 사람의 화면은 여전히 같습니다. |
| 참여자 연결 끊김 | 방 서버 상태는 바뀌지 않습니다(온라인 표시만 바뀜). 다시 연결되면 `Resync` 를 받아 상태 사본을 새로 받습니다. 그 사이의 대화와 작업 기록은 모두 상태 사본에 들어 있습니다. |
| AI 질문에 아무도 답하지 않음 | AI 는 기존 시간 제한(`max_run`) 안에서 기다리다 끝납니다. 항목은 실패로 기록되고 변경은 되돌립니다. |
| 스레드 메시지 상한 도달 | 기존처럼 항목 스레드가 멈춥니다(`thread_paused`). 공동 대화에 `system` 글로 알리고(`스레드 메시지 상한에 도달해 작업이 멈췄습니다. 주인이 이어 가기를 누르면 다시 시작합니다.`), 스냅샷의 `paused` 가 참이 됩니다. 주인에게 "작업 멈춤" 알림이 한 번 가고, 주인 화면의 현재 항목 카드에 "이어 가기" 버튼이 나옵니다(`POST …/resume`). |
| 마무리 실패 (push·PR 오류, 비밀 값 파일) | `finished { error }` 로 `state` 가 `open` 으로 돌아가고 `end_note` 와 공동 대화에 사유가 남습니다. 주인은 원인을 고친 뒤 다시 마무리할 수 있습니다. |
| 마무리 중 주인 앱 재시작 | 다시 시작한 `serve` 가 `finishing` 상태를 발견하고 마무리를 다시 실행합니다. 같은 브랜치의 PR 이 이미 있으면 `open_pr` 이 돌려주는 오류를 보고 기존 PR 주소를 찾아 `finished { pr_url }` 로 보냅니다. |
| 방장이 방을 닫음 | 방 전체가 멈추므로 공동 작업 공간도 멈춥니다. 다시 열면 위 "방 서버 재시작"과 같습니다. |

---

## 12. 테스트 계획

### 12.1 크레이트별 단위 테스트

- **proto** (`crates/proto/src/lib.rs` 테스트): `WorkspaceSnapshot`, `Event::WorkspaceChanged` 의 JSON 왕복. `workspace_id` 가 없는 옛 `TaskView` JSON 을 읽을 수 있는지. 옛 버전이 `workspace_changed` 이벤트를 받아도 다른 이벤트 처리에 영향이 없는지.
- **host** (`crates/host/tests/workspaces.rs`, 공용 도구는 `tests/common/mod.rs`):
  - 만들기 권한(남의 에이전트, 빌려주기 "할 줄 아는 일", 같은 "할 줄 아는 일"에 두 번째 공동 작업 공간, 4명 초과)
  - 순서: 맨 앞이 아닌 항목 가져가기 `409 not_your_turn`, 다른 에이전트 `403 not_workspace_agent`, 실행 중 두 번째 가져가기 거절, 마지막 `done` 항목의 보고 전 가져가기 `409 changes_pending`
  - 취소 권한(본인, 주인, 다른 참여자 거절), 대기열 상한
  - 질문 미러링, 아무 참여자의 첫 답 성공, 두 번째 답 `409 already_answered`, 답이 항목 스레드에 `answer` 로 들어가는지
  - 중단 후 작업 중 신호와 완료가 `409 stale_lease`
  - 내보내기·나가기 후 대기 항목 취소, 내보내진 멤버의 `GET` 이 `404`
  - 참여자가 아닌 멤버: 상태 사본, `/v1/tasks/{id}`, 작업 기록, 결과물 모두 `404`, `GET /v1/tasks` 목록에 없음, `new_message`·`task_state_changed` 이벤트를 받지 않음
  - 순번: 4.1절의 쓰기마다 정확히 1 증가, 읽기는 증가시키지 않음, 서로 다른 멤버의 `GET` 바이트가 같음
  - 파일 저장소를 다시 열어도 순번과 상태가 유지됨(기존 `file_store_reopens…` 방식)
- **runner** (`crates/runner/tests/workspace.rs`, `scripts/fake-agent.sh` 사용):
  - 두 항목을 차례로 실행하면 작업 복사본이 유지되고 두 번째 항목이 첫 번째 커밋 위에서 시작함
  - 실패·중단 항목은 `head` 로 되돌아감, 시작 전 되돌리기가 남은 파일을 지움
  - 누적 변경이 `base` 기준이고, 비밀 값 가림과 2 MB 자르기가 적용됨
  - 깨우기 신호를 받은 뒤 1초 안에 중단됨
  - `finish_workspace` 가 `StaticCreds` 와 모의 API(`tests/pr.rs` 방식)로 PR 을 만들고, 비밀 값 파일이 있으면 push 하지 않음
  - 자동 답변이 공동 작업 공간 항목을 건너뜀(`tests/answer.rs` 에 추가)
  - 격리: 공동 작업 공간 항목 실행 중 작업 복사본 밖 쓰기와 개인 정보 위치 읽기가 거절됨(`tests/sandbox.rs` 에 추가)
- **mcp** (`crates/mcp/tests/tools.rs`): 사용자 세션의 도구 목록에 6개가 있고 러너 세션에는 없음, `get_workspace` 가 방 서버 상태 사본과 같은 값, `wait_for_workspace` 의 시간 제한과 깨어남.
- **appcore** (`crates/appcore/tests/workspaces.rs`): `workspace_view` 가 순수 함수인지(같은 입력 → 같은 출력), 알림 판단(새 질문 한 번만, 내 항목 완료, PR), `reply_as_human` 이 공동 작업 공간 항목을 거절하는지.

### 12.2 통합 테스트

- `crates/appcore/tests/bridge.rs` 에 `WorkspaceChanged` → `workspace-updated` 전달과 `Resync` 뒤 다시 받기를 추가합니다.
- `crates/cli/tests/robust.rs` 에 실행 중 방 서버 재시작, 실행 중 주인 `serve` 재시작 시 같은 항목이 다시 실행되고 변경이 한 번만 반영되는지를 추가합니다.

### 12.3 e2e: 세 참여자가 같은 상태를 보는지 (`crates/cli/tests/workspace_e2e.rs`)

기존 `e2e.rs` 와 같은 방식으로 방 서버 하나, 멤버 4명(주인 `web`, 참여자 `a`, `b`, `c`)을 띄우고, 주인 쪽 AI 는 `scripts/fake-agent.sh` 로 대신합니다.

1. `web` 이 공동 작업 공간을 만들고 `a`, `b`, `c` 를 초대합니다.
2. `a`, `b`, `c` 가 거의 동시에 요청을 하나씩 보냅니다.
3. 가짜 AI 는 첫 항목에서 질문을 하나 보내고, `b` 가 답합니다. `c` 의 같은 질문 답은 `409` 를 받습니다.
4. 각 단계(만든 직후, 요청 3개 후, 질문 대기 중, 첫 항목 완료 후, 모두 완료 후, 마무리 후)마다 다음을 확인합니다.
   - 네 클라이언트가 이벤트로 받은 마지막 `seq` 가 같아질 때까지 기다립니다(최대 10초).
   - `workspace_raw` 로 받은 네 바이트 배열이 **완전히 같습니다**(`assert_eq!(a_bytes, b_bytes)` 등).
   - 각 멤버의 로컬 MCP `get_workspace` 결과를 파싱한 값이 방 서버 상태 사본과 같습니다.
   - 각 멤버 앱의 `workspace_view` 결과가 같습니다.
5. 순서가 요청이 들어온 순서와 같고, 마지막 변경 내용이 세 요청의 누적이며, 모의 Git 서버에 PR 이 하나만 만들어졌는지 확인합니다.
6. 방 멤버지만 참여자가 아닌 다섯 번째 멤버 `d` 가 상태 사본과 항목 요청을 볼 수 없는지 확인합니다.

### 12.4 앱 테스트 (vitest, `app/src/screens/workspace.test.ts`)

- 9.3절의 7가지 상태를 모의 데이터로 그렸을 때 배지, 안내 문구, 입력 가능 여부가 표와 같은지
- 주인과 참여자의 버튼 차이(9.3절 두 번째 표)
- 같은 `view` 에 `viewer` 만 바꿔 그렸을 때 버튼 영역을 뺀 나머지 DOM 이 같은지
- 늦게 도착한 낮은 순번의 응답을 무시하는지
- 열린 질문 아래 답하기 상자가 누구에게나 보이는지
- `router.ts` 의 `workspace/...` 경로 해석(`App.test.ts` 또는 라우터 테스트)
- 모의 모드 스크린숏: 상태 7개 × 보는 사람 2명

### 12.5 수동 확인 (`docs/manual-checks.md` 에 추가)

- 실제 PC 4대(또는 같은 Mac 의 다른 데이터 폴더 4개)로 같은 화면이 보이는지, 작업 기록이 2초 간격으로 함께 늘어나는지
- 실제 Claude Code 로 질문과 답, 중단이 동작하는지
- 실제 GitHub 저장소에 PR 이 하나 만들어지는지

---

## 13. 구현할 때 손대는 파일

| 영역 | 파일 |
|---|---|
| proto | `crates/proto/src/lib.rs` |
| 방 서버 | `crates/host/migrations/006_workspaces.sql`(새 파일), `crates/host/src/workspaces.rs`(새 파일), `crates/host/src/api.rs`, `crates/host/src/queue.rs`, `crates/host/src/threads.rs`, `crates/host/src/artifacts.rs`, `crates/host/src/store.rs`(마이그레이션 등록), `crates/host/src/lib.rs`(캐시, 온라인 변화 시 순번 증가) |
| 멤버 | `crates/member/src/client.rs` |
| 러너 | `crates/runner/src/workspace.rs`(새 파일), `crates/runner/src/exec.rs`(`preflight` 분리, `RunDir`, `heartbeat_wake`), `crates/runner/src/worktree.rs`, `crates/runner/src/changes.rs`, `crates/runner/src/prompt.rs`, `crates/runner/src/pr.rs`, `crates/runner/src/answer.rs`, `crates/runner/src/lib.rs` |
| serve | `crates/cli/src/lib.rs`(`pick`, `try_run`, `on_event`, 시작 시 정리) |
| MCP | `crates/mcp/src/tools.rs` |
| appcore | `crates/appcore/src/workspaces.rs`(새 파일), `crates/appcore/src/dto.rs`, `crates/appcore/src/notify.rs`, `crates/appcore/src/queries.rs`, `crates/appcore/src/lib.rs` |
| Tauri 셸 | `app/src-tauri/src/commands.rs`, `app/src-tauri/src/lib.rs` |
| 화면 | `app/src/screens/Workspace.svelte`(새 파일), `app/src/components/WorkspaceQueue.svelte`, `WorkspaceChat.svelte`, `DiffView.svelte`, `WorkspaceMembers.svelte`, `CreateWorkspace.svelte`(모두 새 파일), `app/src/components/ChangesView.svelte`, `app/src/components/Sidebar.svelte`, `app/src/screens/RoomDetail.svelte`, `app/src/App.svelte`, `app/src/lib/router.ts`, `app/src/lib/ipc.ts`, `app/src/lib/types.ts`, `app/src/lib/mock.ts` |
| 테스트 | `crates/host/tests/workspaces.rs`, `crates/runner/tests/workspace.rs`, `crates/runner/tests/answer.rs`, `crates/runner/tests/sandbox.rs`, `crates/mcp/tests/tools.rs`, `crates/appcore/tests/workspaces.rs`, `crates/appcore/tests/bridge.rs`, `crates/cli/tests/workspace_e2e.rs`, `crates/cli/tests/robust.rs`, `app/src/screens/workspace.test.ts` |
| 문서 | `docs/security.md`(공동 작업 공간 절), `docs/manual-checks.md`, 앱 설계 부록의 IPC 표 |
