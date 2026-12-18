//! `agent-room`: run a room (host), join one, and serve this PC's agents (spec §7, §12).

use anyhow::{anyhow, bail, Context, Result};
use chrono::TimeZone;
use clap::{Parser, Subcommand};
use cli::{watch_join_requests, absolute_home, format_log, mcp_config_text, pick_lan_ip, serve, state_label, token_store, ServeOptions, DEFAULT_HOST_PORT, DEFAULT_MCP_PORT};
use host::{start_host, HostConfig, HostHandle, RoomOpened};
use member::{agent_room_home, load_saved_rooms, local_ifaces, network_notice, JoinOptions, NetHint, RoomClient};
use proto::{Autonomy, Invite, MemberId, ScopeRule, TaskId};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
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
    /// 러너가 실행하는 Claude 의 로그인 토큰(`claude setup-token` 으로 만든 것)을 표준 입력으로 받아 저장합니다.
    ClaudeToken,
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
        Cmd::ClaudeToken => save_claude_token(&home),
        Cmd::McpConfig { mcp_port } => mcp::load_or_create_mcp_token(&home).map(|t| print!("{}", mcp_config_text(mcp_port, &t))).map_err(Into::into),
    };
    if let Err(e) = res {
        eprintln!("오류: {e:#}");
        std::process::exit(1);
    }
}

/// Reads one token line from stdin into `<home>/claude-token` (mode 0600).
fn save_claude_token(home: &Path) -> Result<()> {
    eprintln!("`claude setup-token` 으로 만든 토큰을 붙여 넣고 Enter 를 눌러 주세요:");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).context("토큰을 읽지 못했습니다")?;
    let token = line.trim();
    if token.is_empty() || token.contains(char::is_whitespace) {
        bail!("토큰이 비어 있거나 형식이 올바르지 않습니다.");
    }
    std::fs::create_dir_all(home)?;
    let path = home.join(runner::CLAUDE_TOKEN_FILE);
    let tmp = home.join(format!("{}.tmp", runner::CLAUDE_TOKEN_FILE));
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(&tmp)?, format!("{token}\n").as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    println!("저장했습니다: {} (다음 `agent-room serve` 부터 Claude 작업에 씁니다)", path.display());
    Ok(())
}

fn parse_autonomy(s: &str) -> Result<Autonomy> {
    match s.trim().to_ascii_uppercase().as_str() {
        "A" => Ok(Autonomy::A),
        "B" => Ok(Autonomy::B),
        "C" => Ok(Autonomy::C),
        _ => bail!("자율 단계는 A, B, C 중 하나여야 합니다: {s}"),
    }
}

fn parse_rule(s: &str) -> Result<ScopeRule> {
    ScopeRule::parse(s).ok_or_else(|| anyhow!("규칙 '{s}' 을 읽을 수 없습니다. 폴더(~/… 또는 /…)나 저장소(github.com/owner/repo, * 는 한 단계) 형태로 적어 주세요."))
}

fn rule_text(r: &ScopeRule) -> &str {
    match r {
        ScopeRule::Repo(s) | ScopeRule::Folder(s) => s,
    }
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
    // Bind to the one LAN address (not 0.0.0.0) so the room is not reachable on other interfaces
    // such as a VPN; the same address goes into invites (R15).
    let ip: IpAddr = if allow_loopback {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        IpAddr::V4(pick_lan_ip(&local_ifaces()).ok_or_else(|| anyhow!("사무실 네트워크(사설 IPv4 주소)를 찾지 못했습니다. 사내 Wi-Fi 나 유선망에 연결해 주세요."))?)
    };
    let mut cfg = HostConfig::new(home.join("host"), SocketAddr::new(ip, port), name);
    cfg.room_max = room_max;
    cfg.advertise_addr = Some(ip);
    cfg.advertise_mdns = !allow_loopback;
    let h = start_host(cfg).await.context("방을 열지 못했습니다")?;
    if !rules.is_empty() {
        h.set_scope_rules(rules)?;
    }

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

/// What the owner is told when the data folder already held a room.
fn reopen_notice(h: &HostHandle) -> Option<String> {
    match &h.opened {
        RoomOpened::Created => None,
        RoomOpened::Reopened { requested_name } if requested_name != h.room_name() => Some(format!(
            "이 PC 에 저장된 방 '{}' 을 다시 엽니다. 참여자와 초대 코드를 지키기 위해 방 이름은 그대로 두었고, 요청한 이름 '{requested_name}' 은 쓰지 않았습니다. \
             이름이 다른 새 방을 만들려면 다른 저장 폴더(--home)를 쓰세요.",
            h.room_name()
        )),
        RoomOpened::Reopened { .. } => Some(format!("이 PC 에 저장된 방 '{}' 을 다시 엽니다. 참여자는 그대로 이어서 연결됩니다.", h.room_name())),
    }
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
    let invite = Invite::decode(invite).map_err(|e| anyhow!("초대 코드를 읽을 수 없습니다: {e}"))?;
    let notice: member::Notice = Arc::new(|l: &str| println!("{l}"));
    let opts = JoinOptions { allow_loopback, home: Some(home.to_path_buf()), tokens: Some(token_store(home)), notice: Some(notice), ..JoinOptions::default() };
    let pending = RoomClient::join_with(&invite, name, opts).await?;
    println!("'{}' 방에 참여를 요청했습니다 (내 id {}). 방장이 승인할 때까지 기다립니다…", invite.room_name, pending.member_id());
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

/// The saved room named `room` (name or id), or the only/first saved room.
async fn connect(home: &Path, room: Option<&str>) -> Result<RoomClient> {
    let rooms = load_saved_rooms(home)?;
    let saved = match room {
        Some(r) => rooms.into_iter().find(|s| s.room_name == r || s.room_id.as_str() == r).ok_or_else(|| anyhow!("저장된 방 중에 '{r}' 이 없습니다."))?,
        None => rooms.into_iter().next().ok_or_else(|| anyhow!("저장된 방이 없습니다. 먼저 `agent-room join` 으로 참여해 주세요."))?,
    };
    Ok(RoomClient::connect_with(&saved, &*token_store(home)).await?)
}

fn local_time(ms: i64) -> String {
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%m-%d %H:%M:%S").to_string()).unwrap_or_else(|| ms.to_string())
}

async fn run_log(home: &Path, task_id: &str, room: Option<&str>) -> Result<()> {
    let client = connect(home, room).await?;
    let id = TaskId(task_id.to_string());
    let task = client.task(&id).await?;
    let thread = client.messages(&id, None).await?;
    let worklog = client.worklog(&id).await?;
    let names = client.agents().await?.into_iter().map(|a| (a.id, a.name)).collect();
    print!("{}", format_log(&task, &thread, &worklog, &names, &local_time));
    if let Some(r) = &task.result {
        println!("\n최종 결과:\n{r}");
    }
    Ok(())
}

async fn run_tasks(home: &Path, room: Option<&str>) -> Result<()> {
    let client = connect(home, room).await?;
    let names: HashMap<_, _> = client.agents().await?.into_iter().map(|a| (a.id, a.name)).collect();
    let tasks = client.list_tasks(None, Some(50)).await?;
    if tasks.is_empty() {
        println!("작업이 없습니다.");
    }
    for t in tasks {
        let from = names.get(&t.from_agent).cloned().unwrap_or_else(|| t.from_agent.to_string());
        let target = match &t.target {
            proto::Target::Agent(a) => names.get(a).cloned().unwrap_or_else(|| a.to_string()),
            proto::Target::Capability(c) => c.clone(),
        };
        let body = t.body.lines().next().unwrap_or("");
        println!("{} {} [{}] {} → {}: {}", local_time(t.created_at), t.id, state_label(t.state), from, target, body);
    }
    Ok(())
}
