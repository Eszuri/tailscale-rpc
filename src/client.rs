//! Peer [`Client`] with mutual server authentication, E2EE, and LAN-to-Tailscale failover.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::crypto::SecretBytes;
use crate::discovery::find_peer;
use crate::error::{Error, Result};
use crate::frame::{MAX_PAYLOAD_SIZE, client_exchange, validate_token};
use crate::types::Data;

/// Converts common target formats (`"ip:port"`, `SocketAddr`, `(ip, port)`) into an endpoint string.
pub trait IntoEndpoint {
    /// Formats `self` as `"host:port"`.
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
    /// Creates a [`Client`] targeting a specific `"ip:port"` or `SocketAddr`.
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

    /// Creates a [`Client`] targeting a specific Tailscale device by its name (e.g. `"realme 14 5G"`).
    pub fn peer(device_name: &str, port: u16) -> Result<Self> {
        let p = find_peer(device_name)?;
        Ok(Self::new((p.ip, port)))
    }

    /// Creates a dual-path [`Client`] that tries `lan_target` (Wi-Fi/LAN) first and
    /// automatically falls back to `tailscale_target` when on different networks.
    ///
    /// Note: only transport/connection failures on `lan_target` fall back; authentication
    /// rejections (`Unauthorized` / `ForbiddenPeer`) are returned immediately.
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

    /// Enables mutual challenge-response authentication + `ChaCha20-HMAC-SHA256` E2EE
    /// matching [`crate::Server::token`] (zeroized in RAM on drop; never sent on the wire).
    pub fn token(mut self, secret: impl AsRef<[u8]>) -> Self {
        self.token = Some(SecretBytes::new(secret.as_ref().to_vec()));
        self
    }

    /// Sets connection and I/O timeout (default: `10s`).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Caps maximum accepted response/request payload size (default & ceiling: `16 MiB`).
    pub fn max_payload(mut self, bytes: usize) -> Self {
        self.max_payload = bytes.clamp(1, MAX_PAYLOAD_SIZE);
        self
    }

    /// Verifies the peer, encrypts & sends `data`, and returns the decrypted [`Data`] reply.
    pub fn send(&self, data: impl AsRef<[u8]>) -> Result<Data> {
        validate_token(self.token.as_ref())?;
        let payload = data.as_ref();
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
        let addr = resolve_first(endpoint)?;
        let mut stream = TcpStream::connect_timeout(&addr, connect_timeout)?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        stream.set_nodelay(true)?;

        client_exchange(&mut stream, self.token.as_ref(), payload, self.max_payload)
    }
}

fn resolve_first(endpoint: &str) -> Result<SocketAddr> {
    let mut addr = endpoint
        .to_socket_addrs()
        .map_err(|_| Error::InvalidAddress(endpoint.into()))?
        .next()
        .ok_or_else(|| Error::InvalidAddress(endpoint.into()))?;
    if addr.ip().is_unspecified() {
        let ip = if addr.is_ipv4() {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        };
        addr.set_ip(ip);
    }
    Ok(addr)
}
