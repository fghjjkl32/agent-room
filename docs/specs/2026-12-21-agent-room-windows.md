# Agent Room Windows 지원 (2026-12-21)

## 목표

Windows 10/11 (x64, 가능하면 arm64) PC 에서 Agent Room 앱과 `agent-room` 명령을 설치해 쓸 수 있게 한다.
Windows PC 는 방을 만들고(방장), 방에 들어가고, 내 AI 도구(Claude Code, Codex, Gemini CLI)를 연결해 요청을 보내고 결과를 받을 수 있다.

## 개인 정보 보호 결정: Windows 는 동료의 요청을 실행하지 않는다 (fail closed)

사용자 규칙: 다른 사람의 요청으로 실행된 AI 는 PC 주인의 개인 정보(카카오톡, 슬랙 DM, 메일, 브라우저 데이터·비밀번호·기록, 자격 증명 관리자, 개인 문서)에 닿으면 안 되고, 이 보호는 프롬프트가 아니라 운영체제가 강제해야 한다.

검토한 Windows 방법과 이번에 쓰지 않는 이유:

| 방법 | 읽기 차단 | 막히는 점 |
|---|---|---|
| AppContainer / LPAC | 강함: ACL 에 컨테이너 SID 가 없는 곳은 모두 거부 (`%USERPROFILE%`, 다른 드라이브 포함) | 루프백(127.0.0.1) 접속이 기본으로 막혀 Agent Room MCP 에 닿지 못함. 예외 등록(`NetworkIsolationSetAppContainerConfig`)은 관리자 권한이 필요하고 그 앱의 모든 로컬 포트를 연다. Claude Code 는 Windows 에서 Git Bash(MSYS2)를 쓰는데 MSYS2 런타임과 Node.js 가 AppContainer 안에서 동작하는지 확인하지 못함. 개발 도구 폴더마다 컨테이너 SID 에 읽기 ACL 을 더해야 함 |
| 제한 토큰 (restricted token) | 약함: 제한 SID 목록으로 쓰기는 좁힐 수 있지만 읽기는 사용자 SID 로 계속 허용됨 | 개인 데이터 읽기를 막지 못함 |
| 전용 저권한 로컬 사용자 | 중간: 주인의 프로필(`C:\Users\<주인>`)과 DPAPI·자격 증명 관리자는 막힘 | 계정 생성에 관리자 권한 필요. `D:\`, `C:\dev` 처럼 기본 ACL 이 `Authenticated Users` 에게 열린 곳은 읽힘. 로컬 포트 제한 수단 없음 |
| Windows Sandbox | 강함 (별도 VM) | Pro/Enterprise 전용, 시작이 느리고 작업 폴더 공유·도구 설치를 매번 해야 함 |
| Job object | 없음 (자원·자식 프로세스 관리용) | 파일 접근을 막지 못함 |
| Codex 자체 Windows 샌드박스 | 쓰기·네트워크 위주 | 읽기를 막지 않고 Claude Code 에는 적용되지 않음 |

이번 작업에서는 위 방법 중 어느 것도 Windows 실제 PC 에서 Claude Code·Codex 와 함께 검증할 수 없으므로 **Windows 는 fail closed** 로 한다.

- `runner::sandbox::available()` 은 Windows 에서 항상 `None`.
- Windows 에서는 `[privacy] unsafe_no_sandbox = true` 도 받지 않는다 (경고와 함께 무시). macOS 에서는 지금처럼 동작.
- `serve` 는 할 줄 아는 일을 하나도 방에 등록하지 않고, 이유를 한국어로 출력한다.
- 앱은 Windows 에서 "이 PC 는 동료의 요청을 실행하지 않습니다" 를 에이전트 설정의 개인 정보 보호 부분과 AI 도구 줄에 표시한다.
- `agent-room setup` 은 Windows 에서 러너 로그인(새 터미널 창, `claude setup-token`)을 하지 않는다. `agent-room login` 은 이유를 알리고 끝난다.
- 다음 단계(별도 작업): AppContainer + 작업 폴더 ACL + MCP 를 named pipe 로 중계하는 방식을 Windows 실기에서 검증한다. 자세한 내용은 `docs/security.md`.

## 엔진·CLI 변경 (crates)

1. 홈 폴더: `HOME` 이 없으면 `USERPROFILE` (`cli::user_home`, runner 의 `RunContext`/`AnswerCfg` 기본값). `serve` 의 홈 검사는 Windows 경로(`C:\`)도 받는다.
2. 실행 파일 이름: `CLI_NAME` 은 Windows 에서 `agent-room.exe`. 명령 찾기(`resolve_ai_command`)는 Windows 에서 `PATH` × `PATHEXT` 를 직접 찾는다 (`sh` 없이).
3. CLI 연결(`link_cli`): macOS 는 `~/.local/bin` 링크(지금 그대로). Windows 는 앱 폴더를 사용자 `PATH`(HKCU\Environment) 에 더한다. `link_path` 는 Windows 에서 앱 폴더의 `agent-room.exe` 자체이고, "연결됨" 은 그 폴더가 사용자 PATH 에 있는지로 판단한다.
4. 클립보드 읽기(`claude-token --from-clipboard`): Windows 는 PowerShell `Get-Clipboard`.
5. `index.lock` 정리: Windows 는 `lsof` 없이 나이만 보고 지우기를 시도하고, 열려 있어 못 지우면 그대로 둔다.
6. Codex `config.toml` 고치기: 파일 모드(0600)는 unix 에서만. Windows 는 사용자 프로필의 상속 ACL(주인만)에 맡긴다.
7. Agent Room 저장 폴더(`%USERPROFILE%\.agent-room`): Windows 에서 처음 만들 때 `icacls` 로 상속을 끊고 주인·SYSTEM 만 남긴다 (실패해도 동작은 계속, 경고 한 줄).
8. 프로세스 그룹 종료: Windows 는 실행 자체를 하지 않으므로 지금의 `cfg(unix)` 분기를 유지한다.
9. 테스트: `sh` 가짜 에이전트·unix 링크에 기대는 테스트 파일은 `cfg(unix)` 로 묶고, Windows 전용 테스트(실행 거절, 홈 폴더, 명령 찾기)를 더한다.

## 앱 (Tauri / Svelte)

- 새 명령 `platform` → `{ os: "macos" | "windows" | "linux" }`. 프런트는 `lib/platform.ts` 에서 시작할 때 한 번 읽는다. 목 모드는 `?os=windows` (또는 `VITE_MOCK_OS`) 로 바꾼다.
- 복사해 붙여 넣는 글은 모두 OS 별로 만든다: AI 연결 프롬프트(Windows: `& "C:\…\agent-room.exe" setup --agent <도구>` PowerShell 문법, 새 터미널 창 문구 없음), "AI 없이 터미널에서 직접 하기" 한 줄(PowerShell), 터미널 여는 방법 안내, 규칙 도우미의 경로 예시(`C:\Users\me\dev` / `~/development`), 단축키(Ctrl / ⌘), 자동 실행 안내(로그인하면 알림 영역에서 시작), 메뉴 막대 → 알림 영역, Finder → 파일 탐색기.
- 각 빌더는 OS 두 가지 모두 단위 테스트.
- 번들: macOS 는 지금 그대로(`app`, `dmg`). Windows 는 NSIS(`-setup.exe`, 사용자별 설치)와 zip. `agent-room.exe` 를 앱 실행 파일 옆에 둔다.

## 설치·배포

- `install.ps1`: `irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex`. 최신 릴리스, 아키텍처 감지(x64 / arm64), sha256 확인, `%LOCALAPPDATA%\Programs\Agent Room` 에 설치, 사용자 PATH 에 추가, `-Uninstall`, `-Version`, 한국어 안내. 실행 중인 앱은 설치 폴더의 것만 종료.
- 릴리스 파일: `AgentRoom-<ver>-windows-x64.zip`, `AgentRoom-<ver>-windows-x64-setup.exe`, 각 `.sha256`.
- CI: `.github/workflows/ci.yml` (push·PR: macOS 와 Windows 에서 `cargo test`, `cargo clippy -D warnings`, `npm test`, `npm run check`), `release.yml` 에 Windows 작업 추가.
- 서명하지 않은 빌드라 SmartScreen 경고가 뜬다: "추가 정보 → 실행" 안내를 README 와 install.ps1 에 둔다.
- README 4개 언어에 Windows 설치 부분만 더한다.
