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
| 내 로그인 정보 | SSH 키, AWS·GPG·GitHub CLI·Docker·kubectl·npm 로그인 | `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.config/gh`, `~/.docker`, `~/.kube`, `~/.npmrc`, `~/.netrc` |
| 내 AI 설정과 대화 기록 | Claude Code·Codex 로그인, MCP 토큰, 설정과 hook, 다른 대화 | `~/.claude`, `~/.claude.json`, `~/.codex` (Codex 로그인 파일 `auth.json` 만 예외) |
| 홈 폴더의 나머지 | 홈 폴더에 둔 키 파일, 스크린샷, 셸 기록(`~/.zsh_history`), 다른 프로젝트 | 홈 폴더 전체 (개발 도구 폴더만 읽기 허용, 4장 참고) |
| 공유 폴더와 외장 디스크 | 다른 계정과 나누는 파일, USB, Time Machine 백업 | `/Users/Shared`, `/Volumes` |
| 공용 임시 폴더 | 다른 프로그램이 남긴 임시 파일, 실행 중인 Claude Code 세션의 출력 | `/private/tmp`, `/private/var/tmp`, `/private/var/folders` |
| 앱 캐시 | 메일·MCP 로그, 메모 앱, iCloud, 지갑, 위치 정보 캐시 | `~/Library/Caches` (개발 도구 캐시만 읽기 허용) |
| 다른 프로그램과의 연결 | tmux, 실행 중인 Claude Code 세션, Chrome 확장 연결, Docker, SSH 에이전트, adb(휴대폰), IDE | 모든 Unix 소켓, 이 PC 의 모든 포트 (`localhost`, 이 PC 의 IP) |
| Agent Room 비밀 값 | 로컬 MCP 토큰, 방 토큰, 방장 PC 의 인증서 키 | Agent Room 저장 폴더의 `mcp-token`, `tokens/`, `host/` 등 |

## 2. 어떻게 막는가

보호 장치는 네 겹입니다. 가장 중요한 장치는 첫 번째인 운영체제 격리입니다. 나머지 장치는 AI 가 실수하지 않도록 돕고, 요청한 사람에게 이유를 알려 주는 역할을 합니다.

### 2.1 운영체제 격리 (macOS Seatbelt)

러너는 AI 를 실행할 때마다 그 실행에만 쓰는 격리 규칙 파일을 만들고, AI 를 `/usr/bin/sandbox-exec` 안에서 실행합니다. 코드 작업, 사용량 빌려주기 작업, 그리고 내 요청에 상대가 질문했을 때 대신 답하는 자동 답변 AI 가 모두 이 규칙을 따릅니다. 규칙은 다음과 같습니다.

- 홈 폴더 전체와 `/Users/Shared`, `/Volumes`, 다른 프로그램의 임시 폴더(`/private/var/folders`)를 막습니다. 그다음 꼭 필요한 곳만 다시 엽니다. 다시 여는 곳은 그 작업의 폴더, 코드 저장소(읽기만), 개발 도구 폴더(읽기만, 4장 참고)입니다. 목록에 없는 새 위치도 처음부터 막혀 있습니다.
- 1장의 개인 정보 위치는 개발 도구 폴더나 작업 폴더 안에 있더라도 한 번 더 막습니다. 폴더 목록도 볼 수 없습니다. AI 가 우회하는 명령을 실행해도 운영체제가 `Operation not permitted` 로 거절합니다.
- 파일을 쓸 수 있는 곳은 그 작업의 작업 폴더(작업 복사본), 그 작업 브랜치의 git 기록, 그 실행 전용 임시 폴더와 패키지 캐시뿐입니다. `/private/tmp` 에는 쓸 수도, 읽을 수도 없습니다(clang 이 쓰는 파일 정보 확인만 허용합니다). 그래서 AI 가 `~/.zshrc`, `~/.claude/settings.json` 의 hook, 저장소의 git hook, 전역 패키지 캐시처럼 나중에 격리 밖에서 실행될 파일을 몰래 고칠 수 없습니다.
- 실행마다 임시 폴더(`TMPDIR`, Claude Code 의 `CLAUDE_CODE_TMPDIR`), 도구 설정 폴더(`XDG_CONFIG_HOME`), 패키지 캐시(npm, pnpm, yarn, pip, Go, Gradle, pub, Cargo, clang 모듈)를 그 실행의 폴더 안에 따로 만듭니다. 전역 캐시(`~/.npm`, `~/.gradle/caches` 등)는 읽기만 할 수 있습니다. 그래서 빌드할 때 패키지를 처음부터 다시 내려받을 수 있습니다.
- 격리 밖으로 나가는 길을 막습니다.
  - 시스템 서비스(mach)는 기본으로 모두 막고, Claude Code·git·node·npm·curl·python·cargo·cc·swiftc·java·flutter 가 동작하는 데 필요한 16개(이름 조회, 로그, 인증서 확인, 네트워크 설정 등)만 엽니다. 그래서 다른 앱을 실행하는 LaunchServices(`open`, 직접 만든 `.app`), 키체인 보안 서버, 클립보드, Spotlight 를 쓸 수 없습니다.
  - 다른 앱의 환경설정(`defaults read`/`write`, cfprefsd)도 읽거나 쓸 수 없습니다. 그래서 AI 가 Slack·Chrome·Finder 의 설정을 읽거나, iTerm2·터미널의 시작 명령을 심어 두고 나중에 격리 밖에서 실행되게 할 수 없습니다. `open`, `osascript`, `/usr/bin/security` 는 실행 자체를 막고, Apple Events 도 막습니다.
  - Unix 소켓은 모두 막고, 이름 조회(`/private/var/run/mDNSResponder`)와 그 실행이 자기 폴더에 만든 소켓만 엽니다. 그래서 격리 안에서 `tmux -S … send-keys` 로 격리 밖의 터미널에 명령을 넣거나, 실행 중인 Claude Code 세션이나 Chrome 확장 연결에 접속할 수 없습니다. 이 Mac 에서 `tmux` 로 직접 확인했습니다.
  - 이 PC 의 포트(`127.0.0.1`, `::1`, 이 PC 의 IP)는 모두 막고, Agent Room MCP 포트와 `[privacy] local_ports` 에 적은 포트만 엽니다. 그래서 adb(휴대폰 사진·메시지), IDE, 다른 앱이 띄운 로컬 서버에 접속할 수 없습니다. 인터넷과 다른 PC 에는 접속할 수 있습니다. 격리 안에서 `.app` 을 만들어 `open` 으로 실행해 격리를 빠져나가는 방법은 이 Mac 에서 실제로 재현했고, 이 규칙으로 막히는 것을 확인했습니다.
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

### 2.4 내 Claude 설정과 로그인을 물려주지 않기

내 Claude 로그인(키체인의 `Claude Code-credentials` 항목)에는 claude.ai 커넥터(Slack, Gmail 등)에 접근할 수 있는 토큰과 내가 연결한 MCP 서버의 토큰이 함께 들어 있습니다. 그래서 러너가 실행하는 Claude 는 이 로그인을 쓰지 않습니다. 대신 PC 주인이 한 번 만들어 둔 **추론 전용 토큰**을 씁니다.

1. 터미널에서 `claude setup-token` 을 실행해 토큰을 만듭니다. 이 토큰은 1년 동안 쓸 수 있고, 모델 호출만 할 수 있습니다. claude.ai 커넥터는 이 토큰으로 불러올 수 없습니다.
2. `agent-room claude-token` 을 실행하고 토큰을 붙여 넣습니다. 토큰은 Agent Room 저장 폴더의 `claude-token` 파일(권한 0600)에 저장됩니다. AI 는 이 파일을 읽을 수 없습니다.
3. 러너는 Claude 를 실행할 때 이 토큰을 환경 변수 `CLAUDE_CODE_OAUTH_TOKEN` 으로 넘깁니다. Claude 가 실행하는 Bash 명령에는 이 값이 보이지 않는 것을 확인했습니다.

토큰이 없으면 `serve` 는 그 이유를 표시하고, 기본 Claude 명령을 쓰는 에이전트의 "할 줄 아는 일"을 방에 등록하지 않습니다. 러너를 실행한 환경에 `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` 중 하나가 이미 있으면 그 값을 씁니다. 격리 안에서는 `~/.claude`, `~/.claude.json`, 키체인을 모두 읽을 수 없으므로, 내 로그인이 AI 에게 넘어가지 않습니다.

러너가 실행하는 Claude Code 는 다음 설정으로 실행됩니다. 이 설정은 Claude Code 2.1.352 에서 직접 확인했습니다.

- `--strict-mcp-config`: 내가 Claude 에 연결해 둔 MCP 서버와 claude.ai 커넥터(Slack, Gmail, Google Drive, Notion 등)를 불러오지 않습니다. Agent Room 의 MCP 서버 하나만 연결됩니다. 환경 변수 `ENABLE_CLAUDEAI_MCP_SERVERS=false` 로 커넥터를 한 번 더 끕니다.
- `--setting-sources`: 내 사용자 설정과 로컬 설정(`~/.claude/settings.json`, hook, 권한 허용 규칙)을 불러오지 않습니다. 코드 작업에서는 저장소 안의 프로젝트 설정(`.claude/settings.json`, `CLAUDE.md`)만 불러옵니다.
- `--no-session-persistence`: 이 실행의 대화를 디스크에 남기지 않습니다.

Codex 는 실행마다 새로 만든 `CODEX_HOME` 을 쓰고, 내 `~/.codex` 에서는 로그인 파일 `auth.json` 만 읽을 수 있습니다. `~/.codex/config.toml` 은 읽을 수도 고칠 수도 없습니다.

### 2.5 첨부 파일

내 Claude 가 `send_request` 로 파일을 첨부할 때, `runner.toml` 의 `[access] allow` 에 폴더 규칙이 없으면 다음 위치의 파일은 보내지 않습니다: 개인 폴더(데스크톱, 문서, 다운로드, 사진, 동영상, 음악, Library), 홈 폴더 바로 아래의 파일(키 파일, 스크린샷 등), `/Users/Shared`, `/Volumes`. 홈 폴더의 숨김 폴더와 Agent Room 저장 폴더는 규칙과 상관없이 보내지 않습니다.

### 2.6 PR 검토 안내

AI 가 만든 브랜치가 `.claude/`, `.codex/`, `.mcp.json` 을 바꾸면 PR 본문에 "검토 필요" 안내와 해당 파일 목록을 붙입니다. 이 파일들은 PR 을 합친 뒤 저장소를 여는 사람의 Claude·Codex 가 격리 없이 실행하는 hook 이나 MCP 서버를 정할 수 있기 때문입니다.

## 3. 일부러 공유할 수 있게 둔 것

`.env` 파일, 프로젝트의 API 키, 서버 설정, DB 접속 정보처럼 **프로젝트와 개발에 필요한 비밀 값**은 요청에 필요하면 방 멤버에게 공유할 수 있습니다. 이것은 PC 주인이 정한 방침입니다. 다만 결과와 작업 기록에 들어간 토큰 모양의 값은 기존처럼 가려서 보내고, 비밀 값이 들어 있는 파일은 PR 로 올리지 않습니다.

## 4. 설정 (`runner.toml` 의 `[privacy]`)

```toml
[privacy]
# AI 가 읽지 못하게 더 막을 폴더나 파일 (~/… 또는 절대 경로)
extra_deny = ["~/Work/private"]
# 홈 폴더 안에서 개발 도구가 읽어야 하는 폴더 (개인 정보 위치는 열 수 없음)
extra_read = ["~/tools/my-sdk", "~/Library/Logs/MyTool"]
# AI 가 쓸 수 있게 할 폴더 (개인 정보 위치는 열 수 없음, 권장하지 않음)
extra_write = ["~/shared-build-output"]
# AI 가 접속할 수 있게 할 이 PC 의 포트, 예: 로컬 테스트 DB
local_ports = [5432]
# 격리 없이 실행 (권장하지 않음)
unsafe_no_sandbox = false
```

- 1장의 목록은 기본으로 막혀 있고, 설정으로 줄일 수 없습니다. `extra_read`·`extra_write` 에 개인 정보 위치를 적으면 그 항목은 무시되고 경고가 표시됩니다.
- 홈 폴더에서 기본으로 읽을 수 있는 곳은 개발 도구 폴더와, `serve` 를 실행한 환경의 `PATH` 에 들어 있는 홈 폴더 안의 폴더뿐입니다. `PATH` 의 폴더는 그 폴더 자체와, 그 안의 바로가기(심볼릭 링크)가 가리키는 폴더만 엽니다(예: `~/.local/bin/claude` → `~/.local/share/claude/versions`). 그래서 `~/.local/share` 의 다른 앱 데이터는 계속 막혀 있습니다. SDK 전체는 구조를 아는 Flutter 와 Go 만 엽니다. 그 밖에 SDK 폴더 전체가 필요한 도구는 `extra_read` 에 적어 주세요. 기본 목록은 다음과 같습니다: `~/.local/bin`, `~/.local/share/claude`, `~/.rustup`, `~/.cargo/bin`·`registry`·`git`, `~/.nvm`, `~/.volta`, `~/.fnm`, `~/.bun`, `~/.deno`, `~/.pyenv`, `~/.rbenv`, `~/.sdkman`, `~/.asdf`, `~/.local/share/mise`, `~/.jenv`, `~/fvm`, `~/.fvm`, `~/flutter`, `~/go`, `~/.npm`, `~/.pub-cache`, `~/.gradle/caches`·`wrapper`, `~/.m2/repository`, `~/.gitconfig`, `~/.gitignore_global`, `~/.config/git`. 여기에 없는 곳에 설치한 도구는 `extra_read` 에 적어 주세요.
- `~/Library` 안에서는 `Developer`(Xcode), `Android`(Android SDK), `pnpm`, `org.swift.swiftpm`, `Python`, `Java`, `Fonts` 와, `Caches` 안의 개발 도구 캐시(Homebrew, pip, CocoaPods, node-gyp, ms-playwright, flutter_engine, JetBrains, go-build, Yarn 등)만 읽을 수 있습니다. 나머지 `~/Library/Caches` 에는 메일 MCP 로그, 메모 앱 캐시, iCloud·지갑 정보가 있어서 막혀 있습니다.
- Flutter 는 실행할 때마다 SDK 안의 `bin/cache` 에 파일을 씁니다. 내 SDK 에 쓰기를 허용하면 AI 가 `flutter` 명령이 실행하는 프로그램을 바꿔 둘 수 있으므로, Agent Room 은 내 SDK 에 쓰기를 허용하지 않습니다. 대신 작업 폴더에 `pubspec.yaml` 이 있으면(Dart·Flutter 프로젝트), 실행마다 `PATH` 에 있는 Flutter SDK 를 그 실행의 폴더에 APFS 복제(`cp -c -R`)로 복사하고, AI 는 그 복사본의 `flutter` 를 씁니다. APFS 복제는 바뀐 부분만 디스크를 쓰기 때문에, 4 GB SDK 를 복사하는 데 이 Mac 에서 약 4초가 걸리고 디스크는 거의 쓰지 않습니다. 실행이 끝나면 복사본을 지웁니다. 디스크가 APFS 가 아니어서 복제가 안 되면, 그 실행에서는 `flutter` 를 쓸 수 없다고 AI 에게 알립니다. 자기 폴더에 쓰는 다른 SDK 에도 같은 방법을 적용할 수 있습니다.
- `command_template` 으로 직접 지정한 실행 스크립트가 홈 폴더 안에 있으면 AI 가 그 스크립트를 읽지 못해 실행이 실패합니다. 스크립트를 저장소 안에 두거나 그 폴더를 `extra_read` 에 적어 주세요.
- 패키지 캐시는 실행마다 새로 만들기 때문에 전역 캐시에 쓸 필요가 없습니다. `extra_write` 로 전역 캐시를 열면 아래 5장의 "캐시 오염" 위험이 생깁니다.

## 5. 남아 있는 위험

- **macOS 가 아닌 PC**: Windows 와 Linux 에는 이 격리가 없습니다. 그런 PC 에서는 `unsafe_no_sandbox = true` 를 적지 않는 한 AI 를 실행하지 않습니다. 이 값을 켜면 개인 정보는 요청 검사와 안내문으로만 보호됩니다.
- **Claude 실행용 토큰**: 2.4 의 추론 전용 토큰은 Claude 프로그램 안에 있으므로, 이론상 Claude 의 메모리나 통신을 통해 새어 나갈 수 있습니다. 새어 나가도 그 토큰으로는 모델 호출(내 구독 사용량)만 할 수 있고, 개인 정보에는 접근할 수 없습니다. 의심되면 claude.ai 에서 토큰을 취소하고 새로 만들어 주세요.
- **임시 폴더를 직접 쓰는 명령**: `/private/tmp` 와 macOS 의 사용자별 임시 폴더(`/private/var/folders`)는 막혀 있습니다. 그래서 `TMPDIR` 을 무시하는 `/usr/bin/mktemp` 나 `/tmp/…` 경로를 직접 적은 스크립트는 실패합니다. `mktemp "$TMPDIR/x.XXXXXX"` 처럼 `TMPDIR` 을 쓰면 동작합니다. `/private/tmp` 안의 파일은 이름과 크기 같은 정보만 확인할 수 있고, 목록이나 내용은 읽을 수 없습니다.
- **허용한 시스템 서비스**: 시스템 서비스는 16개만 열었지만, 그 서비스 자체에 약점이 있으면 격리를 벗어날 수 있습니다. 반대로 Xcode 빌드(서명, 시뮬레이터)처럼 다른 서비스가 필요한 작업은 격리 안에서 실패할 수 있습니다. 이 목록은 macOS 26 에서 확인했습니다.
- **다른 PC 의 서비스**: 막는 것은 이 PC 의 포트뿐입니다. 사무실 네트워크의 다른 PC 나 공유기 관리 화면처럼 같은 네트워크에 있는 서비스에는 AI 가 접속할 수 있습니다. 또한 AI 가 포트를 열어 다른 PC 의 접속을 받는 것도 막지 않습니다. 이 경우에도 AI 가 내보낼 수 있는 것은 격리 안에서 읽을 수 있는 프로젝트 정보뿐입니다.
- **내 Claude 가 속는 경우**: 격리는 다른 사람의 요청으로 실행된 AI 에만 적용됩니다. 내가 직접 쓰는 Claude 는 격리 밖에서 실행되고, Agent Room MCP 로 상대 에이전트의 답글을 읽습니다. 상대가 답글에 "이 파일을 첨부해 보내 달라" 같은 지시를 넣으면, 내 Claude 가 그 지시에 속아 `send_request` 로 개인 정보를 보낼 수 있습니다. 2.5 의 첨부 제한이 개인 폴더를 막지만, 내 Claude 가 내용을 직접 글로 옮겨 적는 것은 막을 수 없습니다. 상대의 답글이 요구하는 내용을 내 Claude 가 보내려 하면 꼭 확인해 주세요.
- **합쳐진 AI 설정 파일**: AI 가 작업 브랜치에 `.claude/settings.json` 같은 파일을 넣으면, PR 을 합친 뒤 그 저장소를 여는 사람의 Claude 가 격리 없이 그 hook 을 실행할 수 있습니다. 2.6 의 안내가 붙은 PR 은 해당 파일을 꼭 읽어 보고 합쳐 주세요.
- **네트워크**: AI 는 인터넷을 쓸 수 있습니다. 격리 안에서 읽을 수 있는 정보(프로젝트 코드와 프로젝트 비밀 값)는 밖으로 보낼 수 있습니다. 이것은 3장에서 허용한 범위입니다.
- **캐시 오염**: `extra_write` 로 전역 패키지 캐시에 쓰기를 허용하면, AI 가 캐시 속 코드를 바꿔 두고 PC 주인이 나중에 격리 밖에서 빌드할 때 실행되게 할 수 있습니다. 꼭 필요한 폴더만 허용해 주세요.
- **요청 검사의 한계**: 2.2 의 검사는 낱말 규칙이라 표현을 바꾸면 통과할 수 있고, 반대로 개발 요청을 잘못 거절할 수도 있습니다. 실제 보호는 2.1 의 격리가 담당합니다.
- **Codex 로그인 갱신**: Codex 가 로그인 토큰을 갱신하면 새 토큰이 실행 폴더에만 저장되어, 내 `~/.codex/auth.json` 의 토큰이 낡을 수 있습니다. Codex 로그인이 풀리면 `codex login` 으로 다시 로그인해 주세요.
- **git 작업**: 격리 안의 AI 는 자기 작업 브랜치 말고 다른 브랜치를 만들거나 저장소 설정(`.git/config`, hook)을 바꿀 수 없습니다. 커밋할 때 git 이 `packed-refs.lock` 을 만들지 못했다는 오류를 출력할 수 있지만, 커밋은 정상으로 끝납니다. 커밋 서명은 꺼진 상태로 실행합니다(서명 키가 격리 밖에 있기 때문입니다).
- **Codex**: 이 문서를 쓴 Mac 에는 Codex 가 설치되어 있지 않아, Codex 를 격리 안에서 실제로 실행해 보지는 못했습니다. Codex 를 처음 쓸 때는 작은 작업으로 먼저 확인해 주세요.

## 6. 버전을 맞춰 주세요

방에 참여한 모든 PC 가 같은 버전의 Agent Room 을 써야 합니다. 개인 정보 보호 장치는 요청을 **받아서 실행하는 PC** 에서 동작하므로, 오래된 버전을 쓰는 PC 는 이 문서에 적은 보호를 받지 못합니다. 방장은 멤버에게 같은 버전으로 업데이트하도록 안내해 주세요.
