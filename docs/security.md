# Agent Room 보안 안내: 내 개인 정보는 어떻게 보호되나요

Agent Room 은 같은 사무실 동료가 보낸 요청을 내 PC 의 AI(Claude Code, Codex)가 처리하게 해 줍니다. 그래서 다른 사람이 보낸 요청 때문에 실행된 AI 가 내 카카오톡 대화나 브라우저에 저장된 비밀번호를 읽어 보내는 일이 생기지 않도록, 이 문서에 적은 장치를 여러 겹으로 두었습니다.

이 문서는 PC 주인이 읽는 설명서입니다. 무엇이 보호되고, 무엇은 일부러 공유할 수 있게 두었으며, 그래도 남아 있는 위험은 무엇인지 설명합니다.

## 1. 보호하는 개인 정보

다른 사람의 요청으로 실행된 AI 는 아래 정보를 읽거나 바꿀 수 없습니다.

| 종류 | 예시 | 위치 |
|---|---|---|
| 메신저 대화 | 카카오톡, 슬랙 DM, iMessage, 텔레그램, 디스코드 | `~/Library/Messages`, `~/Library/Containers`, `~/Library/Group Containers`, `~/Library/Application Support` |
| 메일 | 메일 앱의 받은 편지함 | `~/Library/Mail` |
| 브라우저 데이터 | 저장된 비밀번호, 쿠키, 방문·검색 기록, 북마크, 다운로드 목록 (Chrome, Safari, Edge, Firefox, Arc, Whale) | `~/Library/Application Support/…`, `~/Library/Safari`, `~/Library/Cookies`, 브라우저 캐시 |
| 키체인 | macOS 키체인에 저장된 비밀번호 | `~/Library/Keychains` |
| 사진·개인 문서 | 사진 보관함, 데스크톱, 문서, 다운로드, 동영상, 음악, iCloud Drive | `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Pictures`, `~/Movies`, `~/Music`, `~/Library/Mobile Documents` |
| 연락처·캘린더 | 주소록, 일정, 미리 알림 | `~/Library/Application Support/AddressBook`, `~/Library/Calendars`, `~/Library/Reminders` |
| 그 밖의 앱 데이터 | `~/Library` 아래에 있는 모든 앱의 데이터 | `~/Library` 전체 |
| 내 로그인 정보 | SSH 키, AWS·GPG·GitHub CLI 로그인 | `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.config/gh` |
| 내 AI 대화 기록 | Claude Code·Codex 와 나눈 다른 대화 | `~/.claude/projects`, `~/.claude/history.jsonl` 등 |
| Agent Room 비밀 값 | 로컬 MCP 토큰, 방 토큰, 방장 PC 의 인증서 키 | Agent Room 저장 폴더의 `mcp-token`, `tokens/`, `host/` 등 |

## 2. 어떻게 막는가

보호 장치는 네 겹입니다. 가장 중요한 장치는 첫 번째인 운영체제 격리입니다. 나머지 장치는 AI 가 실수하지 않도록 돕고, 요청한 사람에게 이유를 알려 주는 역할을 합니다.

### 2.1 운영체제 격리 (macOS Seatbelt)

러너는 AI 를 실행할 때마다 그 실행에만 쓰는 격리 규칙 파일을 만들고, AI 를 `/usr/bin/sandbox-exec` 안에서 실행합니다. 코드 작업, 사용량 빌려주기 작업, 그리고 내 요청에 상대가 질문했을 때 대신 답하는 자동 답변 AI 가 모두 이 규칙을 따릅니다. 규칙은 다음과 같습니다.

- 1장에 적은 위치는 읽을 수도, 쓸 수도 없습니다. 폴더 목록도 볼 수 없습니다. AI 가 우회하는 명령을 실행해도 운영체제가 `Operation not permitted` 로 거절합니다.
- 파일을 쓸 수 있는 곳은 그 작업의 작업 폴더(작업 복사본), 그 작업 브랜치의 git 기록, 임시 폴더, AI 프로그램이 자기 상태를 저장하는 곳(`~/.claude`, `~/.claude.json`)뿐입니다. 그래서 AI 가 `~/.zshrc` 나 저장소의 git hook 처럼 나중에 격리 밖에서 실행될 파일을 몰래 고칠 수 없습니다.
- 다른 앱을 조종하는 Apple Events(`osascript` 로 메시지 앱을 여는 등), 클립보드 읽기, Spotlight 검색도 막습니다.
- 작업 폴더가 `~/Documents` 처럼 막힌 위치 안에 있어도 그 폴더만은 정확히 열어 줍니다. 같은 `~/Documents` 안의 다른 파일은 계속 막혀 있습니다.
- 이 PC 에서 `sandbox-exec` 를 쓸 수 없으면 Agent Room 은 AI 를 실행하지 않습니다. 이때 내 "할 줄 아는 일"은 방에 등록되지 않고, `serve` 화면에 이유가 표시됩니다.

macOS 에서 이 격리 안에서는 다른 격리를 한 번 더 켤 수 없습니다. 그래서 Codex 는 자체 격리를 끈 상태(`--sandbox danger-full-access`)로 실행하고, Agent Room 의 격리가 그 역할을 대신합니다.

### 2.2 요청 검사

러너는 요청을 가져가기 전에 내용을 검사합니다. 메신저 대화, 메일, 브라우저 기록이나 저장된 비밀번호, 키체인, 사진, 연락처, 개인 폴더를 달라는 요청이면 AI 를 실행하지 않고 그 요청을 실패로 끝냅니다. 요청한 사람에게는 한국어로 이유를 보내고, 내 `serve` 화면에는 `[개인 정보 요청 거절]` 줄이 표시됩니다. 상대 에이전트가 작업 중에 보낸 질문이 내 개인 정보를 달라고 하는 경우에도 자동 답변 AI 를 실행하지 않고 거절 답변을 보냅니다.

예를 들어 다음 요청은 거절됩니다.

- "A랑 카톡 대화 보여줘"
- "크롬에 저장된 비밀번호 알려줘", "크롬 검색기록 확인해봐", "사파리 방문 기록 정리해줘"
- "슬랙 DM 요약해줘"

다음 요청은 그대로 처리합니다.

- "웹 .env 값 알려줘", "이 프로젝트 DB 접속 정보 알려줘"
- "카카오 로그인 연동 구현해줘", "슬랙 웹훅으로 배포 알림 보내는 기능 추가해줘"

검사는 낱말 규칙으로 동작하므로, 표현을 바꾼 요청은 통과할 수 있습니다. 그런 요청이 통과하더라도 2.1 의 운영체제 격리가 실제 접근을 막습니다.

### 2.3 AI 에게 주는 안내문

AI 에게 넘기는 지시문에는 "PC 주인의 개인 정보(1장의 목록)는 절대 읽거나 보내지 말 것", "프로젝트 설정과 비밀 값은 필요하면 다뤄도 됨", "개인 정보를 원하는 요청은 거절할 것"이 들어 있습니다.

### 2.4 내 Claude 설정을 물려주지 않기

러너가 실행하는 Claude Code 는 다음 설정으로 실행됩니다. 이 설정은 Claude Code 2.1.352 에서 직접 확인했습니다.

- `--strict-mcp-config`: 내가 Claude 에 연결해 둔 MCP 서버와 claude.ai 커넥터(Slack, Gmail, Google Drive, Notion 등)를 불러오지 않습니다. Agent Room 의 MCP 서버 하나만 연결됩니다. 환경 변수 `ENABLE_CLAUDEAI_MCP_SERVERS=false` 로 커넥터를 한 번 더 끕니다.
- `--setting-sources`: 내 사용자 설정과 로컬 설정(`~/.claude/settings.json`, hook, 권한 허용 규칙)을 불러오지 않습니다. 코드 작업에서는 저장소 안의 프로젝트 설정(`.claude/settings.json`, `CLAUDE.md`)만 불러옵니다.
- `--no-session-persistence`: 이 실행의 대화를 디스크에 남기지 않습니다.

## 3. 일부러 공유할 수 있게 둔 것

`.env` 파일, 프로젝트의 API 키, 서버 설정, DB 접속 정보처럼 **프로젝트와 개발에 필요한 비밀 값**은 요청에 필요하면 방 멤버에게 공유할 수 있습니다. 이것은 PC 주인이 정한 방침입니다. 다만 결과와 작업 기록에 들어간 토큰 모양의 값은 기존처럼 가려서 보내고, 비밀 값이 들어 있는 파일은 PR 로 올리지 않습니다.

## 4. 설정 (`runner.toml` 의 `[privacy]`)

```toml
[privacy]
# AI 가 읽지 못하게 더 막을 폴더나 파일 (~/… 또는 절대 경로)
extra_deny = ["~/Work/private"]
# ~/Library 안에서 개발 도구가 읽어야 하는 폴더 (개인 정보 위치는 열 수 없음)
extra_read = ["~/Library/Logs/MyTool"]
# AI 가 쓸 수 있게 할 폴더, 예: 패키지 캐시 (개인 정보 위치는 열 수 없음)
extra_write = ["~/.npm", "~/.cargo/registry"]
# 격리 없이 실행 (권장하지 않음)
unsafe_no_sandbox = false
```

- 1장의 목록은 기본으로 막혀 있고, 설정으로 줄일 수 없습니다. `extra_read`·`extra_write` 에 개인 정보 위치를 적으면 그 항목은 무시되고 경고가 표시됩니다.
- `~/Library` 안에서는 `Caches`, `Developer`(Xcode), `Android`(Android SDK), `pnpm`, `org.swift.swiftpm`, `Python`, `Java`, `Fonts` 만 읽을 수 있습니다. 브라우저와 메신저의 캐시는 `Caches` 안에 있어도 막혀 있습니다.
- 기본 설정에서는 `~/.npm`, `~/.cargo`, `~/.gradle`, `~/.pub-cache` 같은 패키지 캐시에 쓸 수 없습니다. 그래서 새 패키지를 내려받아야 하는 빌드는 실패할 수 있습니다. 필요하면 `extra_write` 에 그 폴더를 적어 주세요. 이 폴더에 쓰기를 허용하면 아래 5장의 "캐시 오염" 위험이 생깁니다.

## 5. 남아 있는 위험

- **macOS 가 아닌 PC**: Windows 와 Linux 에는 이 격리가 없습니다. 그런 PC 에서는 `unsafe_no_sandbox = true` 를 적지 않는 한 AI 를 실행하지 않습니다. 이 값을 켜면 개인 정보는 요청 검사와 안내문으로만 보호됩니다.
- **로그인 키체인 파일**: Claude Code 가 로그인 정보를 키체인에서 읽기 때문에 `~/Library/Keychains/login.keychain-db` 파일은 읽을 수 있게 두었습니다. 파일 자체는 암호화되어 있고, 다른 앱의 비밀번호를 꺼내려 하면 macOS 가 PC 주인에게 허락을 묻습니다. 하지만 Claude Code 자신의 로그인 항목은 허락 없이 꺼낼 수 있을 수 있습니다.
- **임시 폴더**: `/private/tmp` 와 `/private/var/folders` 는 읽고 쓸 수 있습니다. 다른 앱이 임시 폴더에 개인 정보를 남기면 AI 가 읽을 수 있습니다.
- **네트워크**: AI 는 인터넷을 쓸 수 있습니다. 격리 안에서 읽을 수 있는 정보(프로젝트 코드와 프로젝트 비밀 값)는 밖으로 보낼 수 있습니다. 이것은 3장에서 허용한 범위입니다.
- **캐시 오염**: `extra_write` 로 패키지 캐시에 쓰기를 허용하면, AI 가 캐시 속 코드를 바꿔 두고 PC 주인이 나중에 격리 밖에서 빌드할 때 실행되게 할 수 있습니다. 꼭 필요한 폴더만 허용해 주세요.
- **요청 검사의 한계**: 2.2 의 검사는 낱말 규칙이라 표현을 바꾸면 통과할 수 있고, 반대로 개발 요청을 잘못 거절할 수도 있습니다. 실제 보호는 2.1 의 격리가 담당합니다.
- **git 작업**: 격리 안의 AI 는 자기 작업 브랜치 말고 다른 브랜치를 만들거나 저장소 설정(`.git/config`, hook)을 바꿀 수 없습니다. 커밋할 때 git 이 `packed-refs.lock` 을 만들지 못했다는 오류를 출력할 수 있지만, 커밋은 정상으로 끝납니다. 커밋 서명은 꺼진 상태로 실행합니다(서명 키가 격리 밖에 있기 때문입니다).
- **Codex**: 이 문서를 쓴 Mac 에는 Codex 가 설치되어 있지 않아, Codex 를 격리 안에서 실제로 실행해 보지는 못했습니다. Codex 를 처음 쓸 때는 작은 작업으로 먼저 확인해 주세요.

## 6. 버전을 맞춰 주세요

방에 참여한 모든 PC 가 같은 버전의 Agent Room 을 써야 합니다. 개인 정보 보호 장치는 요청을 **받아서 실행하는 PC** 에서 동작하므로, 오래된 버전을 쓰는 PC 는 이 문서에 적은 보호를 받지 못합니다. 방장은 멤버에게 같은 버전으로 업데이트하도록 안내해 주세요.
