//! Peer [`Client`] with lazy hostname/peer resolution, E2EE, and LAN-to-Tailscale failover.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::crypto::SecretBytes;
use crate::discovery::try_find_peer;
use crate::error::{Error, Result};
use crate::frame::{MAX_PAYLOAD_SIZE, client_exchange, validate_token};
use crate::types::{DEFAULT_PORT, Data, Payload, Peer, Response};

/// Converts target representations (`"ip:port"`, `"device-name:port"`, `"device-name"`,
/// `SocketAddr`, `(ip, port)`, `Peer`, `(&Peer, port)`) into an endpoint string.
pub trait IntoEndpoint {
    /// Formats `self` as an endpoint string.
    fn into_endpoint(self) -> String;
}

impl IntoEndpoint for &str {
    fn into_endpoint(self) -> String {
        self.to_string()
    }
}
impl IntoEndpoint for String {
    fn into_endpoint(self) -> String {
        self
    }
}
impl IntoEndpoint for &String {
    fn into_endpoint(self) -> String {
        self.clone()
    }
}
impl IntoEndpoint for SocketAddr {
    fn into_endpoint(self) -> String {
        self.to_string()
    }
}
impl IntoEndpoint for &SocketAddr {
    fn into_endpoint(self) -> String {
        self.to_string()
    }
}
impl IntoEndpoint for (Ipv4Addr, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}
impl IntoEndpoint for (IpAddr, u16) {
    fn into_endpoint(self) -> String {
        SocketAddr::new(self.0, self.1).to_string()
    }
}
impl IntoEndpoint for (&str, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}
impl IntoEndpoint for (String, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}
impl IntoEndpoint for (&String, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}
impl IntoEndpoint for Peer {
    fn into_endpoint(self) -> String {
        format!("{}:{DEFAULT_PORT}", self.ip)
    }
}
impl IntoEndpoint for &Peer {
    fn into_endpoint(self) -> String {
        format!("{}:{DEFAULT_PORT}", self.ip)
    }
}
impl IntoEndpoint for (Peer, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0.ip, self.1)
    }
}
impl IntoEndpoint for (&Peer, u16) {
    fn into_endpoint(self) -> String {
        format!("{}:{}", self.0.ip, self.1)
    }
}

/// Request/response client for sending encrypted, authenticated data to a specific peer.
#[derive(Debug, Clone)]
pub struct Client {
    primary: String,
    fallback: Option<String>,
    token: Option<SecretBytes>,
    timeout: Duration,
    lan_probe_timeout: Duration,
    max_payload: usize,
}

impl Client {
    /// Creates a [`Client`] targeting `"ip:port"`, `"device-name:port"`, `SocketAddr`, `(ip, port)`, or `Peer`.
    ///
    /// Requires no `?` — addresses and Tailscale device names are resolved automatically on send.
    pub fn new(target: impl IntoEndpoint) -> Self {
        Self {
            primary: target.into_endpoint(),
            fallback: None,
            token: None,
            timeout: Duration::from_secs(10),
            lan_probe_timeout: Duration::from_millis(500),
            max_payload: MAX_PAYLOAD_SIZE,
        }
    }

    /// Creates a [`Client`] targeting a Tailscale device by name and port (requires no `?`).
    pub fn peer(device_name: &str, port: u16) -> Self {
        Self::new((device_name, port))
    }

    /// Creates a dual-path [`Client`] that tries `lan_target` (Wi-Fi/LAN) first and
    /// automatically falls back to `tailscale_target` when on different networks.
    pub fn dual(lan_target: impl IntoEndpoint, tailscale_target: impl IntoEndpoint) -> Self {
        Self {
            primary: lan_target.into_endpoint(),
            fallback: Some(tailscale_target.into_endpoint()),
            token: None,
            timeout: Duration::from_secs(10),
            lan_probe_timeout: Duration::from_millis(500),
            max_payload: MAX_PAYLOAD_SIZE,
        }
    }

    /// Enables mutual authentication + `ChaCha20-HMAC-SHA256` E2EE matching [`crate::Server::token`].
    pub fn token(mut self, secret: impl Payload) -> Self {
        self.token = Some(SecretBytes::new(secret.as_payload().to_vec()));
        self
    }

    /// Sets connection and I/O timeout (default: `10s`).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets connection and I/O timeout in seconds without needing to import `Duration`.
    pub fn timeout_secs(mut self, secs: u64) -> Self {
        self.timeout = Duration::from_secs(secs);
        self
    }

    /// Sets connection and I/O timeout in milliseconds without needing to import `Duration`.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout = Duration::from_millis(ms);
        self
    }

    /// Caps maximum accepted response/request payload size (default & ceiling: `16 MiB`).
    pub fn max_payload(mut self, bytes: usize) -> Self {
        self.max_payload = bytes.clamp(1, MAX_PAYLOAD_SIZE);
        self
    }

    /// Sends `data` and returns a [`Response`] directly (never panics, requires no `?`).
    ///
    /// Check `.ok()` / `.err()` if needed, or use [`Client::try_send`] for `Result<Data>`.
    pub fn send(&self, data: impl Payload) -> Response {
        Response::from_result(self.try_send(data))
    }

    /// Fallible version of [`Client::send`] returning `Result<Data, Error>`.
    pub fn try_send(&self, data: impl Payload) -> Result<Data> {
        validate_token(self.token.as_ref())?;
        let payload = data.as_payload();
        if let Some(ref fb) = self.fallback {
            match self.send_once(&self.primary, self.lan_probe_timeout, payload) {
                Ok(reply) => return Ok(reply),
                Err(Error::Io(_)) | Err(Error::InvalidAddress(_)) => {
                    return self.send_once(fb, self.timeout, payload);
                }
                Err(sec_err) => return Err(sec_err),
            }
        }
        self.send_once(&self.primary, self.timeout, payload)
    }

    fn send_once(&self, endpoint: &str, connect_timeout: Duration, payload: &[u8]) -> Result<Data> {
        let addr = resolve_endpoint(endpoint)?;
        let mut stream = TcpStream::connect_timeout(&addr, connect_timeout)?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        stream.set_nodelay(true)?;

        client_exchange(&mut stream, self.token.as_ref(), payload, self.max_payload)
    }
}

fn resolve_endpoint(raw: &str) -> Result<SocketAddr> {
    let endpoint = raw.trim();
    if endpoint.is_empty() {
        return Err(Error::InvalidAddress(raw.into()));
    }

    if let Ok(mut iter) = endpoint.to_socket_addrs()
        && let Some(addr) = iter.next()
    {
        return Ok(normalize_unspecified(addr));
    }

    if let Ok(ip) = endpoint.parse::<IpAddr>() {
        return Ok(normalize_unspecified(SocketAddr::new(ip, DEFAULT_PORT)));
    }

    if let Some((host, port_str)) = endpoint.rsplit_once(':')
        && let Ok(port) = port_str.parse::<u16>()
    {
        let clean_host = host.trim();
        if let Ok(mut iter) = (clean_host, port).to_socket_addrs()
            && let Some(addr) = iter.next()
        {
            return Ok(normalize_unspecified(addr));
        }
        let peer = try_find_peer(clean_host)?;
        return Ok(SocketAddr::new(IpAddr::V4(peer.ip), port));
    }

    let peer = try_find_peer(endpoint)?;
    Ok(SocketAddr::new(IpAddr::V4(peer.ip), DEFAULT_PORT))
}

fn normalize_unspecified(mut addr: SocketAddr) -> SocketAddr {
    if addr.ip().is_unspecified() {
        let ip = if addr.is_ipv4() {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        };
        addr.set_ip(ip);
    }
    addr
}
