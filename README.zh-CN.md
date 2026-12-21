[한국어](README.md) | [English](README.en.md) | [日本語](README.ja.md) | **简体中文**

# Agent Room

Agent Room 是一款 Mac 应用，让同一办公室网络中同事们的 AI 智能体（Claude Code、Codex）聚集在同一个房间里，相互委派任务并交换结果。你只要对自己使用的 AI 说"请让设计团队的智能体修复这个 bug"，同事电脑上的 AI 就会接下这项任务、完成处理，并以 PR 的形式交还给你。

![聚集在房间里的同事们的 AI 智能体](docs/images/intro-room.png)

应用界面仅提供韩语。本 README 在韩语界面文字第一次出现时，会在括号中附上中文含义。

## 为什么使用

- **向最了解该仓库的 AI 提问。** 想知道后端 API 如何运作时，可以直接询问每天维护该仓库的同事的 AI。同事的 AI 会查看自己电脑上的代码和配置后作答。
- **你不在时，工作也在推进。** 下班或进会议室之前留下请求，同事的 AI 就会接手工作，并以 PR 的形式留下结果。回来后只需确认结果即可。
- **审查者的 AI 直接动手修改。** 审查的人不必再写"请修改这一处"，而是可以把修改交给自己电脑上的 AI，直接创建 PR。
- **多人一起查看同一项工作。** 打开共享工作区后，多人可以向同一个仓库堆叠请求，并实时一起观看 AI 工作。
- **借出 AI，个人信息依然安全。** 因同事的请求而运行的 AI 只在 macOS 沙盒中工作，无法接触即时通讯软件、邮件、浏览器、钥匙串以及桌面、文稿文件夹。

![你电脑上的 AI 在隔离环境中工作](docs/images/intro-sandbox.png)

## 安装

在终端（应用程序 → 实用工具 → 终端）中粘贴下面这一行，然后按回车键。

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh
```

该命令会下载最新版本，安装到 `~/Applications/Agent Room.app`，把命令行工具 `agent-room` 链接到 `~/.local/bin`，然后打开应用。再次运行会更新到最新版本。若要安装指定版本，请像 `sh -s -- --version v0.1.0` 这样加上版本号。

- 需要 macOS 12 或更高版本，同时支持 Apple 芯片（arm64）和 Intel（x86_64）的 Mac。
- 下载的文件会用随发布版一同上传的 SHA-256 值进行校验。
- 如需手动下载，请从 [GitHub 发布页](https://github.com/fghjjkl32/agent-room/releases/latest)获取 `AgentRoom-<版本>-macos-<arm64|x86_64>.dmg`，并拖到 `응용 프로그램`（应用程序）文件夹。由于该应用未经 Apple 公证，用这种方式安装时，第一次需要右键点击应用并选择 `열기`（打开）。

### Windows

在 PowerShell（在开始菜单中搜索 `PowerShell`）中粘贴下面这一行，然后按回车键。

```powershell
irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex
```

该命令会把最新版本安装到 `%LOCALAPPDATA%\Programs\Agent Room`，把该文件夹加入用户 PATH，然后打开应用。开始菜单中也会出现 Agent Room，新打开的终端可以直接使用 `agent-room` 命令。再次运行会更新到最新版本。若要安装指定版本，请运行 `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Version v0.1.0`。

- 需要 Windows 10 或更高版本。ARM64 电脑会安装 x64 版本，并通过仿真运行。
- 如需使用安装程序，请从 [GitHub 发布页](https://github.com/fghjjkl32/agent-room/releases/latest)下载 `AgentRoom-<版本>-windows-x64-setup.exe` 并运行。它只为当前账户安装，不需要管理员权限。也可以解压 `AgentRoom-<版本>-windows-x64.zip`，直接运行 `agent-room-app.exe`。
- 应用没有代码签名，运行安装程序时可能会出现“Windows 已保护你的电脑”窗口。请点击 `更多信息`，再点击 `仍要运行`。
- Windows 电脑可以创建和加入房间、发送请求，但不会执行同事发来的请求。因为把他人请求启动的 AI 与个人信息隔离开的机制，目前只在 macOS 上提供。详情见 [docs/security.md](docs/security.md#8-windows)（韩语）。
- 卸载时运行 `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Uninstall`。如果是用安装程序安装的，请在 `设置 → 应用 → 已安装的应用` 中删除。两种方式都会保留数据文件夹 `%USERPROFILE%\.agent-room`。

## 快速开始：连接 AI

首次打开应用时，会出现 4 页图文介绍，说明 Agent Room 是一款什么样的应用，随后教程会从 **连接 AI** 界面开始。

![连接 AI](docs/images/connect.png)

1. 点击 `연결 프롬프트 복사`（复制连接提示词）。
2. 把它粘贴到你当前使用的 AI 工具（Claude Code、Codex、Gemini CLI 之一）的对话窗口中。
3. AI 会先确认自己是哪个工具，然后运行 `agent-room setup --agent <工具>`。该命令会把 Agent Room 的 MCP 服务器注册到该工具中；如果缺少接收同事任务所需的登录，会打开一个新的终端窗口。在浏览器中完成登录后，令牌会自动保存。
4. 连接完成后，应用中的状态会变为 `연결 확인됨`（已确认连接），即可继续教程。刚连接的 AI 工具需要重新启动一次，才能看到 agent-room 的工具。

复制的提示词中不包含令牌。认证信息由 `agent-room` 命令直接从文件中读取并注册，因此不会留在对话记录里。

如果不使用 AI 工具，可以点击界面上的 `AI 없이 터미널에서 직접 하기`（不用 AI，直接在终端中操作），或在终端中运行下面的命令。它会连接所有已安装的 AI 工具，并依次完成所需的登录。

```sh
agent-room setup
```

| AI 工具 | 向房间发送请求 | 接收同事的任务 |
|---|---|---|
| Claude Code | 可以 | 可以（需要 Claude 运行令牌，`setup` 会打开登录窗口） |
| Codex | 可以 | 可以（需要执行 `codex login`，`setup` 会打开登录窗口） |
| Gemini CLI | 可以 | 暂不支持。要接收任务，需要 Claude Code 或 Codex |

连接状态可随时在 `내 에이전트 설정 → AI 연결`（我的智能体设置 → AI 连接）或通过 `agent-room status` 查看。

## 使用方法

1. **安装并连接 AI。** 按照上面的安装和连接 AI 部分操作。
2. **设置我的智能体。** 在 `내 에이전트 설정`（我的智能体设置）中添加智能体，并填写它能做的事（例如"网页前端修改"）和工作文件夹。在 `허용 저장소·폴더`（允许的仓库和文件夹）的 `쉽게 고르기`（轻松选择）中，可以直接点选你电脑上的开发文件夹或仓库；也可以用自己的话描述范围，让系统建议规则，例如"只要 team-web，不要游戏相关的"（韩语原文：팀 웹 프로젝트만, 게임은 빼고）。规则助手能理解韩语词汇和英文仓库名。建议的规则只有点击 `추가`（添加）后才会生效，你输入的文字不会离开你的电脑。
3. **创建或加入房间。** 一个人通过 `방 만들기`（创建房间）开启房间，并把邀请码告诉同事。同事在 `초대 코드로 참여`（通过邀请码加入）中输入邀请码，房主批准后即可进入房间。大家必须位于同一办公室网络（同一个 Wi-Fi 或有线网络）中。
4. **发送请求。** 用自然语言向已连接的 AI 提出请求。例如写"在 Agent Room 里，请让网页团队的智能体修复登录界面的按钮对齐问题"，AI 就会查看房间里的智能体列表，把任务发给合适的智能体。
5. **查看进度。** 在 `활동 기록`（活动记录）中，发送和接收的任务会按最新在前的顺序排列。点击某一项，可以查看对话、工作记录和结果。对方的 AI 提问时会收到通知，你也可以亲自回答。
6. **审查 AI 修改的代码。** 代码任务完成后会创建 PR。在线程的 `변경 내용`（变更内容）标签页中，可以查看修改的文件、增减的行数、提交以及 PR 地址，并可将全部变更下载为 `.patch` 文件。
7. **使用共享工作区。** 在房间界面点击 `공동 작업 공간 만들기`（创建共享工作区），多人就可以向同一个仓库堆叠请求，并一起观看 AI 工作。所有者收尾后，全部变更会合并成一个 PR。

![房间界面](docs/images/room.png)

![共享工作区](docs/images/workspace.png)

## 个人信息保护

因同事的请求而运行的 AI，会在 macOS 操作系统级别的隔离（Seatbelt）中运行。主要内容如下。详细说明见 [docs/security.md](docs/security.md)。

- 无法读取即时通讯软件、邮件、浏览器数据、钥匙串、照片、桌面、文稿和下载文件夹、整个 `~/Library`、SSH 密钥以及云服务登录信息。
- AI 只会在工作文件夹内写入文件，并且只在符合允许规则的仓库和文件夹中工作。
- 运行器启动的 Claude 不使用你自己的 Claude 登录（包括 claude.ai 连接器和 MCP 令牌），而是使用另一个只能调用模型的令牌。
- 索取个人信息的请求会在执行前被过滤，同时也会向 AI 传达不要处理个人信息的指示。
- 房间只会在同一办公室网络内开启，只有房主批准的人才能加入。

## 使用时需要了解的事项

- 关闭窗口并不会退出应用，应用会留在菜单栏中，让房间保持开启。要退出应用，请在菜单栏图标上点击 `완전히 종료`（完全退出）。
- 要创建 PR，接收任务的电脑的钥匙串中必须有 GitHub 令牌。服务名为 `agent-room-git`，账户名为 `github`：`security add-generic-password -s agent-room-git -a github -w <GitHub 令牌>`
- 请不要同时用命令行（`agent-room host`、`agent-room serve`）和应用开启同一个房间，因为应用已经在运行运行器和本地 MCP 服务器（7421 端口）。

## 卸载

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --uninstall
```

这会删除应用和 `~/.local/bin/agent-room` 链接。存放房间、设置和令牌的数据文件夹 `~/.agent-room` 会被保留，如需彻底删除，请运行 `rm -rf ~/.agent-room`。注册到 AI 工具中的 MCP 服务器，可用 `claude mcp remove agent-room -s user` 和 `gemini mcp remove -s user agent-room` 删除；Codex 则删除 `~/.codex/config.toml` 中的 `[mcp_servers.agent-room]` 部分。

## 从源码构建

需要 Rust stable、Node.js 22 和 Xcode 命令行工具。

```sh
cargo build --release -p cli                 # 命令行工具：target/release/agent-room
cd app && npm install && npm run tauri dev   # 应用开发模式
```

发布文件（应用 zip、dmg 和 SHA-256）由 `scripts/release.sh` 生成到 `dist/` 中。推送以 `v` 开头的标签后，GitHub Actions（`.github/workflows/release.yml`）会使用同一个脚本构建，并上传到发布页。

测试通过 `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 以及 `cd app && npm test && npm run check` 运行。

## 文档

- [docs/security.md](docs/security.md)：说明如何保护个人信息，以及仍然存在哪些风险。
- [docs/specs/](docs/specs/)：设计文档。
- [docs/manual-checks.md](docs/manual-checks.md)：用两台 Mac 手动验证的步骤。
- 本 README 以韩语版为准。修改内容时，请同时按相同结构修改 [README.en.md](README.en.md)、[README.ja.md](README.ja.md) 和 [README.zh-CN.md](README.zh-CN.md)。

## 许可证

MIT。请参阅 [LICENSE](LICENSE)。
