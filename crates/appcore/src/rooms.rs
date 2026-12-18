//! The room list, rooms found on the network and the room screen (spec addendum §3, §5).

use crate::hosted::autonomy_text;
use crate::{AgentDto, App, AppError, CapabilityDto, DiscoveredRoomDto, MemberDto, PendingDto, RoomDetail, RoomSummary};
use member::{load_saved_rooms, RoomClient, SavedRoom};
use proto::{AgentId, AgentInfo, AgentStatus, MemberId, RoomId};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const NOT_JOINED: &str = "이 PC 가 참여한 방이 아닙니다.";
/// How long the room list waits for one room before showing it offline.
const SUMMARY_WAIT: Duration = Duration::from_secs(3);
/// How long `discover_rooms` listens for mDNS answers.
const DISCOVER_FOR: Duration = Duration::from_secs(3);

pub(crate) fn agent_dto(a: &AgentInfo) -> AgentDto {
    AgentDto {
        id: a.id.to_string(),
        name: a.name.clone(),
        member_name: a.member_name.clone(),
        runtime: a.runtime.clone(),
        status: match a.status {
            AgentStatus::Online => "online",
            AgentStatus::Busy => "busy",
            AgentStatus::Offline => "offline",
        }
        .into(),
        capabilities: a.capabilities.iter().map(|c| CapabilityDto { name: c.name.clone(), kind: c.kind.clone(), repo: c.repo.clone() }).collect(),
    }
}

/// Agent id → name, for showing senders and targets.
pub(crate) fn names(agents: &[AgentInfo]) -> HashMap<AgentId, String> {
    agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect()
}

/// The ids of the agents `member` registered.
pub(crate) fn mine(agents: &[AgentInfo], member: &MemberId) -> HashSet<AgentId> {
    agents.iter().filter(|a| &a.member_id == member).map(|a| a.id.clone()).collect()
}

/// Members as seen from the agent list (a member without agents is not visible to non-owners).
fn members_from_agents(agents: &[AgentInfo]) -> Vec<MemberDto> {
    let mut out: Vec<MemberDto> = Vec::new();
    for a in agents {
        let online = a.status != AgentStatus::Offline;
        match out.iter_mut().find(|m| m.id == a.member_id.as_str()) {
            Some(m) => m.online |= online,
            None => out.push(MemberDto { id: a.member_id.to_string(), name: a.member_name.clone(), status: "approved".into(), online }),
        }
    }
    out
}

/// Saved rooms, one entry per room (the first membership wins).
pub(crate) fn saved_rooms(app: &App) -> Vec<SavedRoom> {
    let mut seen = HashSet::new();
    load_saved_rooms(&app.home).unwrap_or_default().into_iter().filter(|r| seen.insert(r.room_id.clone())).collect()
}

impl App {
    /// This PC's member connection to `room`, opened on first use and kept.
    pub async fn client(&self, room: &RoomId) -> Result<RoomClient, AppError> {
        if let Some(c) = self.clients.lock().unwrap().get(room) {
            return Ok(c.clone());
        }
        let saved = saved_rooms(self).into_iter().find(|s| &s.room_id == room).ok_or_else(|| AppError::msg(NOT_JOINED))?;
        let c = RoomClient::connect_with(&saved, &*self.tokens).await?;
        self.clients.lock().unwrap().insert(room.clone(), c.clone());
        Ok(c)
    }

    /// Drops the kept connection to `room` (after leaving it).
    pub fn forget_client(&self, room: &RoomId) {
        self.clients.lock().unwrap().remove(room);
    }

    /// Joined rooms, plus rooms this PC hosts without having joined them.
    pub async fn list_rooms(&self) -> Vec<RoomSummary> {
        let saved = saved_rooms(self);
        let mut out = futures_util::future::join_all(saved.iter().map(|s| self.summary(&s.room_id, &s.room_name))).await;
        for id in self.hosted.room_ids() {
            if !saved.iter().any(|s| s.room_id == id) {
                out.push(self.summary(&id, "").await);
            }
        }
        out
    }

    pub(crate) async fn summary(&self, room: &RoomId, saved_name: &str) -> RoomSummary {
        let hosted = self.hosted.with(room, |h| {
            let members = h.members().unwrap_or_default();
            let count = |s: &str| members.iter().filter(|m| m.status == s).count() as u32;
            (h.room_name().to_string(), count("approved"), count("pending"))
        });
        if let Ok((name, member_count, pending_count)) = hosted {
            return RoomSummary { room_id: room.to_string(), name, is_host: true, connected: "online".into(), member_count, pending_count };
        }
        let agents = tokio::time::timeout(SUMMARY_WAIT, async { self.client(room).await?.agents().await.map_err(AppError::from) }).await;
        let (connected, member_count) = match agents {
            Ok(Ok(a)) => ("online", members_from_agents(&a).len() as u32),
            _ => ("offline", 0),
        };
        RoomSummary { room_id: room.to_string(), name: saved_name.to_string(), is_host: false, connected: connected.into(), member_count, pending_count: 0 }
    }

    /// Rooms announced on the local network that this PC has not joined.
    pub async fn discover_rooms(&self) -> Vec<DiscoveredRoomDto> {
        let saved = saved_rooms(self);
        member::discover(DISCOVER_FOR)
            .await
            .into_iter()
            .filter(|d| !saved.iter().any(|s| s.addr == d.addr && s.port == d.port))
            .map(|d| DiscoveredRoomDto { name: d.name, addr: d.addr.to_string(), port: d.port })
            .collect()
    }

    /// The room screen. Members come from the host when this PC runs the room, otherwise from the
    /// agent list.
    pub async fn room_detail(&self, room: &RoomId) -> Result<RoomDetail, AppError> {
        let summary_name = saved_rooms(self).into_iter().find(|s| &s.room_id == room).map(|s| s.room_name).unwrap_or_default();
        let summary = self.summary(room, &summary_name).await;
        if self.hosted.is_host(room) {
            let (room_max, scope_rules, members, pending) = self.hosted.with(room, |h| -> Result<_, AppError> {
                let scope: Vec<String> = h.scope_rules()?.iter().map(|r| cli::rule_text(r).to_string()).collect();
                let members = h.members()?.into_iter().map(|m| MemberDto { id: m.id.to_string(), name: m.name, status: m.status, online: m.online }).collect();
                let pending = h.pending_members()?.into_iter().map(|(id, name)| PendingDto { member_id: id.to_string(), name }).collect();
                Ok((autonomy_text(h.room_max()).to_string(), scope, members, pending))
            })??;
            let agents = match self.client(room).await {
                Ok(c) => c.agents().await.map(|a| a.iter().map(agent_dto).collect()).unwrap_or_default(),
                Err(_) => vec![],
            };
            return Ok(RoomDetail { summary, room_max, scope_rules, members, agents, pending });
        }
        let client = self.client(room).await?;
        let info = client.room().await?;
        let agents = client.agents().await?;
        Ok(RoomDetail {
            summary,
            room_max: autonomy_text(info.room_max).to_string(),
            scope_rules: info.scope_rules.iter().map(|r| cli::rule_text(r).to_string()).collect(),
            members: members_from_agents(&agents),
            agents: agents.iter().map(agent_dto).collect(),
            pending: vec![],
        })
    }
}
