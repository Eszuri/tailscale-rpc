//! Local IP detection, CGNAT-safe Tailscale verification, and multi-device peer discovery.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::process::Command;

use crate::error::{Error, Result};
use crate::types::Peer;

const MAGIC_DNS_IP: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);

/// Returns `true` if `ip` is in Tailscale's `100.64.0.0/10` node range (excluding `100.100.100.100`).
pub fn is_tailscale_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1]) && ip != MAGIC_DNS_IP
}

/// Returns `true` if `ip` (including IPv4-mapped IPv6) belongs to Tailscale IPv4 or IPv6 (`fd7a:115c:a1e0::/48`).
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => is_tailscale_v4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// Returns `true` if `ip` (including IPv4-mapped IPv6) is private Wi-Fi/LAN, link-local, or loopback.
pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_unique_local() || v6.is_unicast_link_local() || v6.is_loopback(),
    }
}

/// Returns this device's active Tailscale IPv4 as a `String` (or `""` if Tailscale is offline).
///
/// Never panics and requires no `?` operator. Use [`try_tailscale_ip`] if you want `Result<Ipv4Addr>`.
pub fn tailscale_ip() -> String {
    try_tailscale_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_default()
}

/// Returns this device's active Wi-Fi/LAN IPv4 as a `String` (or `""` if offline).
///
/// Never panics and requires no `?` operator. Use [`try_lan_ip`] if you want `Result<Ipv4Addr>`.
pub fn lan_ip() -> String {
    try_lan_ip().map(|ip| ip.to_string()).unwrap_or_default()
}

/// Lists all peer devices in the active Tailscale account (returns an empty `Vec` if unavailable).
///
/// Never panics and requires no `?` operator. Use [`try_peers`] if you want `Result<Vec<Peer>>`.
pub fn peers() -> Vec<Peer> {
    try_peers().unwrap_or_default()
}

/// Finds a specific Tailscale peer by hostname or MagicDNS name (returns `None` if not found or ambiguous).
///
/// Use [`try_find_peer`] if you want detailed `Result<Peer>` errors.
pub fn find_peer(query: &str) -> Option<Peer> {
    try_find_peer(query).ok()
}

/// Fallible version of [`tailscale_ip`] returning `Result<Ipv4Addr>`.
pub fn try_tailscale_ip() -> Result<Ipv4Addr> {
    match run_tailscale_cli(&["ip", "-4"]) {
        CliOutcome::Success(out) => {
            for line in out.lines() {
                if let Ok(ip) = line.trim().parse::<Ipv4Addr>()
                    && is_tailscale_v4(ip)
                {
                    return Ok(ip);
                }
            }
            Err(Error::NetworkUnavailable(
                "Tailscale has no active IPv4 address".into(),
            ))
        }
        CliOutcome::DaemonStopped => Err(Error::NetworkUnavailable(
            "Tailscale is installed but not connected".into(),
        )),
        CliOutcome::BinaryMissing => {
            let sock = UdpSocket::bind("0.0.0.0:0")?;
            sock.connect((MAGIC_DNS_IP, 80))?;
            match sock.local_addr()? {
                SocketAddr::V4(addr) if is_tailscale_v4(*addr.ip()) => Ok(*addr.ip()),
                _ => Err(Error::NetworkUnavailable(
                    "Tailscale interface is not active".into(),
                )),
            }
        }
    }
}

/// Fallible version of [`lan_ip`] returning `Result<Ipv4Addr>`.
pub fn try_lan_ip() -> Result<Ipv4Addr> {
    for probe in ["192.168.1.1:80", "10.0.0.1:80", "172.16.0.1:80", "1.1.1.1:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            && sock.connect(probe).is_ok()
            && let Ok(SocketAddr::V4(addr)) = sock.local_addr()
            && addr.ip().is_private()
        {
            return Ok(*addr.ip());
        }
    }
    Err(Error::NetworkUnavailable(
        "No active Wi-Fi/LAN IPv4 interface found".into(),
    ))
}

/// Fallible version of [`peers`] returning `Result<Vec<Peer>>`.
pub fn try_peers() -> Result<Vec<Peer>> {
    match run_tailscale_cli(&["status", "--json"]) {
        CliOutcome::Success(raw) => Ok(parse_peers(&raw)),
        CliOutcome::DaemonStopped => Err(Error::NetworkUnavailable(
            "Tailscale daemon is not connected".into(),
        )),
        CliOutcome::BinaryMissing => Err(Error::NetworkUnavailable(
            "Tailscale CLI binary not found on this OS".into(),
        )),
    }
}

/// Fallible version of [`find_peer`] returning `Result<Peer>`.
pub fn try_find_peer(query: &str) -> Result<Peer> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Err(Error::PeerNotFound(query.into()));
    }
    let list = try_peers()?;

    let mut exact: Vec<Peer> = list
        .iter()
        .filter(|p| {
            let short_dns = p.dns_name.split('.').next().unwrap_or("");
            p.name.to_ascii_lowercase() == q
                || short_dns.to_ascii_lowercase() == q
                || p.dns_name.to_ascii_lowercase() == q
        })
        .cloned()
        .collect();

    if let Some(online) = exact.iter().find(|p| p.online) {
        return Ok(online.clone());
    }
    if exact.len() == 1 {
        return Ok(exact.pop().unwrap());
    }

    let partial: Vec<Peer> = list
        .into_iter()
        .filter(|p| {
            p.name.to_ascii_lowercase().contains(&q)
                || p.dns_name.to_ascii_lowercase().contains(&q)
        })
        .collect();

    let online_partial: Vec<&Peer> = partial.iter().filter(|p| p.online).collect();
    if online_partial.len() == 1 {
        return Ok(online_partial[0].clone());
    }
    if online_partial.len() > 1 {
        let names: Vec<&str> = online_partial.iter().map(|p| p.name.as_str()).collect();
        return Err(Error::AmbiguousPeer(names.join(", ")));
    }
    if partial.len() == 1 {
        return Ok(partial.into_iter().next().unwrap());
    }
    if partial.len() > 1 {
        let names: Vec<&str> = partial.iter().map(|p| p.name.as_str()).collect();
        return Err(Error::AmbiguousPeer(names.join(", ")));
    }

    Err(Error::PeerNotFound(query.into()))
}

enum CliOutcome {
    Success(String),
    DaemonStopped,
    BinaryMissing,
}

fn run_tailscale_cli(args: &[&str]) -> CliOutcome {
    #[cfg(target_os = "windows")]
    let candidates: &[&str] = &[
        r"C:\Program Files\Tailscale\tailscale.exe",
        r"C:\Program Files (x86)\Tailscale\tailscale.exe",
    ];

    #[cfg(not(target_os = "windows"))]
    let candidates: &[&str] = &[
        "/usr/bin/tailscale",
        "/usr/local/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "tailscale",
    ];

    let mut saw_binary = false;
    for bin in candidates {
        if bin.contains(['/', '\\']) && !Path::new(bin).is_file() {
            continue;
        }
        let mut cmd = Command::new(bin);
        cmd.args(args);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        match cmd.output() {
            Ok(out) => {
                saw_binary = true;
                if out.status.success()
                    && let Ok(text) = String::from_utf8(out.stdout)
                {
                    return CliOutcome::Success(text);
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => continue,
        }
    }

    if saw_binary {
        CliOutcome::DaemonStopped
    } else {
        CliOutcome::BinaryMissing
    }
}

fn parse_peers(json: &str) -> Vec<Peer> {
    let Some(peer_key) = json.find("\"Peer\"") else {
        return Vec::new();
    };
    let rest = &json[peer_key + 6..];
    let Some(map_body) = balanced_block(rest, b'{', b'}') else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let bytes = map_body.as_bytes();
    let mut i = 1;
    let mut in_str = false;
    let mut esc = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == b'{'
            && let Some(obj) = balanced_block(&map_body[i..], b'{', b'}')
        {
            if let Some(peer) = parse_single_peer(obj) {
                out.push(peer);
            }
            i += obj.len();
            continue;
        }
        i += 1;
    }
    out
}

fn parse_single_peer(obj: &str) -> Option<Peer> {
    let ips_pos = obj.find("\"TailscaleIPs\"")?;
    let ips_arr = balanced_block(&obj[ips_pos + 14..], b'[', b']')?;
    let ip = ips_arr
        .split('"')
        .filter_map(|s| s.parse::<Ipv4Addr>().ok())
        .find(|&v| is_tailscale_v4(v))?;

    let name = json_str(obj, "HostName").unwrap_or_default();
    let dns_name = json_str(obj, "DNSName")
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string();
    let os = json_str(obj, "OS").unwrap_or_default();
    let online = json_bool(obj, "Online").unwrap_or(false);

    Some(Peer {
        name,
        dns_name,
        ip,
        os,
        online,
    })
}

fn balanced_block(s: &str, open: u8, close: u8) -> Option<&str> {
    let bytes = s.as_bytes();
    let start = bytes.iter().position(|&b| b == open)?;
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;

    for (idx, &b) in bytes[start..].iter().enumerate() {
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
        if b == b'"' {
            in_str = true;
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(&s[start..=start + idx]);
            }
        }
    }
    None
}

fn json_str(obj: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let pos = obj.find(&pat)?;
    let after = obj[pos + pat.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let after = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut esc = false;
    for ch in after.chars() {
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

fn json_bool(obj: &str, key: &str) -> Option<bool> {
    let pat = format!("\"{key}\"");
    let pos = obj.find(&pat)?;
    let after = obj[pos + pat.len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    if after.starts_with("true") {
        Some(true)
    } else if after.starts_with("false") {
        Some(false)
    } else {
        None
    }
}
