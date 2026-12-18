//! Opening a room on this PC (`agent-room host`, and the desktop app): parsing the owner's
//! settings, choosing the bind address and starting the host.

use anyhow::{anyhow, bail, Context, Result};
use host::{start_host, HostConfig, HostHandle, RoomOpened};
use member::IfaceAddr;
use proto::{Autonomy, ScopeRule};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use crate::pick_lan_ip;

/// `A`, `B` or `C` (any case, surrounding spaces ignored).
pub fn parse_autonomy(s: &str) -> Result<Autonomy> {
    match s.trim().to_ascii_uppercase().as_str() {
        "A" => Ok(Autonomy::A),
        "B" => Ok(Autonomy::B),
        "C" => Ok(Autonomy::C),
        _ => bail!("자율 단계는 A, B, C 중 하나여야 합니다: {s}"),
    }
}

/// A room work-scope rule as the owner types it.
pub fn parse_rule(s: &str) -> Result<ScopeRule> {
    ScopeRule::parse(s).ok_or_else(|| anyhow!("규칙 '{s}' 을 읽을 수 없습니다. 폴더(~/… 또는 /…)나 저장소(github.com/owner/repo, * 는 한 단계) 형태로 적어 주세요."))
}

/// The rule as written.
pub fn rule_text(r: &ScopeRule) -> &str {
    match r {
        ScopeRule::Repo(s) | ScopeRule::Folder(s) => s,
    }
}

/// What the owner is told when the data folder already held a room.
pub fn reopen_notice(h: &HostHandle) -> Option<String> {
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

/// The address the host binds to and puts in invites: `127.0.0.1` when testing on loopback,
/// otherwise the one LAN address (not `0.0.0.0`) so the room is not reachable on other
/// interfaces such as a VPN (R15).
pub fn host_bind_ip(allow_loopback: bool, ifaces: &[IfaceAddr]) -> Result<IpAddr> {
    if allow_loopback {
        return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    Ok(IpAddr::V4(pick_lan_ip(ifaces).ok_or_else(|| anyhow!("사무실 네트워크(사설 IPv4 주소)를 찾지 못했습니다. 사내 Wi-Fi 나 유선망에 연결해 주세요."))?))
}

/// Starts (or reopens) the room stored in `data_dir` on `ip:port`, advertising `ip` in invites
/// and, when `mdns`, on the local network. Non-empty `rules` replace the room's work scope.
pub async fn start_room(data_dir: PathBuf, ip: IpAddr, port: u16, name: String, room_max: Autonomy, rules: Vec<ScopeRule>, mdns: bool) -> Result<HostHandle> {
    let mut cfg = HostConfig::new(data_dir, SocketAddr::new(ip, port), name);
    cfg.room_max = room_max;
    cfg.advertise_addr = Some(ip);
    cfg.advertise_mdns = mdns;
    let h = start_host(cfg).await.context("방을 열지 못했습니다")?;
    if !rules.is_empty() {
        h.set_scope_rules(rules)?;
    }
    Ok(h)
}
