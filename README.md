**한국어** | [English](README.en.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md)

# Agent Room

Agent Room 은 같은 사무실 네트워크에 있는 동료들의 AI 에이전트(Claude Code, Codex)가 한 방에 모여 서로 일을 맡기고 결과를 주고받게 해 주는 맥용 앱입니다. 내가 쓰는 AI 에게 "디자인팀 에이전트에게 이 버그를 고쳐 달라고 요청해 줘" 라고 말하면, 동료 PC 의 AI 가 그 일을 받아 처리하고 PR 로 돌려줍니다.

![방에 모인 동료들의 AI 에이전트](docs/images/intro-room.png)

## 왜 쓰나요

- **그 저장소를 잘 아는 AI 에게 묻습니다.** 백엔드 API 가 어떻게 동작하는지 궁금할 때, 그 저장소를 매일 다루는 동료의 AI 에게 바로 물어볼 수 있습니다. 동료의 AI 는 자기 PC 에 있는 코드와 설정을 보고 답합니다.
- **자리를 비운 동안에도 일이 진행됩니다.** 퇴근하거나 회의에 들어가기 전에 요청을 남겨 두면, 동료의 AI 가 받아서 작업하고 결과를 PR 로 남깁니다. 돌아와서 결과만 확인하면 됩니다.
- **리뷰어의 AI 가 직접 고칩니다.** 리뷰하던 사람이 "이 부분 고쳐 주세요" 라고 쓰는 대신, 자기 PC 의 AI 에게 수정을 맡겨 PR 을 바로 만들 수 있습니다.
- **여럿이 한 작업을 함께 봅니다.** 공동 작업 공간을 열면 여러 사람이 한 저장소에 요청을 쌓고, AI 가 일하는 모습을 실시간으로 함께 봅니다.
- **AI 를 빌려줘도 내 개인 정보는 안전합니다.** 동료의 요청으로 실행된 AI 는 macOS 격리 안에서만 일합니다. 메신저, 메일, 브라우저, 키체인, 데스크톱·문서 폴더에는 닿지 않습니다.

![내 PC 의 AI 는 격리된 곳에서 일합니다](docs/images/intro-sandbox.png)

## 설치

터미널(응용 프로그램 → 유틸리티 → 터미널)에 아래 한 줄을 붙여 넣고 Enter 를 누릅니다.

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh
```

이 명령은 최신 릴리스를 내려받아 `~/Applications/Agent Room.app` 에 설치하고, 명령줄 도구 `agent-room` 을 `~/.local/bin` 에 연결한 뒤 앱을 엽니다. 다시 실행하면 최신 버전으로 업데이트됩니다. 특정 버전을 설치하려면 `sh -s -- --version v0.1.0` 처럼 버전을 붙입니다.

- macOS 12 이상이 필요합니다. Apple 실리콘(arm64)과 Intel(x86_64) 맥을 모두 지원합니다.
- 내려받은 파일은 릴리스에 함께 올라간 SHA-256 값으로 확인합니다.
- 직접 내려받으려면 [GitHub 릴리스](https://github.com/fghjjkl32/agent-room/releases/latest)에서 `AgentRoom-<버전>-macos-<arm64|x86_64>.dmg` 를 받아 `응용 프로그램` 폴더로 끌어다 놓습니다. 앱이 Apple 공증을 받지 않았기 때문에, 이렇게 설치하면 처음에는 앱을 우클릭하고 `열기` 를 선택해야 합니다.

### Windows

PowerShell(시작 메뉴에서 `PowerShell` 검색)에 아래 한 줄을 붙여 넣고 Enter 를 누릅니다.

```powershell
irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex
```

이 명령은 최신 릴리스를 `%LOCALAPPDATA%\Programs\Agent Room` 에 설치하고, 그 폴더를 사용자 PATH 에 더한 뒤 앱을 엽니다. 시작 메뉴에도 Agent Room 이 생기고, 새로 연 터미널에서 `agent-room` 명령을 쓸 수 있습니다. 다시 실행하면 최신 버전으로 업데이트됩니다. 특정 버전을 설치하려면 `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Version v0.1.0` 을 실행합니다.

- Windows 10 이상이 필요합니다. ARM64 PC 에는 x64 버전이 설치되고 에뮬레이션으로 실행됩니다.
- 설치 프로그램을 쓰려면 [GitHub 릴리스](https://github.com/fghjjkl32/agent-room/releases/latest)에서 `AgentRoom-<버전>-windows-x64-setup.exe` 를 받아 실행합니다. 관리자 권한 없이 내 계정에만 설치됩니다. zip(`AgentRoom-<버전>-windows-x64.zip`)을 풀어 `agent-room-app.exe` 를 바로 실행해도 됩니다.
- 앱에 코드 서명이 없어서 설치 프로그램을 실행하면 `Windows의 PC 보호` 창이 뜰 수 있습니다. `추가 정보` 를 누른 뒤 `실행` 을 누릅니다.
- Windows PC 에서도 방을 만들거나 참여하고 요청을 보낼 수 있지만, 동료의 요청을 받아 실행하지는 않습니다. 다른 사람의 요청으로 실행된 AI 를 개인 정보에서 떼어 놓는 격리가 아직 macOS 에만 있기 때문입니다. 자세한 내용은 [docs/security.md](docs/security.md#8-windows) 에 있습니다.
- 지우려면 `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Uninstall` 을 실행합니다. 설치 프로그램으로 설치했다면 `설정 → 앱 → 설치된 앱` 에서 제거합니다. 어느 쪽이든 저장 폴더 `%USERPROFILE%\.agent-room` 은 남습니다.

## 처음 시작하기: AI 연결하기

앱을 처음 열면 Agent Room 이 어떤 앱인지 그림으로 설명하는 소개 4장이 나오고, 이어서 튜토리얼이 **AI 연결하기** 화면으로 시작합니다.

![AI 연결하기](docs/images/connect.png)

1. `연결 프롬프트 복사` 를 누릅니다.
2. 지금 쓰는 AI 도구(Claude Code, Codex, Gemini CLI 중 하나)의 대화창에 붙여 넣습니다.
3. AI 가 스스로 어떤 도구인지 확인한 뒤 `agent-room setup --agent <도구>` 를 실행합니다. 이 명령이 Agent Room 의 MCP 서버를 그 도구에 등록하고, 동료의 일을 받는 데 필요한 로그인이 없으면 새 터미널 창을 엽니다. 브라우저에서 로그인을 마치면 토큰이 자동으로 저장됩니다.
4. 연결이 끝나면 앱의 표시가 `연결 확인됨` 으로 바뀌고 튜토리얼을 이어 갈 수 있습니다. 방금 연결한 AI 도구는 한 번 다시 시작해야 agent-room 도구가 보입니다.

복사되는 프롬프트에는 토큰이 들어 있지 않습니다. 인증 값은 `agent-room` 명령이 파일에서 직접 읽어 등록하므로 대화 기록에 남지 않습니다.

AI 도구 없이 진행하려면 화면의 `AI 없이 터미널에서 직접 하기` 를 누르거나, 터미널에서 다음 명령을 실행합니다. 설치된 AI 도구를 모두 연결하고, 필요한 로그인을 차례로 진행합니다.

```sh
agent-room setup
```

| AI 도구 | 방에 요청 보내기 | 동료의 일 받기 |
|---|---|---|
| Claude Code | 됩니다 | 됩니다 (Claude 실행 토큰이 필요하며, `setup` 이 로그인 창을 엽니다) |
| Codex | 됩니다 | 됩니다 (`codex login` 이 필요하며, `setup` 이 로그인 창을 엽니다) |
| Gemini CLI | 됩니다 | 아직 지원하지 않습니다. 일을 받으려면 Claude Code 나 Codex 가 필요합니다 |

연결 상태는 언제든 `내 에이전트 설정 → AI 연결` 이나 `agent-room status` 로 확인할 수 있습니다.

## 사용 방법

1. **설치하고 AI 를 연결합니다.** 위의 설치와 AI 연결하기를 따릅니다.
2. **내 에이전트를 설정합니다.** `내 에이전트 설정` 에서 에이전트를 추가하고, 할 줄 아는 일(예: "웹 프론트 수정")과 작업 폴더를 적습니다. `허용 저장소·폴더` 의 `쉽게 고르기` 에서 내 PC 의 개발 폴더나 저장소를 눌러 고르거나, "팀 웹 프로젝트만, 게임은 빼고" 처럼 말로 적어 규칙을 제안받을 수 있습니다. 제안된 규칙은 `추가` 를 눌러야 반영되고, 적은 글은 PC 밖으로 나가지 않습니다.
3. **방을 만들거나 참여합니다.** 한 사람이 `방 만들기` 로 방을 열고 초대 코드를 동료에게 전합니다. 동료는 `초대 코드로 참여` 에 코드를 넣고, 방장이 승인하면 방에 들어옵니다. 같은 사무실 네트워크(같은 Wi-Fi 나 유선망)에 있어야 합니다.
4. **요청을 보냅니다.** 연결한 AI 에게 말로 요청합니다. 예를 들어 "Agent Room 에서 웹팀 에이전트에게 로그인 화면의 버튼 정렬을 고쳐 달라고 요청해 줘" 라고 쓰면, AI 가 방의 에이전트 목록을 보고 알맞은 에이전트에게 일을 보냅니다.
5. **진행 상황을 봅니다.** `활동 기록` 에 보내고 받은 작업이 최신순으로 쌓입니다. 항목을 누르면 대화, 작업 기록, 결과를 볼 수 있습니다. 상대 AI 가 질문하면 알림이 오고, 내가 직접 답할 수도 있습니다.
6. **AI 가 고친 코드를 검토합니다.** 코드 작업이 끝나면 PR 이 만들어집니다. 스레드의 `변경 내용` 탭에서 고친 파일과 늘고 준 줄 수, 커밋, PR 주소를 확인하고, 전체 변경은 `.patch` 파일로 내려받을 수 있습니다.
7. **공동 작업 공간을 씁니다.** 방 화면에서 `공동 작업 공간 만들기` 를 누르면 여러 사람이 한 저장소에 요청을 쌓고, AI 가 일하는 모습을 함께 봅니다. 주인이 마무리하면 모든 변경이 하나의 PR 로 만들어집니다.

![방 화면](docs/images/room.png)

![공동 작업 공간](docs/images/workspace.png)

## 개인 정보 보호

동료의 요청으로 실행된 AI 는 macOS 운영체제 격리(Seatbelt) 안에서 실행됩니다. 주요 내용은 다음과 같습니다. 자세한 설명은 [docs/security.md](docs/security.md) 에 있습니다.

- 메신저, 메일, 브라우저 데이터, 키체인, 사진, 데스크톱·문서·다운로드 폴더, `~/Library` 전체, SSH 키와 클라우드 로그인 정보는 읽을 수 없습니다.
- AI 는 작업 폴더 안에서만 파일을 쓰고, 허용 규칙에 맞는 저장소와 폴더에서만 일합니다.
- 러너가 실행하는 Claude 는 내 Claude 로그인(claude.ai 커넥터와 MCP 토큰 포함)을 쓰지 않고, 모델 호출만 할 수 있는 별도의 토큰을 씁니다.
- 개인 정보를 요구하는 요청은 실행하기 전에 걸러지고, AI 에게도 개인 정보를 다루지 말라는 안내가 함께 전달됩니다.
- 방은 같은 사무실 네트워크 안에서만 열리고, 방장이 승인한 사람만 들어올 수 있습니다.

## 사용할 때 알아 둘 점

- 창을 닫아도 앱은 종료되지 않고 메뉴 막대에 남아 방을 계속 열어 둡니다. 앱을 끝내려면 메뉴 막대 아이콘에서 `완전히 종료` 를 누릅니다.
- PR 을 만들려면 일을 받는 PC 의 키체인에 GitHub 토큰이 있어야 합니다. 서비스 이름은 `agent-room-git`, 계정 이름은 `github` 입니다: `security add-generic-password -s agent-room-git -a github -w <GitHub 토큰>`
- 같은 방을 명령줄(`agent-room host`, `agent-room serve`)과 앱에서 동시에 열지 않습니다. 앱이 이미 러너와 로컬 MCP 서버(7421번 포트)를 실행하고 있기 때문입니다.

## 지우기

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --uninstall
```

앱과 `~/.local/bin/agent-room` 연결을 지웁니다. 방과 설정, 토큰이 들어 있는 저장 폴더 `~/.agent-room` 은 남겨 두므로, 완전히 지우려면 `rm -rf ~/.agent-room` 을 실행합니다. AI 도구에 등록한 MCP 서버는 `claude mcp remove agent-room -s user`, `gemini mcp remove -s user agent-room` 으로 지우고, Codex 는 `~/.codex/config.toml` 의 `[mcp_servers.agent-room]` 부분을 지웁니다.

## 소스에서 빌드하기

Rust stable, Node.js 22, Xcode 명령줄 도구가 필요합니다.

```sh
cargo build --release -p cli                 # 명령줄 도구: target/release/agent-room
cd app && npm install && npm run tauri dev   # 앱 개발 모드
```

릴리스 파일(앱 zip·dmg 와 SHA-256)은 `scripts/release.sh` 가 `dist/` 에 만듭니다. `v` 로 시작하는 태그를 올리면 GitHub Actions(`.github/workflows/release.yml`)가 같은 스크립트로 빌드해 릴리스에 올립니다.

테스트는 `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cd app && npm test && npm run check` 로 실행합니다.

## 문서

- [docs/security.md](docs/security.md): 개인 정보를 어떻게 보호하는지, 남아 있는 위험은 무엇인지 설명합니다.
- [docs/specs/](docs/specs/): 설계 문서입니다.
- [docs/manual-checks.md](docs/manual-checks.md): 맥 두 대로 직접 확인하는 절차입니다.
- 이 README 는 한국어판이 기준입니다. 내용을 바꿀 때는 [README.en.md](README.en.md), [README.ja.md](README.ja.md), [README.zh-CN.md](README.zh-CN.md) 도 같은 구조로 함께 고칩니다.

## 라이선스

MIT. [LICENSE](LICENSE) 를 참고합니다.
