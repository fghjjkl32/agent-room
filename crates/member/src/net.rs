//! Network checks and the fixed Korean guidance copy about the office network.

use std::net::{IpAddr, Ipv4Addr};

/// One IPv4 interface address with its prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IfaceAddr {
    pub ip: Ipv4Addr,
    pub prefix: u8,
}

impl IfaceAddr {
    pub fn new(ip: Ipv4Addr, prefix: u8) -> Self {
        Self { ip, prefix }
    }
}

/// True if any non-loopback IPv4 interface shares `host`'s network under its own prefix length.
/// Pure over the slice; use [`local_ifaces`] to list the real interfaces.
pub fn same_subnet(local_ifaces: &[IfaceAddr], host: IpAddr) -> bool {
    let IpAddr::V4(host) = host else { return false };
    local_ifaces.iter().any(|i| {
        if i.ip.is_loopback() || i.ip.is_unspecified() || i.prefix == 0 || i.prefix > 32 {
            return false;
        }
        let mask = u32::MAX << (32 - u32::from(i.prefix));
        u32::from(i.ip) & mask == u32::from(host) & mask
    })
}

/// IPv4 addresses of this machine's interfaces (loopback included; `same_subnet` ignores it).
pub fn local_ifaces() -> Vec<IfaceAddr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(IfaceAddr::new(v4.ip, v4.prefixlen)),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetHint {
    Create,
    Join,
    ConnectFailed,
}

/// Fixed user-facing guidance (spec §7); the wording is part of the product.
pub fn network_notice(h: NetHint) -> &'static str {
    match h {
        NetHint::Create => "같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi 나 VPN 에 연결된 사람은 참여할 수 없습니다.",
        NetHint::Join => "방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.",
        NetHint::ConnectFailed => "방장 PC 에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi 나 VPN 에 연결되어 있지 않은지 확인해 주세요. 방장 PC 가 켜져 있는지도 확인해 주세요.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(ip: &str, prefix: u8) -> IfaceAddr {
        IfaceAddr::new(ip.parse().unwrap(), prefix)
    }

    #[test]
    fn same_subnet_true_with_extra_docker_iface() {
        let ifaces = [iface("172.17.0.1", 16), iface("192.168.0.23", 24)];
        assert!(same_subnet(&ifaces, "192.168.0.5".parse().unwrap()));
    }

    #[test]
    fn same_subnet_false_on_other_net() {
        assert!(!same_subnet(&[iface("10.0.5.2", 24)], "192.168.0.5".parse().unwrap()));
    }

    #[test]
    fn network_notice_copy_is_exact() {
        assert_eq!(
            network_notice(NetHint::Create),
            "같은 사무실 네트워크(같은 사내 Wi-Fi 또는 유선망)에 있는 사람만 참여할 수 있습니다. 게스트 Wi-Fi 나 VPN 에 연결된 사람은 참여할 수 없습니다."
        );
        assert_eq!(network_notice(NetHint::Join), "방장과 같은 사무실 네트워크에 연결되어 있어야 참여할 수 있습니다.");
        assert_eq!(
            network_notice(NetHint::ConnectFailed),
            "방장 PC 에 연결하지 못했습니다. 방장과 같은 사무실 네트워크에 있는지, 게스트 Wi-Fi 나 VPN 에 연결되어 있지 않은지 확인해 주세요. 방장 PC 가 켜져 있는지도 확인해 주세요."
        );
    }

    #[test]
    fn loopback_and_prefix_edge_cases() {
        assert!(!same_subnet(&[iface("127.0.0.1", 8)], "127.0.0.1".parse().unwrap()));
        assert!(!same_subnet(&[iface("192.168.0.23", 0)], "10.1.1.1".parse().unwrap()));
        assert!(same_subnet(&[iface("10.0.5.2", 8)], "10.9.9.9".parse().unwrap()));
        assert!(!same_subnet(&[iface("192.168.0.23", 24)], "fe80::1".parse().unwrap()));
        assert!(!same_subnet(&[], "192.168.0.5".parse().unwrap()));
    }
}
