use igd_next::{search_gateway, Gateway, PortMappingProtocol, SearchOptions};
use rand::Rng;
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::process::Command;
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInfo {
    pub local_ip: Option<String>,
    pub public_ip: Option<String>,
    pub upnp_status: String,
    pub upnp_mapped_port: Option<u16>,
    pub firewall_ok: bool,
}

#[derive(Clone)]
pub struct UpnpLease {
    pub gateway: Gateway,
    pub external_port: u16,
}

impl UpnpLease {
    pub fn release(self) {
        let _ = self
            .gateway
            .remove_port(PortMappingProtocol::TCP, self.external_port);
    }
}

/// Discovers the primary LAN IPv4 address using the OS routing table (no packets sent).
pub fn discover_local_ipv4() -> Option<Ipv4Addr> {
    let probes = ["1.1.1.1:80", "8.8.8.8:80", "192.168.1.1:80"];
    for target in probes {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(SocketAddr::V4(addr)) = sock.local_addr() {
                    let ip = *addr.ip();
                    if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}

/// Builds an RFC 5389 STUN Binding Request packet (20 bytes).
pub fn build_stun_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0] = 0x00;
    pkt[1] = 0x01; // Binding Request
    pkt[2] = 0x00;
    pkt[3] = 0x00; // Message Length = 0
    pkt[4] = 0x21;
    pkt[5] = 0x12;
    pkt[6] = 0xA4;
    pkt[7] = 0x42; // Magic Cookie 0x2112A442
    pkt[8..20].copy_from_slice(&tx_id);
    pkt
}

/// Parses an RFC 5389 STUN Binding Response to extract XOR-MAPPED-ADDRESS or MAPPED-ADDRESS (IPv4).
pub fn parse_stun_binding_response(buf: &[u8], expected_tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 {
        return None;
    }
    if buf[0] != 0x01 || buf[1] != 0x01 {
        return None; // Not a Binding Success Response
    }
    if buf[4..8] != [0x21, 0x12, 0xA4, 0x42] {
        return None;
    }
    if &buf[8..20] != expected_tx_id {
        return None;
    }

    let msg_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let end = (20 + msg_len).min(buf.len());
    let mut offset = 20usize;

    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([buf[offset], buf[offset + 1]]);
        let attr_len = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]) as usize;
        offset += 4;
        if offset + attr_len > end {
            break;
        }
        let val = &buf[offset..offset + attr_len];

        // 0x0020 = XOR-MAPPED-ADDRESS, 0x0001 = MAPPED-ADDRESS
        if attr_type == 0x0020 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]) ^ 0x2112;
            let ip = Ipv4Addr::new(
                val[4] ^ 0x21,
                val[5] ^ 0x12,
                val[6] ^ 0xA4,
                val[7] ^ 0x42,
            );
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        if attr_type == 0x0001 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]);
            let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }

        // Attributes are padded to 4-byte boundaries
        let padded = (attr_len + 3) & !3;
        offset += padded;
    }
    None
}

/// Discovers the external public IPv4 address via lightweight UDP STUN.
pub fn stun_discover_public_ipv4() -> Option<Ipv4Addr> {
    let stun_hosts = [
        "stun.l.google.com:19302",
        "stun.cloudflare.com:3478",
        "stun1.l.google.com:19302",
    ];
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(1400)));

    let mut tx_id = [0u8; 12];
    rand::rng().fill(&mut tx_id);
    let req = build_stun_binding_request(tx_id);

    for host in stun_hosts {
        let Ok(addrs) = host.to_socket_addrs() else {
            continue;
        };
        for addr in addrs.filter(|a| a.is_ipv4()) {
            if sock.send_to(&req, addr).is_err() {
                continue;
            }
            let mut resp = [0u8; 512];
            if let Ok((n, _)) = sock.recv_from(&mut resp) {
                if let Some(SocketAddr::V4(mapped)) = parse_stun_binding_response(&resp[..n], &tx_id)
                {
                    return Some(*mapped.ip());
                }
            }
        }
    }
    None
}

/// Attempts UPnP/IGD TCP port mapping for Direct IP hosting.
pub fn try_upnp_forward(
    local_ip: Option<Ipv4Addr>,
    port: u16,
) -> (Option<Ipv4Addr>, Option<UpnpLease>, String) {
    let bind_ip = local_ip.unwrap_or(Ipv4Addr::UNSPECIFIED);
    let opts = SearchOptions {
        bind_addr: SocketAddr::new(IpAddr::V4(bind_ip), 0),
        timeout: Some(Duration::from_millis(2200)),
        single_search_timeout: Some(Duration::from_millis(1600)),
        ..Default::default()
    };

    let Ok(gateway) = search_gateway(opts) else {
        return (None, None, "UPnP роутер не найден (используйте Код комнаты)".into());
    };

    let wan_ip = match gateway.get_external_ip() {
        Ok(IpAddr::V4(ip)) if !ip.is_private() && !ip.is_unspecified() => Some(ip),
        Ok(IpAddr::V4(ip)) => Some(ip),
        _ => None,
    };

    let Some(lan_ip) = local_ip else {
        return (wan_ip, None, "Не удалось определить локальный IP".into());
    };

    let local_addr = SocketAddr::new(IpAddr::V4(lan_ip), port);
    match gateway.add_port(
        PortMappingProtocol::TCP,
        port,
        local_addr,
        3600,
        "RelayCast P2P Direct",
    ) {
        Ok(()) => (
            wan_ip,
            Some(UpnpLease {
                gateway,
                external_port: port,
            }),
            format!("UPnP: порт {port} открыт автоматически"),
        ),
        Err(_) => match gateway.add_any_port(
            PortMappingProtocol::TCP,
            local_addr,
            3600,
            "RelayCast P2P Direct",
        ) {
            Ok(ext_port) => (
                wan_ip,
                Some(UpnpLease {
                    gateway,
                    external_port: ext_port,
                }),
                format!("UPnP: внешний порт {ext_port} -> {port}"),
            ),
            Err(_) => (
                wan_ip,
                None,
                "UPnP запрещён роутером — используйте Код комнаты".into(),
            ),
        },
    }
}

/// Ensures Windows Defender Firewall allows inbound connections to this executable (requires Admin).
pub fn ensure_windows_firewall_rule() -> bool {
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(exe_path) = std::env::current_exe() else {
            return false;
        };
        let exe_str = exe_path.to_string_lossy();
        let rule_name = "RelayCast P2P Host";

        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &format!("name={rule_name}"),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        let status = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={rule_name}"),
                "dir=in",
                "action=allow",
                &format!("program={exe_str}"),
                "enable=yes",
                "profile=any",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        matches!(status, Ok(out) if out.status.success())
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub async fn probe_network_and_upnp(direct_port: u16) -> (NetworkInfo, Option<UpnpLease>) {
    tokio::task::spawn_blocking(move || {
        let local_ip = discover_local_ipv4();
        let firewall_ok = ensure_windows_firewall_rule();
        let (upnp_wan, lease, upnp_status) = try_upnp_forward(local_ip, direct_port);
        let stun_ip = stun_discover_public_ipv4();

        // Prefer STUN-verified external IP if UPnP reported private/missing WAN (common behind CGNAT).
        let public_ip = match (stun_ip, upnp_wan) {
            (Some(s), _) => Some(s.to_string()),
            (None, Some(u)) => Some(u.to_string()),
            (None, None) => None,
        };

        let mapped_port = lease.as_ref().map(|l| l.external_port);
        let info = NetworkInfo {
            local_ip: local_ip.map(|ip| ip.to_string()),
            public_ip,
            upnp_status,
            upnp_mapped_port: mapped_port,
            firewall_ok,
        };
        (info, lease)
    })
    .await
    .unwrap_or_else(|_| {
        (
            NetworkInfo {
                local_ip: None,
                public_ip: None,
                upnp_status: "Ошибка проверки сети".into(),
                upnp_mapped_port: None,
                firewall_ok: false,
            },
            None,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_xor_mapped_ipv4_roundtrip() {
        let tx = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let req = build_stun_binding_request(tx);
        assert_eq!(req.len(), 20);
        assert_eq!(&req[4..8], &[0x21, 0x12, 0xA4, 0x42]);

        // Craft a synthetic STUN Binding Response with XOR-MAPPED-ADDRESS for 95.24.10.5:41234
        let port: u16 = 41234;
        let xport = port ^ 0x2112;
        let mut resp = vec![
            0x01, 0x01, // Binding Success
            0x00, 0x0C, // Length = 12
            0x21, 0x12, 0xA4, 0x42, // Magic cookie
        ];
        resp.extend_from_slice(&tx);
        resp.extend_from_slice(&[
            0x00, 0x20, // XOR-MAPPED-ADDRESS
            0x00, 0x08, // Attr length = 8
            0x00, 0x01, // Reserved + IPv4
            (xport >> 8) as u8,
            (xport & 0xFF) as u8,
            95 ^ 0x21,
            24 ^ 0x12,
            10 ^ 0xA4,
            5 ^ 0x42,
        ]);

        let parsed = parse_stun_binding_response(&resp, &tx).unwrap();
        assert_eq!(
            parsed,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(95, 24, 10, 5)), 41234)
        );
    }
}
