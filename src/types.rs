//! Core data types: [`Mode`], [`Peer`], [`Data`], [`Request`], and [`Reply`].

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::ops::Deref;

use crate::discovery::{is_lan_ip, is_tailscale_ip};

/// Network scope controlling where [`crate::Server`] listens and which peers it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Tailscale network only (`100.64.0.0/10` and `fd7a:115c:a1e0::/48`).
    #[default]
    Tailscale,
    /// Local Wi-Fi / private LAN only.
    Lan,
    /// Both local Wi-Fi/LAN and Tailscale.
    Any,
}

impl Mode {
    /// Returns `true` if `ip` is permitted by this mode.
    pub fn allows(self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        match self {
            Self::Tailscale => is_tailscale_ip(ip) || ip.is_loopback(),
            Self::Lan => is_lan_ip(ip),
            Self::Any => is_tailscale_ip(ip) || is_lan_ip(ip),
        }
    }

    /// Validates both remote peer IP and local receiving interface IP on an accepted socket.
    pub(crate) fn allows_socket(self, peer_ip: IpAddr, local_ip: IpAddr) -> bool {
        let peer = peer_ip.to_canonical();
        let local = local_ip.to_canonical();
        if !self.allows(peer) {
            return false;
        }
        if peer.is_loopback() {
            return true;
        }
        if is_tailscale_ip(peer) {
            return is_tailscale_ip(local);
        }
        is_lan_ip(local)
    }
}

/// Information about a device registered in the active Tailscale account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Device hostname (e.g. `"realme 14 5G"` or `"DESKTOP-PC"`).
    pub name: String,
    /// MagicDNS name without trailing dot (e.g. `"realme-14-5g.tailnet.ts.net"`).
    pub dns_name: String,
    /// Tailscale IPv4 address (`100.x.y.z`).
    pub ip: Ipv4Addr,
    /// Operating system reported by Tailscale (e.g. `"windows"`, `"android"`, `"linux"`).
    pub os: String,
    /// Whether the peer is currently online.
    pub online: bool,
}

/// Payload container supporting both UTF-8 text and raw binary bytes.
#[derive(Debug, Clone, Eq)]
pub struct Data(pub Vec<u8>);

impl Data {
    /// Wraps raw bytes into [`Data`].
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    /// Borrows payload as UTF-8 `&str` (returns `""` if non-UTF-8).
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }

    /// Borrows raw payload bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Consumes `self` and returns the inner `Vec<u8>`.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for Data {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Data> for Vec<u8> {
    fn from(d: Data) -> Self {
        d.0
    }
}

impl fmt::Display for Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

impl<T: AsRef<[u8]> + ?Sized> PartialEq<T> for Data {
    fn eq(&self, other: &T) -> bool {
        self.0.as_slice() == other.as_ref()
    }
}

/// Incoming request received by a [`crate::Server`] handler.
#[derive(Debug, Clone)]
pub struct Request {
    /// Authenticated sender's socket address (`IP:port`).
    pub peer: SocketAddr,
    /// Decrypted & integrity-verified request payload.
    pub data: Data,
}

impl Request {
    /// Borrows request payload as UTF-8 `&str` (returns `""` if non-UTF-8).
    pub fn text(&self) -> &str {
        self.data.text()
    }

    /// Borrows raw request bytes.
    pub fn as_bytes(&self) -> &[u8] {
        self.data.as_bytes()
    }

    /// Consumes the request and returns the raw `Vec<u8>`.
    pub fn into_bytes(self) -> Vec<u8> {
        self.data.into_bytes()
    }
}

impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.data, f)
    }
}

impl<T: AsRef<[u8]> + ?Sized> PartialEq<T> for Request {
    fn eq(&self, other: &T) -> bool {
        self.data == *other
    }
}

/// Values that a [`crate::Server`] handler can return directly.
pub trait Reply {
    /// Converts `self` into response bytes.
    fn into_reply(self) -> Vec<u8>;
}

impl Reply for () {
    fn into_reply(self) -> Vec<u8> {
        Vec::new()
    }
}

impl Reply for Data {
    fn into_reply(self) -> Vec<u8> {
        self.0
    }
}

impl Reply for Vec<u8> {
    fn into_reply(self) -> Vec<u8> {
        self
    }
}

impl Reply for String {
    fn into_reply(self) -> Vec<u8> {
        self.into_bytes()
    }
}

impl Reply for &String {
    fn into_reply(self) -> Vec<u8> {
        self.as_bytes().to_vec()
    }
}

impl Reply for &str {
    fn into_reply(self) -> Vec<u8> {
        self.as_bytes().to_vec()
    }
}

impl Reply for &[u8] {
    fn into_reply(self) -> Vec<u8> {
        self.to_vec()
    }
}

impl<const N: usize> Reply for [u8; N] {
    fn into_reply(self) -> Vec<u8> {
        self.to_vec()
    }
}

impl<const N: usize> Reply for &[u8; N] {
    fn into_reply(self) -> Vec<u8> {
        self.to_vec()
    }
}
