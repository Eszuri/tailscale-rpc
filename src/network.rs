use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::process::Command;

use crate::wire::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkMode {
    #[default]
    Tailscale,
    Lan,
    Any,
}

impl NetworkMode {
    pub fn allows_peer(self, ip: IpAddr) -> bool {
        match self {
            Self::Tailscale => is_tailscale_ip(ip),
            Self::Lan => is_lan_ip(ip) || ip.is_loopback(),
            Self::Any => is_tailscale_ip(ip) || is_lan_ip(ip) || ip.is_loopback(),
        }
    }

    pub fn resolve_bind_ip(self) -> Result<IpAddr, Error> {
        match self {
            Self::Tailscale => Ok(IpAddr::V4(tailscale_ip()?)),
            Self::Lan => Ok(IpAddr::V4(lan_ip()?)),
            Self::Any => Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub hostname: String,
    pub ip: Ipv4Addr,
    pub os: String,
    pub online: bool,
}

pub fn is_tailscale_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_tailscale_v4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

pub fn tailscale_ip() -> Result<Ipv4Addr, Error> {
    if let Some(ip) = cli_tailscale_ipv4() {
        return Ok(ip);
    }
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(Error::Io)?;
    sock.connect("100.100.100.100:80").map_err(Error::Io)?;
    match sock.local_addr().map_err(Error::Io)? {
        SocketAddr::V4(addr) if is_tailscale_v4(*addr.ip()) => Ok(*addr.ip()),
        _ => Err(Error::NetworkUnavailable(
            "Tailscale interface (100.64.0.0/10) is not active".into(),
        )),
    }
}

pub fn lan_ip() -> Result<Ipv4Addr, Error> {
    for target in ["192.168.1.1:80", "10.0.0.1:80", "1.1.1.1:80"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if sock.connect(target).is_ok()
            && let Ok(SocketAddr::V4(addr)) = sock.local_addr()
            && addr.ip().is_private()
        {
            return Ok(*addr.ip());
        }
    }
    Err(Error::NetworkUnavailable(
        "No active private LAN/Wi-Fi IPv4 interface found".into(),
    ))
}

pub fn tailscale_peers() -> Result<Vec<Peer>, Error> {
    let raw = run_tailscale_cmd(&["status", "--json"]).ok_or_else(|| {
        Error::NetworkUnavailable("tailscale CLI not found or not running".into())
    })?;
    Ok(parse_peers_json(&raw))
}

fn cli_tailscale_ipv4() -> Option<Ipv4Addr> {
    let out = run_tailscale_cmd(&["ip", "-4"])?;
    for line in out.lines() {
        if let Ok(ip) = line.trim().parse::<Ipv4Addr>()
            && is_tailscale_v4(ip)
        {
            return Some(ip);
        }
    }
    None
}

fn run_tailscale_cmd(args: &[&str]) -> Option<String> {
    let bins: &[&str] = if cfg!(target_os = "windows") {
        &["tailscale", r"C:\Program Files\Tailscale\tailscale.exe"]
    } else {
        &["tailscale", "/usr/bin/tailscale", "/usr/local/bin/tailscale"]
    };

    for bin in bins {
        let mut cmd = Command::new(bin);
        cmd.args(args);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Ok(out) = cmd.output()
            && out.status.success()
        {
            return String::from_utf8(out.stdout).ok();
        }
    }
    None
}

fn parse_peers_json(json: &str) -> Vec<Peer> {
    let Some(peer_idx) = json.find("\"Peer\"") else {
        return Vec::new();
    };
    let rest = &json[peer_idx..];
    let Some(open_brace) = rest.find('{') else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let bytes = rest.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    let mut obj_start = None;

    for (i, &b) in bytes.iter().enumerate().skip(open_brace) {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                depth += 1;
                if depth == 2 {
                    obj_start = Some(i);
                }
            }
            b'}' => {
                if depth == 2
                    && let Some(st) = obj_start.take()
                    && let Some(p) = parse_single_peer(&rest[st..=i])
                {
                    out.push(p);
                }
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    out
}

fn parse_single_peer(block: &str) -> Option<Peer> {
    let hostname = extract_json_str(block, "HostName")?;
    let os = extract_json_str(block, "OS").unwrap_or_default();
    let online = extract_json_bool(block, "Online").unwrap_or(false);
    let ips_idx = block.find("\"TailscaleIPs\"")?;
    let after = &block[ips_idx..];
    let arr_start = after.find('[')?;
    let arr_end = after[arr_start..].find(']')? + arr_start;
    let arr = &after[arr_start + 1..arr_end];

    let mut ipv4 = None;
    for part in arr.split(',') {
        let s = part.trim().trim_matches('"');
        if let Ok(ip) = s.parse::<Ipv4Addr>()
            && is_tailscale_v4(ip)
        {
            ipv4 = Some(ip);
            break;
        }
    }
    Some(Peer {
        hostname,
        ip: ipv4?,
        os,
        online,
    })
}

fn extract_json_str(src: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = src.find(&needle)?;
    let after = &src[pos + needle.len()..];
    let colon = after.find(':')?;
    let val = after[colon + 1..].trim_start();
    if !val.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut esc = false;
    for ch in val[1..].chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn extract_json_bool(src: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let pos = src.find(&needle)?;
    let after = &src[pos + needle.len()..];
    let colon = after.find(':')?;
    let val = after[colon + 1..].trim_start();
    if val.starts_with("true") {
        Some(true)
    } else if val.starts_with("false") {
        Some(false)
    } else {
        None
    }
}
