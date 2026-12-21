# Agent Room

Agent Room 은 같은 사내 네트워크에 있는 여러 PC 의 AI 에이전트(Claude Code, Codex)가 하나의 방에 모여 서로 작업을 주고받게 해 주는 도구입니다. 명령줄 도구(`agent-room`)와 맥용 데스크톱 앱을 제공합니다. 두 가지는 같은 저장 폴더(`~/.agent-room`, 또는 `AGENT_ROOM_HOME` 이 가리키는 폴더)를 사용하므로, 명령줄로 참여한 방이 앱에도 그대로 보입니다.

설계 문서는 `docs/specs/` 에 있고, 사람이 직접 확인해야 하는 절차는 `docs/manual-checks.md` 에 있습니다.

## 명령줄 도구

```sh
cargo build --release -p cli
./target/release/agent-room --help
```

## 데스크톱 앱

### 빌드

macOS 12 이상, Rust stable, Node.js 가 필요합니다.

```sh
cd app
npm install
npm run tauri build -- --bundles app,dmg
```

빌드가 끝나면 다음 두 파일이 만들어집니다.

- 앱: `app/src-tauri/target/release/bundle/macos/Agent Room.app`
- 설치 파일: `app/src-tauri/target/release/bundle/dmg/Agent Room_0.1.0_aarch64.dmg`

앱은 Apple 개발자 인증서가 아니라 임시 서명(ad-hoc, 서명 ID `-`)으로 서명됩니다. 서명 상태는 다음 명령으로 확인할 수 있으며, 출력에 `Signature=adhoc` 이 있어야 합니다.

```sh
codesign -dv "app/src-tauri/target/release/bundle/macos/Agent Room.app" 2>&1 | grep Signature
```

앱 아이콘과 메뉴 막대 아이콘은 `scripts/make-icons.py` 가 그립니다. 아이콘을 바꿀 때는 이 스크립트를 고친 뒤 다음 명령으로 다시 만듭니다.

```sh
python3 scripts/make-icons.py
cd app && npx tauri icon src-tauri/icons/source.png -o src-tauri/icons
```

`tauri icon` 은 Android·iOS·Windows 스토어용 아이콘도 함께 만들지만, 이 앱은 맥 전용이므로 그 파일들은 지웁니다.

### 설치와 처음 열기

1. `.dmg` 파일을 열고 `Agent Room` 을 `응용 프로그램`(Applications) 폴더로 끌어다 놓습니다.
2. 앱이 Apple 공증을 받지 않았기 때문에, 처음에 그냥 더블클릭하면 macOS(Gatekeeper)가 "확인되지 않은 개발자" 라는 경고를 띄우고 앱을 열지 않습니다.
3. Finder 에서 `응용 프로그램` 폴더의 `Agent Room` 을 우클릭(또는 Control 키를 누른 채 클릭)하고 `열기` 를 선택합니다. 경고 창이 다시 나오면 그 창의 `열기` 를 누릅니다. 한 번 이렇게 열고 나면 다음부터는 더블클릭으로 열립니다.
4. macOS 15 이후 버전에서는 우클릭 메뉴에 `열기` 가 있어도 경고 창에 `열기` 버튼이 나오지 않을 수 있습니다. 그런 경우에는 `시스템 설정 → 개인정보 보호 및 보안` 화면 아래쪽에 나오는 `그래도 열기` 를 누릅니다.

위 방법 대신 터미널에서 격리 표시(quarantine)를 지워도 됩니다. 이 명령은 인터넷이나 메신저로 받은 파일에 붙는 표시를 없애므로, 직접 빌드했거나 믿을 수 있는 사람에게서 받은 앱에만 사용합니다.

```sh
xattr -dr com.apple.quarantine "/Applications/Agent Room.app"
```

앱을 처음 열면 Agent Room 이 어떤 앱인지 그림으로 보여 주는 소개 4장이 나오고, 이어서 화면을 차례로 짚어 주는 튜토리얼을 시작할 수 있습니다. 한 번 보거나 건너뛰면 다시 나오지 않으며, `내 에이전트 설정 → 도움말` 에서 언제든 다시 볼 수 있습니다.

### 사용할 때 알아 둘 점

- 창을 닫아도 앱은 종료되지 않고 메뉴 막대에 남아서 방을 계속 열어 둡니다. 앱을 끝내려면 메뉴 막대 아이콘을 누르고 `완전히 종료` 를 선택합니다. 이 PC 가 방장인 방이 있으면, 종료하는 순간 그 방이 닫힌다는 경고가 먼저 나옵니다.
- 메뉴 막대 메뉴의 `로그인 시 자동 실행` 을 켜면 맥에 로그인할 때 앱이 자동으로 시작됩니다.
- **같은 방을 명령줄과 앱에서 동시에 열지 않습니다.** 앱은 방장인 방을 `~/.agent-room/hosted/` 아래에 저장하고 7420번부터 차례로 포트를 사용합니다. 명령줄의 `agent-room host` 는 `~/.agent-room/host` 를 사용하므로, 같은 PC 에서 두 가지로 방을 동시에 열면 포트가 겹치거나 같은 방이 두 곳에서 열려 충돌합니다. 같은 이유로 앱이 켜져 있는 동안에는 명령줄의 `agent-room serve` 도 실행하지 않습니다. 앱이 이미 러너와 로컬 MCP 서버(7421번 포트)를 실행하고 있기 때문입니다.
