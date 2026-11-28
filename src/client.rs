//! Outgoing peer client for sending requests over Tailscale or LAN.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::wire::{Error, Response, read_http_response, write_http_request};

/// Lightweight request/response client targeting a Tailscale or LAN peer socket.
#[derive(Debug, Clone)]
pub struct Client {
    target: SocketAddr,
    timeout: Duration,
    auth_token: Option<String>,
}

impl Client {
    /// Creates a new [`Client`] for `target` with a `10s` default timeout.
    pub fn new(target: SocketAddr) -> Self {
        Self {
            target,
            timeout: Duration::from_secs(10),
            auth_token: None,
        }
    }

    /// Resolves `"ip:port"` or `"magicdns-host:port"` and creates a [`Client`].
    pub fn connect_addr(addr: &str) -> Result<Self, Error> {
        let resolved = addr
            .to_socket_addrs()
            .map_err(Error::Io)?
            .next()
            .ok_or_else(|| Error::InvalidAddress(addr.into()))?;
        Ok(Self::new(resolved))
    }

    /// Creates a [`Client`] from an explicit [`Ipv4Addr`] and TCP `port`.
    pub fn from_ip(ip: Ipv4Addr, port: u16) -> Self {
        Self::new(SocketAddr::new(IpAddr::V4(ip), port))
    }

    /// Configures connect, read, and write socket timeouts.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Attaches a permanent static `Authorization: Bearer <token>` header to requests.
    pub fn auth_token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Sends raw payload bytes via `POST /` (handled by [`crate::Server::on_request`]).
    pub fn request(&self, payload: impl AsRef<[u8]>) -> Result<Response, Error> {
        self.send("POST", "/", "application/octet-stream", payload.as_ref())
    }

    /// Sends a `GET` request to `path`.
    pub fn get(&self, path: &str) -> Result<Response, Error> {
        self.send("GET", path, "", &[])
    }

    /// Sends a `POST` request with `application/json; charset=utf-8` payload.
    pub fn post_json(&self, path: &str, json_body: &str) -> Result<Response, Error> {
        self.send("POST", path, "application/json; charset=utf-8", json_body.as_bytes())
    }

    /// Sends a `POST` request with `text/plain; charset=utf-8` payload.
    pub fn post_text(&self, path: &str, text_body: &str) -> Result<Response, Error> {
        self.send("POST", path, "text/plain; charset=utf-8", text_body.as_bytes())
    }

    /// Sends a `POST` request with `application/octet-stream` binary payload.
    pub fn post_bytes(&self, path: &str, body: &[u8]) -> Result<Response, Error> {
        self.send("POST", path, "application/octet-stream", body)
    }

    /// Sends a custom HTTP `method`, `path`, `content_type`, and raw `body`.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, Error> {
        let mut stream = TcpStream::connect_timeout(&self.target, self.timeout).map_err(Error::Io)?;
        stream.set_read_timeout(Some(self.timeout)).map_err(Error::Io)?;
        stream.set_write_timeout(Some(self.timeout)).map_err(Error::Io)?;
        stream.set_nodelay(true).map_err(Error::Io)?;

        let host = self.target.to_string();
        write_http_request(
            &mut stream,
            &host,
            method,
            path,
            content_type,
            self.auth_token.as_deref(),
            body,
        )?;
        read_http_response(&mut stream)
    }
}
