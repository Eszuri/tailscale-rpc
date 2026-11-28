//! Ergonomic peer client with multi-endpoint failover and hostname lookup.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::network::tailscale_peers;
use crate::wire::{Error, IntoBody, Response, read_http_response, write_http_request};

/// Converts common endpoint representations (`"ip:port"`, `SocketAddr`, `(Ipv4Addr, u16)`,
/// `(&str, u16)`) into an endpoint string for [`Client::new`].
pub trait ToEndpoint {
    /// Formats `self` as `"host:port"`.
    fn to_endpoint(&self) -> String;
}

impl ToEndpoint for &str {
    fn to_endpoint(&self) -> String {
        (*self).to_string()
    }
}

impl ToEndpoint for String {
    fn to_endpoint(&self) -> String {
        self.clone()
    }
}

impl ToEndpoint for &String {
    fn to_endpoint(&self) -> String {
        (*self).clone()
    }
}

impl ToEndpoint for SocketAddr {
    fn to_endpoint(&self) -> String {
        self.to_string()
    }
}

impl ToEndpoint for (Ipv4Addr, u16) {
    fn to_endpoint(&self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}

impl ToEndpoint for (IpAddr, u16) {
    fn to_endpoint(&self) -> String {
        SocketAddr::new(self.0, self.1).to_string()
    }
}

impl ToEndpoint for (&str, u16) {
    fn to_endpoint(&self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}

/// Request/response client supporting single endpoints, Tailnet peer names, and
/// automatic LAN-to-Tailscale failover.
#[derive(Debug, Clone)]
pub struct Client {
    endpoints: Vec<String>,
    timeout: Duration,
    probe_timeout: Duration,
    auth_token: Option<String>,
}

impl Client {
    /// Creates a [`Client`] targeting `endpoint` (accepts `"100.x.y.z:9400"`, `SocketAddr`,
    /// `(ip, port)`, or `("magicdns-name", port)`).
    pub fn new(endpoint: impl ToEndpoint) -> Self {
        Self {
            endpoints: vec![endpoint.to_endpoint()],
            timeout: Duration::from_secs(10),
            probe_timeout: Duration::from_millis(450),
            auth_token: None,
        }
    }

    /// Creates a [`Client`] that tries multiple endpoints in order (e.g. local Wi-Fi IP first
    /// with a fast `450ms` probe, then Tailscale IP with full timeout).
    pub fn failover<I, E>(endpoints: I) -> Self
    where
        I: IntoIterator<Item = E>,
        E: ToEndpoint,
    {
        Self {
            endpoints: endpoints.into_iter().map(|e| e.to_endpoint()).collect(),
            timeout: Duration::from_secs(10),
            probe_timeout: Duration::from_millis(450),
            auth_token: None,
        }
    }

    /// Resolves an online Tailnet peer by device `hostname` (via `tailscale status` or MagicDNS)
    /// and creates a [`Client`] targeting `port`.
    pub fn peer(hostname: &str, port: u16) -> Result<Self, Error> {
        if let Ok(list) = tailscale_peers()
            && let Some(p) = list
                .into_iter()
                .find(|p| p.online && p.hostname.eq_ignore_ascii_case(hostname))
        {
            return Ok(Self::new((p.ip, port)));
        }
        let candidate = format!("{hostname}:{port}");
        if candidate.to_socket_addrs().is_ok() {
            return Ok(Self::new(candidate));
        }
        Err(Error::NetworkUnavailable(format!(
            "peer '{hostname}' not found or offline"
        )))
    }

    /// Sets the primary connect, read, and write timeout (`10s` default).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Attaches a permanent static `Authorization: Bearer <token>` header.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Sends `body` (`&str`, `String`, `&[u8]`, `Vec<u8>`, `[u8; N]`) via `POST /`.
    pub fn request(&self, body: impl IntoBody) -> Result<Response, Error> {
        let (ct, bytes) = body.into_body();
        self.send("POST", "/", ct, &bytes)
    }

    /// Sends a `GET` request to `path`.
    pub fn get(&self, path: &str) -> Result<Response, Error> {
        self.send("GET", path, "", &[])
    }

    /// Sends `body` (`&str`, `String`, `&[u8]`, `Vec<u8>`, `[u8; N]`) via `POST <path>`.
    pub fn post(&self, path: &str, body: impl IntoBody) -> Result<Response, Error> {
        let (ct, bytes) = body.into_body();
        self.send("POST", path, ct, &bytes)
    }

    /// Sends a JSON string via `POST <path>` (`application/json; charset=utf-8`).
    pub fn json(&self, path: &str, json_body: impl AsRef<str>) -> Result<Response, Error> {
        self.send(
            "POST",
            path,
            "application/json; charset=utf-8",
            json_body.as_ref().as_bytes(),
        )
    }

    /// Sends a custom HTTP `method`, `path`, `content_type`, and raw `body`.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, Error> {
        let total = self.endpoints.len();
        if total == 0 {
            return Err(Error::InvalidAddress("no endpoint configured".into()));
        }

        let mut last_err = None;
        for (idx, ep) in self.endpoints.iter().enumerate() {
            let conn_timeout = if idx + 1 < total {
                self.probe_timeout
            } else {
                self.timeout
            };
            match self.send_single(ep, conn_timeout, method, path, content_type, body) {
                Ok(resp) => return Ok(resp),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| Error::InvalidAddress("no endpoint reachable".into())))
    }

    fn send_single(
        &self,
        ep: &str,
        conn_timeout: Duration,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, Error> {
        let addr = ep
            .to_socket_addrs()
            .map_err(Error::Io)?
            .next()
            .ok_or_else(|| Error::InvalidAddress(ep.into()))?;

        let mut stream = TcpStream::connect_timeout(&addr, conn_timeout).map_err(Error::Io)?;
        stream.set_read_timeout(Some(self.timeout)).map_err(Error::Io)?;
        stream.set_write_timeout(Some(self.timeout)).map_err(Error::Io)?;
        stream.set_nodelay(true).map_err(Error::Io)?;

        write_http_request(
            &mut stream,
            ep,
            method,
            path,
            content_type,
            self.auth_token.as_deref(),
            body,
        )?;
        read_http_response(&mut stream)
    }
}
