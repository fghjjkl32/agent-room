//! Finds rooms advertised on the LAN (`_agentroom._tcp.local.`, TXT `room=<name>`).

use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// mDNS service type hosts advertise.
pub const SERVICE_TYPE: &str = "_agentroom._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredRoom {
    pub name: String,
    pub addr: IpAddr,
    pub port: u16,
}

/// Browses for `timeout` and returns every distinct room seen. Empty when mDNS is unavailable.
pub async fn discover(timeout: Duration) -> Vec<DiscoveredRoom> {
    tokio::task::spawn_blocking(move || browse(timeout)).await.unwrap_or_default()
}

fn browse(timeout: Duration) -> Vec<DiscoveredRoom> {
    let Ok(daemon) = ServiceDaemon::new() else { return vec![] };
    let Ok(rx) = daemon.browse(SERVICE_TYPE) else { return vec![] };
    let deadline = Instant::now() + timeout;
    let mut found: Vec<DiscoveredRoom> = vec![];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ServiceEvent::ServiceResolved(svc)) => {
                let name = svc.get_property_val_str("room").map(str::to_string).unwrap_or_else(|| svc.get_fullname().to_string());
                // Prefer IPv4: invites carry the address the host binds, and the subnet check is IPv4.
                let mut addrs: Vec<IpAddr> = svc.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                addrs.sort_by_key(|a| (a.is_ipv6(), *a));
                for addr in addrs {
                    let room = DiscoveredRoom { name: name.clone(), addr, port: svc.get_port() };
                    if !found.contains(&room) {
                        found.push(room);
                    }
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    found
}
