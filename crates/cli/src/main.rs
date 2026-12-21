//! `agent-room`: run a room (host), join one, and serve this PC's agents (spec §7, §12).

use anyhow::{Context, Result};
use chrono::TimeZone;
use clap::{Parser, Subcommand};
use cli::{
    absolute_home, connect_saved, host_bind_ip, join_room, mcp_config_text, parse_autonomy, parse_rule, reopen_notice, rule_text, serve, start_room, task_log_text,
    tasks_text, token_store, watch_join_requests, ServeOptions, DEFAULT_HOST_PORT, DEFAULT_MCP_PORT,
};
use host::HostHandle;
use member::{agent_room_home, local_ifaces, network_notice, NetHint};
use proto::{MemberId, TaskId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncBufReadExt;

#[derive(Parser)]
#[command(name = "agent-room", version, about = "같은 사무실 PC 의 AI 에이전트끼리 일을 주고받습니다.")]
struct Cli {
    /// 저장 폴더 (기본: AGENT_ROOM_HOME 또는 ~/.agent-room)
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 방을 만들고 엽니다 (방장 PC). 표준 입력으로 approve / invite / allow / disallow / scope 명령을 받습니다.
    Host {
        #[arg(long)]
        name: String,
        #[arg(long, default_value_t = DEFAULT_HOST_PORT)]
        port: u16,
        /// 방에서 허용할 최대 자율 단계 (A: PR, B: 머지, C: 배포). v1 은 A 만 실행합니다.
        #[arg(long, default_value = "A")]
        max_autonomy: String,
        /// 방 작업 범위 규칙 (여러 번 가능): 저장소 패턴(github.com/owner/*) 또는 폴더(~/dev/web)
        #[arg(long = "allow")]
        allow: Vec<String>,
        /// 시험용: 127.0.0.1 에서 열고 같은 네트워크 검사를 건너뜁니다.
        #[arg(long)]
        allow_loopback: bool,
    },
    /// 저장된 방에 연결해 이 PC 의 에이전트로 일을 받고, 로컬 MCP 를 엽니다.
    Serve {
        #[arg(long, default_value_t = DEFAULT_MCP_PORT)]
        mcp_port: u16,
    },
    /// 초대 코드로 방에 참여합니다.
    Join {
        invite: String,
        #[arg(long = "as")]
        name: String,
        /// 시험용: 같은 네트워크 검사를 건너뜁니다.
        #[arg(long)]
        allow_loopback: bool,
    },
    /// 작업의 대화와 작업 기록을 시간 순서로 보여 줍니다.
    Log {
        task_id: String,
        #[arg(long)]
        room: Option<String>,
    },
    /// 방의 최근 작업 목록을 보여 줍니다.
    Tasks {
        #[arg(long)]
        room: Option<String>,
    },
    /// 러너가 실행하는 Claude 의 로그인 토큰(`claude setup-token` 으로 만든 것)을 표준 입력이나 클립보드에서 받아 저장합니다.
    ClaudeToken {
        /// 표준 입력 대신 클립보드(복사해 둔 글)에서 토큰을 찾습니다.
        #[arg(long)]
        from_clipboard: bool,
    },
    /// `claude setup-token` 을 실행해 브라우저로 로그인하고, 나온 토큰을 바로 저장합니다.
    ClaudeLogin {
        /// 터미널이 없어도(Claude Code 안에서도) 새 터미널 창을 열지 않고 여기서 실행합니다.
        #[arg(long)]
        here: bool,
    },
    /// 처음 설정: Claude Code 에 로컬 MCP 를 등록하고, Claude 실행 토큰이 없으면 로그인 창을 엽니다.
    Setup {
        #[arg(long, default_value_t = DEFAULT_MCP_PORT)]
        mcp_port: u16,
        /// MCP 만 등록하고 로그인은 건너뜁니다.
        #[arg(long)]
        no_login: bool,
    },
    /// 설정 상태(Claude 실행 토큰, Claude Code MCP 등록)를 보여 줍니다.
    Status {
        #[arg(long, default_value_t = DEFAULT_MCP_PORT)]
        mcp_port: u16,
    },
    /// Claude Code / Codex 에 로컬 MCP 를 연결하는 방법을 보여 줍니다.
    McpConfig {
        #[arg(long, default_value_t = DEFAULT_MCP_PORT)]
        mcp_port: u16,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let home = match absolute_home(&agent_room_home(cli.home.as_deref())) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("오류: 저장 폴더 경로를 확인하지 못했습니다: {e}");
            std::process::exit(1);
        }
    };
    let res = match cli.cmd {
        Cmd::Host { name, port, max_autonomy, allow, allow_loopback } => run_host(&home, name, port, &max_autonomy, &allow, allow_loopback).await,
        Cmd::Serve { mcp_port } => run_serve(&home, mcp_port).await,
        Cmd::Join { invite, name, allow_loopback } => run_join(&home, &invite, &name, allow_loopback).await,
        Cmd::Log { task_id, room } => run_log(&home, &task_id, room.as_deref()).await,
        Cmd::Tasks { room } => run_tasks(&home, room.as_deref()).await,
        Cmd::ClaudeToken { from_clipboard } => read_claude_token(&home, from_clipboard),
        Cmd::ClaudeLogin { here } => run_claude_login(&home, here),
        Cmd::Setup { mcp_port, no_login } => run_setup(&home, mcp_port, no_login),
        Cmd::Status { mcp_port } => cli::setup::setup_state(&home, &cli::user_home(), mcp_port).map(|s| print!("{}", cli::setup::setup_state_text(&s))),
        Cmd::McpConfig { mcp_port } => mcp::load_or_create_mcp_token(&home).map(|t| print!("{}", mcp_config_text(mcp_port, &t))).map_err(Into::into),
    };
    if let Err(e) = res {
        eprintln!("오류: {e:#}");
        std::process::exit(1);
    }
}

/// Saves the Claude run token from the clipboard, a pipe (any text containing the token, such as
/// `claude setup-token` output) or one typed line. The token is never printed.
fn read_claude_token(home: &Path, from_clipboard: bool) -> Result<()> {
    use std::io::{IsTerminal, Read};
    let text = if from_clipboard {
        let out = std::process::Command::new("/usr/bin/pbpaste").stdin(std::process::Stdio::null()).output().context("클립보드를 읽지 못했습니다")?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else if std::io::stdin().is_terminal() {
        eprintln!("`claude setup-token` 으로 만든 토큰을 붙여 넣고 Enter 를 눌러 주세요:");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).context("토큰을 읽지 못했습니다")?;
        line
    } else {
        let mut all = String::new();
        std::io::stdin().read_to_string(&mut all).context("토큰을 읽지 못했습니다")?;
        all
    };
    let Some(token) = cli::setup::parse_pasted_token(&text) else {
        anyhow::bail!(if from_clipboard { "클립보드에서 토큰을 찾지 못했습니다. `claude setup-token` 이 보여 준 토큰(sk-ant- 로 시작)을 복사한 뒤 다시 실행해 주세요." } else { "토큰을 찾지 못했습니다. `claude setup-token` 이 보여 준 토큰(sk-ant- 로 시작)을 붙여 넣어 주세요." });
    };
    let path = cli::save_claude_token(home, &token)?;
    println!("Claude 실행 토큰을 저장했습니다: {} (토큰 값은 보여 주지 않습니다)", path.display());
    Ok(())
}

/// The `claude` command, or a Korean error.
fn find_claude() -> Result<PathBuf> {
    runner::resolve_ai_command("claude").context("claude 명령을 찾지 못했습니다. Claude Code 를 먼저 설치해 주세요 (https://claude.com/claude-code)")
}

/// `claude-login`: here when this is a terminal (or `--here`), else in a new Terminal window.
fn run_claude_login(home: &Path, here: bool) -> Result<()> {
    use std::io::IsTerminal;
    if !here && !std::io::stdin().is_terminal() {
        let me = std::env::current_exe().context("agent-room 의 위치를 찾지 못했습니다")?;
        cli::setup::open_login_terminal(&me, home)?;
        println!("새 터미널 창을 열었습니다. 그 창과 브라우저에서 Claude 로그인을 끝내면 토큰이 자동으로 저장됩니다. 확인은 `agent-room status` 로 할 수 있습니다.");
        return Ok(());
    }
    let claude = find_claude()?;
    println!("브라우저에서 Claude 로그인을 진행합니다. 로그인이 끝나면 토큰을 자동으로 저장합니다.");
    let path = cli::setup::claude_login(&claude, home)?;
    println!("Claude 실행 토큰을 저장했습니다: {} (토큰 값은 보여 주지 않습니다)", path.display());
    Ok(())
}

/// `setup`: registers the MCP in Claude Code, then logs in for the run token when it is missing.
fn run_setup(home: &Path, mcp_port: u16, no_login: bool) -> Result<()> {
    use cli::setup::{claude_config_path, claude_mcp_registration, mcp_url, register_claude_mcp, McpRegistration};
    let claude = find_claude()?;
    let token = mcp::load_or_create_mcp_token(home).context("로컬 MCP 토큰을 만들지 못했습니다")?;
    let url = mcp_url(mcp_port);
    if claude_mcp_registration(&claude_config_path(&cli::user_home()), &url, &token) == McpRegistration::Registered {
        println!("1. Claude Code MCP: 이미 등록되어 있습니다 ({url}).");
    } else {
        register_claude_mcp(&claude, &url, &token)?;
        println!("1. Claude Code MCP: 등록했습니다 ({url}, 모든 폴더). 열려 있는 Claude Code 는 다시 시작해야 agent-room 도구가 보입니다.");
    }
    if cli::claude_token_saved(home) {
        println!("2. Claude 실행 토큰: 이미 저장되어 있습니다.");
    } else if no_login {
        println!("2. Claude 실행 토큰: 아직 없습니다. `agent-room claude-login` 으로 만들 수 있습니다.");
    } else {
        print!("2. ");
        run_claude_login(home, false)?;
    }
    Ok(())
}

fn print_scope(h: &HostHandle) -> Result<()> {
    let rules = h.scope_rules()?;
    if rules.is_empty() {
        println!("방 작업 범위: 제한 없음 (모든 저장소와 폴더 허용)");
    } else {
        println!("방 작업 범위:");
        for r in &rules {
            println!("  - {}", rule_text(r));
        }
    }
    Ok(())
}

async fn run_host(home: &Path, name: String, port: u16, max_autonomy: &str, allow: &[String], allow_loopback: bool) -> Result<()> {
    let room_max = parse_autonomy(max_autonomy)?;
    let rules = allow.iter().map(|s| parse_rule(s)).collect::<Result<Vec<_>>>()?;
    let ip = host_bind_ip(allow_loopback, &local_ifaces())?;
    let h = start_room(home.join("host"), ip, port, name, room_max, rules, !allow_loopback).await?;

    println!("{}", network_notice(NetHint::Create));
    if let Some(line) = reopen_notice(&h) {
        println!("{line}");
    }
    println!("방을 열었습니다: '{}' {}:{} (최대 자율 단계 {:?})", h.room_name(), ip, h.addr.port(), h.room_max());
    print_scope(&h)?;
    println!("초대 코드 (한 번만 쓸 수 있습니다):\n{}", h.create_invite().encode());
    println!("명령: approve <이름|id> · reject <이름|id> · invite · allow <규칙> · disallow <규칙> · scope · resume <작업 id> · quit");

    // Join requests seen so far: name or id → member id.
    let pending: Arc<Mutex<HashMap<String, MemberId>>> = Arc::default();
    let events = h.subscribe();
    let p = pending.clone();
    // Join requests already waiting (from before this start) are shown too.
    if let Ok(list) = h.pending_members() {
        for (member_id, name) in list {
            note_pending(&pending, member_id, name);
        }
    }
    let catch_up = h.pending_lister();
    tokio::spawn(watch_join_requests(events, catch_up, move |member_id, name| note_pending(&p, member_id, name)));

    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    loop {
        let line = tokio::select! {
            l = lines.next_line() => match l? { Some(l) => l, None => break },
            _ = tokio::signal::ctrl_c() => break,
        };
        let (cmd, arg) = line.trim().split_once(' ').map(|(c, a)| (c, a.trim())).unwrap_or((line.trim(), ""));
        if let Err(e) = host_command(&h, &pending, cmd, arg) {
            println!("{e:#}");
        }
        if matches!(cmd, "quit" | "exit") {
            break;
        }
    }
    println!("방을 닫습니다.");
    h.shutdown().await;
    Ok(())
}

/// Shows a join request once and remembers it for `approve` / `reject`.
fn note_pending(pending: &Mutex<HashMap<String, MemberId>>, member_id: MemberId, name: String) {
    let mut p = pending.lock().unwrap();
    if p.contains_key(member_id.as_str()) {
        return;
    }
    println!("참여 요청: {name} (id {member_id}). 승인하려면 `approve {name}` 을 입력하세요.");
    p.insert(name, member_id.clone());
    p.insert(member_id.to_string(), member_id);
}

fn host_command(h: &HostHandle, pending: &Mutex<HashMap<String, MemberId>>, cmd: &str, arg: &str) -> Result<()> {
    let member = |arg: &str| pending.lock().unwrap().get(arg).cloned().unwrap_or_else(|| MemberId(arg.to_string()));
    match cmd {
        "" | "quit" | "exit" => {}
        "approve" if !arg.is_empty() => {
            h.approve(&member(arg)).context("승인하지 못했습니다")?;
            println!("{arg} 의 참여를 승인했습니다.");
        }
        "reject" if !arg.is_empty() => {
            h.reject(&member(arg)).context("거절하지 못했습니다")?;
            println!("{arg} 의 참여를 거절했습니다.");
        }
        "invite" => println!("새 초대 코드:\n{}", h.create_invite().encode()),
        "allow" if !arg.is_empty() => {
            let rule = parse_rule(arg)?;
            let mut rules = h.scope_rules()?;
            if !rules.contains(&rule) {
                rules.push(rule);
                h.set_scope_rules(rules)?;
            }
            print_scope(h)?;
        }
        "disallow" if !arg.is_empty() => {
            let mut rules = h.scope_rules()?;
            let before = rules.len();
            rules.retain(|r| rule_text(r) != arg);
            if rules.len() == before {
                println!("'{arg}' 규칙이 없습니다.");
            } else {
                h.set_scope_rules(rules)?;
            }
            print_scope(h)?;
        }
        "scope" => print_scope(h)?,
        "resume" if !arg.is_empty() => {
            h.resume_thread(&TaskId(arg.to_string())).context("이어 가지 못했습니다")?;
            println!("작업 {arg} 의 대화를 이어 갑니다.");
        }
        _ => println!("알 수 없는 명령입니다. approve <이름|id> · reject <이름|id> · invite · allow <규칙> · disallow <규칙> · scope · resume <작업 id> · quit"),
    }
    Ok(())
}

async fn run_join(home: &Path, invite: &str, name: &str, allow_loopback: bool) -> Result<()> {
    println!("{}", network_notice(NetHint::Join));
    let notice: member::Notice = Arc::new(|l: &str| println!("{l}"));
    let pending = join_room(home, invite, name, allow_loopback, token_store(home), Some(notice)).await?;
    println!("'{}' 방에 참여를 요청했습니다 (내 id {}). 방장이 승인할 때까지 기다립니다…", pending.room_name(), pending.member_id());
    let client = pending.wait_approved().await?;
    println!("참여했습니다: {}. 이제 `agent-room serve` 를 실행하세요.", client.saved_room().room_name);
    Ok(())
}

async fn run_serve(home: &Path, mcp_port: u16) -> Result<()> {
    let mut opts = ServeOptions::new(home.to_path_buf(), token_store(home), Arc::new(runner::KeychainCreds));
    opts.mcp_port = mcp_port;
    let handle = serve(opts).await?;
    println!("실행 중입니다. 끝내려면 Ctrl-C 를 누르세요. 연결 방법은 `agent-room mcp-config` 로 볼 수 있습니다.");
    tokio::signal::ctrl_c().await?;
    handle.shutdown().await;
    Ok(())
}

fn local_time(ms: i64) -> String {
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%m-%d %H:%M:%S").to_string()).unwrap_or_else(|| ms.to_string())
}

async fn run_log(home: &Path, task_id: &str, room: Option<&str>) -> Result<()> {
    let client = connect_saved(home, room, &*token_store(home)).await?;
    print!("{}", task_log_text(&client, &TaskId(task_id.to_string()), &local_time).await?);
    Ok(())
}

async fn run_tasks(home: &Path, room: Option<&str>) -> Result<()> {
    let client = connect_saved(home, room, &*token_store(home)).await?;
    print!("{}", tasks_text(&client, &local_time).await?);
    Ok(())
}
