//! Advertises the room on the LAN so members can find it without typing an address.

use anyhow::Result;
use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::net::SocketAddr;

/// Service type members browse for.
pub const SERVICE_TYPE: &str = "_agentroom._tcp.local.";

/// A live advertisement; dropping it withdraws the service.
pub struct Advertiser {
    daemon: ServiceDaemon,
}

impl Advertiser {
    /// Registers `_agentroom._tcp.local.` with TXT `room=<name>` on `addr`'s port. When the host
    /// is bound to an unspecified address (`0.0.0.0`), it is announced on every LAN interface.
    pub fn start(room_name: &str, room_id: &str, addr: SocketAddr) -> Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let (instance, host_name) = names(room_name, room_id);
        let txt = [("room", room_name)];
        let info = if addr.ip().is_unspecified() {
            ServiceInfo::new(SERVICE_TYPE, &instance, &host_name, "", addr.port(), &txt[..])?.enable_addr_auto()
        } else {
            ServiceInfo::new(SERVICE_TYPE, &instance, &host_name, addr.ip(), addr.port(), &txt[..])?
        };
        daemon.register(info)?;
        Ok(Self { daemon })
    }
}

/// Instance and host names unique per room: two hosts on one LAN (even on the same port) must
/// not share an mDNS hostname, or their address records would collide. The tail of a ULID is
/// the random part, so it differs between rooms.
fn names(room_name: &str, room_id: &str) -> (String, String) {
    let tail: String = room_id.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
    let tail = tail.to_ascii_lowercase();
    (format!("{room_name}-{tail}"), format!("agent-room-{tail}.local."))
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_rooms_get_different_names() {
        let a = names("개발팀", &proto::RoomId::new().0);
        let b = names("개발팀", &proto::RoomId::new().0);
        assert_ne!(a.0, b.0);
        assert_ne!(a.1, b.1);
        assert!(a.1.starts_with("agent-room-") && a.1.ends_with(".local."));
    }
}
