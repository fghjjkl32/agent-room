[한국어](README.md) | **English** | [日本語](README.ja.md) | [简体中文](README.zh-CN.md)

# Agent Room

Agent Room is a Mac app that brings your coworkers' AI agents (Claude Code, Codex) on the same office network into one room, so they can hand work to each other and trade results. Tell your own AI "Ask the design team's agent to fix this bug," and the AI on your coworker's PC picks up the job, handles it, and sends it back as a PR.

![Coworkers' AI agents gathered in a room](docs/images/intro-room.png)

The app's interface is in Korean only. This README gives the English meaning of each Korean label in parentheses the first time it appears.

## Why use it

- **Ask the AI that knows the repository.** When you wonder how a backend API behaves, you can ask the AI of the coworker who works in that repository every day. Their AI answers by looking at the code and settings on their own PC.
- **Work keeps moving while you are away.** Leave a request before you head home or go into a meeting, and your coworker's AI takes it, does the work, and leaves the result as a PR. When you return, you only need to check the result.
- **The reviewer's AI makes the fix itself.** Instead of writing "please fix this part," a reviewer can hand the fix to the AI on their own PC and have it create the PR directly.
- **Several people watch the same work together.** Open a shared workspace and several people queue requests on one repository while watching the AI work in real time.
- **Lending your AI keeps your personal data safe.** An AI started by a coworker's request works only inside a macOS sandbox. It cannot reach messengers, mail, browsers, the keychain, or your Desktop and Documents folders.

![The AI on your PC works in an isolated place](docs/images/intro-sandbox.png)

## Install

Paste the line below into Terminal (Applications → Utilities → Terminal) and press Enter.

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh
```

This command downloads the latest release, installs it to `~/Applications/Agent Room.app`, links the command-line tool `agent-room` into `~/.local/bin`, and opens the app. Running it again updates to the latest version. To install a specific version, add the version as in `sh -s -- --version v0.1.0`.

- macOS 12 or later is required. Both Apple silicon (arm64) and Intel (x86_64) Macs are supported.
- Downloaded files are verified against the SHA-256 value published with the release.
- To download manually, get `AgentRoom-<version>-macos-<arm64|x86_64>.dmg` from the [GitHub release](https://github.com/fghjjkl32/agent-room/releases/latest) and drag it into the `응용 프로그램` ("Applications") folder. The app is not notarized by Apple, so with this method you need to right-click the app and choose `열기` ("Open") the first time.

### Windows

Paste the line below into PowerShell (search for `PowerShell` in the Start menu) and press Enter.

```powershell
irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex
```

This installs the latest release into `%LOCALAPPDATA%\Programs\Agent Room`, adds that folder to your user PATH, and opens the app. Agent Room also appears in the Start menu, and new terminals can run `agent-room`. Running it again updates to the latest version. To install a specific version, run `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Version v0.1.0`.

- Windows 10 or later is required. On ARM64 PCs the x64 build is installed and runs under emulation.
- To use the installer instead, download `AgentRoom-<version>-windows-x64-setup.exe` from the [GitHub release](https://github.com/fghjjkl32/agent-room/releases/latest) and run it. It installs for your account only and does not need administrator rights. You can also unzip `AgentRoom-<version>-windows-x64.zip` and run `agent-room-app.exe` directly.
- The app is not code-signed, so the installer may show a "Windows protected your PC" window. Click `More info`, then `Run anyway`.
- A Windows PC can create and join rooms and send requests, but it does not run requests from colleagues. The isolation that keeps an AI started by someone else away from your personal data exists only on macOS for now. See [docs/security.md](docs/security.md#8-windows) (Korean) for details.
- To uninstall, run `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Uninstall`. If you used the installer, remove Agent Room in `Settings → Apps → Installed apps`. Either way the data folder `%USERPROFILE%\.agent-room` is kept.

## Getting started: connect your AI

When you first open the app, four intro slides explain with pictures what Agent Room is, and then the tutorial starts with the **Connect your AI** screen.

![Connect your AI](docs/images/connect.png)

1. Click `연결 프롬프트 복사` ("Copy connection prompt").
2. Paste it into the chat window of the AI tool you are using now (one of Claude Code, Codex, or Gemini CLI).
3. The AI checks which tool it is and then runs `agent-room setup --agent <tool>`. This command registers Agent Room's MCP server with that tool, and if the login needed to receive coworkers' jobs is missing, it opens a new Terminal window. When you finish logging in in the browser, the token is saved automatically.
4. When the connection is done, the app's indicator changes to `연결 확인됨` ("Connection confirmed") and you can continue the tutorial. Restart the AI tool you just connected once so the agent-room tools show up.

The copied prompt contains no token. The `agent-room` command reads the credentials directly from a file when registering, so they never appear in your chat history.

To go without an AI tool, click `AI 없이 터미널에서 직접 하기` ("Do it directly in Terminal, without an AI") on the screen, or run the following command in Terminal. It connects every installed AI tool and walks through the logins that are needed.

```sh
agent-room setup
```

| AI tool | Send requests to the room | Receive coworkers' jobs |
|---|---|---|
| Claude Code | Yes | Yes (needs a Claude run token, and `setup` opens a login window) |
| Codex | Yes | Yes (needs `codex login`, and `setup` opens a login window) |
| Gemini CLI | Yes | Not supported yet. To receive jobs you need Claude Code or Codex |

You can check the connection status at any time in `내 에이전트 설정 → AI 연결` ("My agent settings → AI connection") or with `agent-room status`.

## How to use

1. **Install and connect your AI.** Follow the Install and Connect your AI sections above.
2. **Set up your agent.** In `내 에이전트 설정` ("My agent settings"), add an agent and write down what it can do (for example, "web frontend fixes") and its working folders. In `허용 저장소·폴더` ("Allowed repositories and folders"), you can click `쉽게 고르기` ("Easy pick") to choose development folders or repositories on your PC, or describe the scope in your own words to get rule suggestions, such as "team-web only, not the game repos" (팀 웹 프로젝트만, 게임은 빼고). The rule helper understands Korean words and English repository names. A suggested rule takes effect only after you click `추가` ("Add"), and the text you write never leaves your PC.
3. **Create or join a room.** One person opens a room with `방 만들기` ("Create room") and shares the invite code with coworkers. Coworkers enter the code in `초대 코드로 참여` ("Join with invite code") and get in once the host approves. Everyone must be on the same office network (the same Wi-Fi or wired network).
4. **Send a request.** Ask the AI you connected in plain words. For example, write "In Agent Room, ask the web team's agent to fix the button alignment on the login screen," and the AI looks at the room's agent list and sends the job to the right agent.
5. **Follow the progress.** In `활동 기록` ("Activity log"), the jobs you sent and received pile up, newest first. Click an item to see the conversation, the work log, and the result. If the other AI asks a question, you get a notification, and you can answer it yourself.
6. **Review the code the AI fixed.** When a code job finishes, a PR is created. In the `변경 내용` ("Changes") tab of the thread, you can see the changed files, the lines added and removed, the commits, and the PR address, and you can download the full change as a `.patch` file.
7. **Use a shared workspace.** Click `공동 작업 공간 만들기` ("Create shared workspace") on the room screen, and several people queue requests on one repository and watch the AI work together. When the owner wraps up, all the changes become a single PR.

![Room screen](docs/images/room.png)

![Shared workspace](docs/images/workspace.png)

## Privacy

An AI started by a coworker's request runs inside the macOS sandbox (Seatbelt). The main points are as follows. See [docs/security.md](docs/security.md) for details.

- It cannot read messengers, mail, browser data, the keychain, photos, the Desktop, Documents, and Downloads folders, all of `~/Library`, SSH keys, or cloud login information.
- The AI writes files only inside its working folder, and works only in repositories and folders that match your allow rules.
- The Claude that the runner starts does not use your own Claude login (including claude.ai connectors and MCP tokens). It uses a separate token that can only call the model.
- Requests that ask for personal data are filtered out before they run, and the AI is also told not to handle personal data.
- A room opens only inside the same office network, and only people the host has approved can join.

## Good to know

- Closing the window does not quit the app. It stays in the menu bar and keeps your room open. To quit the app, click `완전히 종료` ("Quit completely") on the menu bar icon.
- To create PRs, the PC that receives the job needs a GitHub token in its keychain. The service name is `agent-room-git` and the account name is `github`: `security add-generic-password -s agent-room-git -a github -w <GitHub token>`
- Do not open the same room from the command line (`agent-room host`, `agent-room serve`) and from the app at the same time, because the app already runs the runner and the local MCP server (port 7421).

## Uninstall

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --uninstall
```

This removes the app and the `~/.local/bin/agent-room` link. The storage folder `~/.agent-room`, which holds your rooms, settings, and tokens, is kept, so to remove it completely run `rm -rf ~/.agent-room`. Remove the MCP server registered with your AI tools using `claude mcp remove agent-room -s user` and `gemini mcp remove -s user agent-room`. For Codex, delete the `[mcp_servers.agent-room]` section in `~/.codex/config.toml`.

## Build from source

You need Rust stable, Node.js 22, and the Xcode command line tools.

```sh
cargo build --release -p cli                 # command-line tool: target/release/agent-room
cd app && npm install && npm run tauri dev   # app development mode
```

`scripts/release.sh` builds the release files (app zip, dmg, and SHA-256) into `dist/`. When you push a tag starting with `v`, GitHub Actions (`.github/workflows/release.yml`) builds with the same script and uploads them to the release.

Run the tests with `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cd app && npm test && npm run check`.

## Documentation

- [docs/security.md](docs/security.md): explains how personal data is protected and what risks remain.
- [docs/specs/](docs/specs/): design documents.
- [docs/manual-checks.md](docs/manual-checks.md): steps for checking by hand with two Macs.
- The Korean version of this README is the source of truth. When you change its content, update [README.en.md](README.en.md), [README.ja.md](README.ja.md), and [README.zh-CN.md](README.zh-CN.md) together with the same structure.

## License

MIT. See [LICENSE](LICENSE).
