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
    pub fn start(room_name: &str, addr: SocketAddr) -> Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let host_name = format!("agent-room-{}.local.", addr.port());
        let txt = [("room", room_name)];
        let info = if addr.ip().is_unspecified() {
            ServiceInfo::new(SERVICE_TYPE, room_name, &host_name, "", addr.port(), &txt[..])?.enable_addr_auto()
        } else {
            ServiceInfo::new(SERVICE_TYPE, room_name, &host_name, addr.ip(), addr.port(), &txt[..])?
        };
        daemon.register(info)?;
        Ok(Self { daemon })
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}
