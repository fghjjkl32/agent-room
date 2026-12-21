[한국어](README.md) | [English](README.en.md) | **日本語** | [简体中文](README.zh-CN.md)

# Agent Room

Agent Room は、同じオフィスネットワークにいる同僚の AI エージェント(Claude Code、Codex)をひとつの部屋に集め、お互いに仕事を依頼して結果をやり取りできるようにする Mac 用アプリです。自分が使っている AI に「デザインチームのエージェントに、このバグを直すよう依頼して」と話しかけると、同僚の PC の AI がその仕事を受けて処理し、PR として返してくれます。

![部屋に集まった同僚の AI エージェント](docs/images/intro-room.png)

アプリの画面は韓国語のみです。この README では、韓国語のラベルが初めて出てくるときに、日本語の意味をかっこ内に添えます。

## なぜ使うのか

- そのリポジトリをよく知る AI に聞けます。バックエンド API の動きが気になるときは、そのリポジトリを毎日扱っている同僚の AI に質問します。同僚の AI は、自分の PC にあるコードや設定を見て答えます。
- 席を外している間も仕事が進みます。退勤や会議の前に依頼を残しておけば、同僚の AI が受け取って作業し、結果を PR として残します。戻ってきたら結果を確認するだけです。
- レビュアーの AI が直接直します。レビューする人は「ここを直してください」と書く代わりに、自分の PC の AI に修正を任せて PR を作ります。
- 複数人でひとつの作業を一緒に見られます。共同作業スペースを開くと、複数人がひとつのリポジトリに依頼を積み、AI が作業する様子を一緒に見られます。
- AI を貸しても個人情報は安全です。同僚の依頼で動いた AI は、macOS のサンドボックス内でのみ動作します。メッセンジャー、メール、ブラウザ、キーチェーン、デスクトップや書類フォルダには触れません。

![自分の PC の AI は隔離された場所で作業します](docs/images/intro-sandbox.png)

## インストール

ターミナル(アプリケーション → ユーティリティ → ターミナル)に、次の 1 行を貼り付けて Enter キーを押します。

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh
```

このコマンドは、最新のリリースをダウンロードして `~/Applications/Agent Room.app` にインストールし、コマンドラインツール `agent-room` を `~/.local/bin` にリンクしたあと、アプリを開きます。もう一度実行すると、最新バージョンに更新されます。特定のバージョンをインストールするには、`sh -s -- --version v0.1.0` のようにバージョンを付けます。

- macOS 12 以降が必要です。Apple シリコン(arm64)と Intel(x86_64)の Mac のどちらにも対応しています。
- ダウンロードしたファイルは、リリースに一緒に載せている SHA-256 値で確認します。
- 手動でダウンロードする場合は、[GitHub リリース](https://github.com/fghjjkl32/agent-room/releases/latest)から `AgentRoom-<バージョン>-macos-<arm64|x86_64>.dmg` を取得し、`응용 프로그램`(アプリケーション)フォルダにドラッグします。このアプリは Apple の公証を受けていないため、この方法でインストールした場合は、初回のみアプリを右クリックして `열기`(開く)を選ぶ必要があります。

### Windows

PowerShell(スタートメニューで `PowerShell` を検索)に次の 1 行を貼り付けて Enter キーを押します。

```powershell
irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex
```

このコマンドは、最新のリリースを `%LOCALAPPDATA%\Programs\Agent Room` にインストールし、そのフォルダをユーザーの PATH に追加してからアプリを開きます。スタートメニューにも Agent Room が追加され、新しく開いたターミナルで `agent-room` コマンドを使えます。もう一度実行すると、最新バージョンに更新されます。特定のバージョンをインストールするには、`& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Version v0.1.0` を実行します。

- Windows 10 以降が必要です。ARM64 の PC には x64 版がインストールされ、エミュレーションで動きます。
- インストーラーを使う場合は、[GitHub リリース](https://github.com/fghjjkl32/agent-room/releases/latest)から `AgentRoom-<バージョン>-windows-x64-setup.exe` をダウンロードして実行します。管理者権限なしで、自分のアカウントにだけインストールされます。zip(`AgentRoom-<バージョン>-windows-x64.zip`)を展開して `agent-room-app.exe` を直接実行することもできます。
- アプリにコード署名がないため、インストーラーを実行すると「Windows によって PC が保護されました」という画面が出ることがあります。`詳細情報` を押してから `実行` を押します。
- Windows の PC でもルームの作成・参加とリクエストの送信はできますが、同僚からのリクエストは実行しません。他の人のリクエストで動く AI を個人情報から切り離す隔離が、今のところ macOS にしかないためです。詳しくは [docs/security.md](docs/security.md#8-windows)(韓国語)を参照してください。
- アンインストールするには `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Uninstall` を実行します。インストーラーでインストールした場合は、`設定 → アプリ → インストールされているアプリ` から削除します。どちらの場合も、保存フォルダ `%USERPROFILE%\.agent-room` は残ります。

## はじめに: AI を接続する

アプリを初めて開くと、Agent Room がどんなアプリなのかを絵で説明する紹介 4 枚が表示され、続いてチュートリアルが `AI 연결하기`(AI を接続する)画面から始まります。

![AI を接続する](docs/images/connect.png)

1. `연결 프롬프트 복사`(接続プロンプトをコピー)をクリックします。
2. Claude Code、Codex、Gemini CLI のうち、今使っている AI ツールのチャット欄に貼り付けます。
3. AI が自分がどのツールかを確認したうえで、`agent-room setup --agent <ツール>` を実行します。このコマンドが Agent Room の MCP サーバーをそのツールに登録し、同僚の仕事を受けるのに必要なログインがなければ、新しいターミナルウィンドウを開きます。ブラウザでログインを終えると、トークンが自動的に保存されます。
4. 接続が終わると、アプリの表示が `연결 확인됨`(接続を確認しました)に変わり、チュートリアルを続けられます。今接続した AI ツールは、一度再起動すると agent-room のツールが表示されます。

コピーされるプロンプトにトークンは含まれません。認証情報は `agent-room` コマンドがファイルから直接読み取って登録するため、会話履歴には残りません。

AI ツールを使わずに進めるには、画面の `AI 없이 터미널에서 직접 하기`(AI なしでターミナルから直接行う)をクリックするか、ターミナルで次のコマンドを実行します。このコマンドは、インストール済みの AI ツールをすべて接続し、必要なログイン画面を順に開きます。

```sh
agent-room setup
```

| AI ツール | 部屋に依頼を送る | 同僚の仕事を受ける |
|---|---|---|
| Claude Code | できます | できます。Claude の実行用トークンが必要で、`setup` がログイン画面を開きます |
| Codex | できます | できます。`codex login` が必要で、`setup` がログイン画面を開きます |
| Gemini CLI | できます | まだ対応していません。仕事を受けるには Claude Code か Codex が必要です |

接続の状態は、`내 에이전트 설정 → AI 연결`(自分のエージェント設定 → AI 接続)や `agent-room status` で確認します。

## 使い方

1. インストールして AI を接続します。手順は上の「インストール」と「はじめに」にあります。
2. 自分のエージェントを設定します。`내 에이전트 설정`(自分のエージェント設定)でエージェントを追加し、できる仕事(例: 「Web フロントの修正」)と作業フォルダを書きます。`허용 저장소·폴더`(許可するリポジトリ・フォルダ)の `쉽게 고르기`(かんたん選択)では、自分の PC の開発フォルダやリポジトリをクリックして選びます。「team-web だけ、ゲームは除いて」(韓国語の原文: 팀 웹 프로젝트만, 게임은 빼고)のように言葉で書くと、それに合うルールが提案されます。ルール補助は韓国語と英語のリポジトリ名を理解します。提案されたルールは `추가`(追加)を押して初めて反映され、書いた文章が PC の外に出ることはありません。
3. 部屋を作る、または参加します。1 人が `방 만들기`(部屋を作る)で部屋を開き、招待コードを同僚に伝えます。同僚は `초대 코드로 참여`(招待コードで参加)にコードを入力し、ホストが承認すると部屋に入れます。同じオフィスネットワーク(同じ Wi-Fi または有線ネットワーク)にいる必要があります。
4. 依頼を送ります。接続した AI に言葉で依頼します。たとえば「Agent Room で、Web チームのエージェントにログイン画面のボタンの位置を直すよう依頼して」と書くと、AI が部屋のエージェント一覧を見て、適切なエージェントに仕事を送ります。
5. 進み具合を確認します。`활동 기록`(アクティビティ履歴)に、送った作業と受けた作業が新しい順に並びます。項目をクリックすると、会話、作業ログ、結果が表示されます。相手の AI から質問が来ると通知が届き、自分で答えることもできます。
6. AI が直したコードをレビューします。コード作業が終わると PR が作られます。スレッドの `변경 내용`(変更内容)タブで、変更したファイル、増減した行数、コミット、PR の URL を確認します。全体の変更を `.patch` ファイルとしてダウンロードすることもできます。
7. 共同作業スペースを使います。部屋の画面で `공동 작업 공간 만들기`(共同作業スペースを作る)をクリックすると、複数人がひとつのリポジトリに依頼を積み、AI が作業する様子を一緒に見られます。オーナーが仕上げると、すべての変更がひとつの PR にまとまります。

![部屋の画面](docs/images/room.png)

![共同作業スペース](docs/images/workspace.png)

## 個人情報の保護

同僚の依頼で動いた AI は、macOS の OS レベルの隔離(Seatbelt)の中で実行されます。主な内容は次のとおりです。詳しくは [docs/security.md](docs/security.md) を参照してください。

- メッセンジャー、メール、ブラウザのデータ、キーチェーン、写真、デスクトップ・書類・ダウンロードフォルダ、`~/Library` 全体、SSH キー、クラウドのログイン情報は読めません。
- AI は作業フォルダの中にだけファイルを書き込み、許可ルールに合うリポジトリとフォルダでだけ作業します。
- ランナーが起動する Claude は、自分の Claude ログイン(claude.ai コネクタと MCP トークンを含む)を使わず、モデルの呼び出しだけができる別のトークンを使います。
- 個人情報を要求する依頼は、実行する前に除外されます。AI にも、個人情報を扱わないようにという指示が一緒に渡されます。
- 部屋は同じオフィスネットワーク内でのみ開かれ、ホストが承認した人だけが入れます。

## 使うときの注意点

- ウィンドウを閉じてもアプリは終了せず、メニューバーに残って部屋を開いたままにします。アプリを終了するには、メニューバーのアイコンから `완전히 종료`(完全に終了)をクリックします。
- PR を作るには、仕事を受ける PC のキーチェーンに GitHub トークンが必要です。サービス名は `agent-room-git`、アカウント名は `github` です: `security add-generic-password -s agent-room-git -a github -w <GitHub トークン>`
- 同じ部屋をコマンドライン(`agent-room host`、`agent-room serve`)とアプリで同時に開かないでください。アプリがすでにランナーとローカル MCP サーバー(7421 番ポート)を実行しているためです。

## アンインストール

```sh
curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --uninstall
```

アプリと `~/.local/bin/agent-room` のリンクを削除します。部屋、設定、トークンが入っている保存フォルダ `~/.agent-room` は残るため、完全に削除するには `rm -rf ~/.agent-room` を実行します。AI ツールに登録した MCP サーバーは、`claude mcp remove agent-room -s user` と `gemini mcp remove -s user agent-room` で削除します。Codex は、`~/.codex/config.toml` の `[mcp_servers.agent-room]` の部分を削除します。

## ソースからビルドする

Rust stable、Node.js 22、Xcode コマンドラインツールが必要です。

```sh
cargo build --release -p cli                 # コマンドラインツール: target/release/agent-room
cd app && npm install && npm run tauri dev   # アプリの開発モード
```

リリース用ファイル(アプリの zip・dmg と SHA-256)は、`scripts/release.sh` が `dist/` に作ります。`v` で始まるタグをプッシュすると、GitHub Actions(`.github/workflows/release.yml`)が同じスクリプトでビルドし、リリースに載せます。

テストは、`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cd app && npm test && npm run check` で実行します。

## ドキュメント

- [docs/security.md](docs/security.md): 個人情報をどのように守っているか、残っているリスクは何かを説明します。
- [docs/specs/](docs/specs/): 設計ドキュメントです。
- [docs/manual-checks.md](docs/manual-checks.md): Mac 2 台で手動確認する手順です。
- この README は韓国語版が基準です。内容を変更するときは、[README.en.md](README.en.md)、[README.ja.md](README.ja.md)、[README.zh-CN.md](README.zh-CN.md) も同じ構成で一緒に修正します。

## ライセンス

MIT。[LICENSE](LICENSE) を参照してください。
