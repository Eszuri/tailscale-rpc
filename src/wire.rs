//! Wire types (`Request`, `Response`, `Error`) and HTTP/1.1 TCP framing codec.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};

/// Maximum permitted request or response body size (`16 MiB`).
pub const MAX_BODY_SIZE: usize = 16 * 1024 * 1024;

/// Error type returned by all fallible operations in `tailscale-rpc`.
#[derive(Debug)]
pub enum Error {
    /// Underlying TCP or OS I/O error.
    Io(io::Error),
    /// Provided `"host:port"` string could not be resolved to a socket address.
    InvalidAddress(String),
    /// Malformed HTTP/1.1 framing, status line, headers, or body exceeding [`MAX_BODY_SIZE`].
    Protocol(String),
    /// Requested network interface (Tailscale or private LAN) is offline or unavailable.
    NetworkUnavailable(String),
    /// Peer IP is outside the configured [`crate::NetworkMode`] scope.
    UnauthorizedPeer(SocketAddr),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::InvalidAddress(a) => write!(f, "invalid address: {a}"),
            Self::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Self::NetworkUnavailable(msg) => write!(f, "network unavailable: {msg}"),
            Self::UnauthorizedPeer(addr) => write!(f, "rejected peer: {addr}"),
        }
    }
}

impl std::error::Error for Error {}

/// Incoming peer request delivered to a [`crate::Server`] route or default handler.
#[derive(Debug, Clone)]
pub struct Request {
    /// Uppercase HTTP method (e.g. `"GET"`, `"POST"`, `"PUT"`, `"DELETE"`).
    pub method: String,
    /// Normalized request path without query string (e.g. `"/sync"`).
    pub path: String,
    /// Raw URL query string after `?`, or empty if none.
    pub query: String,
    /// Lowercased header map (e.g. `"content-type"`, `"authorization"`).
    pub headers: HashMap<String, String>,
    /// Raw request payload bytes (up to [`MAX_BODY_SIZE`]).
    pub body: Vec<u8>,
    /// Socket address (`IP:port`) of the connected remote peer.
    pub remote_addr: SocketAddr,
}

impl Request {
    /// Borrows the request body as a UTF-8 string slice.
    pub fn as_str(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }
}

/// Outgoing server reply or incoming client reply.
#[derive(Debug, Clone)]
pub struct Response {
    /// HTTP status code (e.g. `200`, `400`, `401`, `403`, `404`, `500`).
    pub status: u16,
    /// MIME `Content-Type` header value.
    pub content_type: String,
    /// Raw response payload bytes.
    pub body: Vec<u8>,
}

impl Response {
    /// Overrides the HTTP status code while keeping `content_type` and `body`.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    /// Creates a `200 OK` response with `application/json; charset=utf-8`.
    pub fn json(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "application/json; charset=utf-8".into(),
            body: body.into().into_bytes(),
        }
    }

    /// Creates a `200 OK` response with `text/plain; charset=utf-8`.
    pub fn text(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "text/plain; charset=utf-8".into(),
            body: body.into().into_bytes(),
        }
    }

    /// Creates a `200 OK` response with `application/octet-stream`.
    pub fn bytes(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            content_type: "application/octet-stream".into(),
            body: body.into(),
        }
    }

    /// Creates a JSON error response `{"error":"..."}` with the given HTTP status code.
    pub fn error(status: u16, message: impl Into<String>) -> Self {
        let escaped = json_escape(&message.into());
        Self {
            status,
            content_type: "application/json; charset=utf-8".into(),
            body: format!("{{\"error\":\"{escaped}\"}}").into_bytes(),
        }
    }

    /// Borrows the response body as a UTF-8 string slice.
    pub fn as_str(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn read_http_request(stream: &mut TcpStream, remote_addr: SocketAddr) -> Result<Request, Error> {
    let mut reader = BufReader::new(stream);
    let mut start_line = String::new();
    let n = reader.read_line(&mut start_line).map_err(Error::Io)?;
    if n == 0 {
        return Err(Error::Protocol("empty request".into()));
    }
    let mut parts = start_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| Error::Protocol("missing method".into()))?
        .to_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| Error::Protocol("missing request target".into()))?;

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let headers = read_headers(&mut reader)?;
    let len = parse_content_length(&headers)?;
    let mut body = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut body).map_err(Error::Io)?;
    }

    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
        remote_addr,
    })
}

pub(crate) fn write_http_response(stream: &mut TcpStream, resp: &Response) -> Result<(), Error> {
    let reason = status_reason(resp.status);
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nConnection: close\r\n\r\n",
        resp.status,
        reason,
        resp.content_type,
        resp.body.len()
    );
    stream.write_all(header.as_bytes()).map_err(Error::Io)?;
    if !resp.body.is_empty() {
        stream.write_all(&resp.body).map_err(Error::Io)?;
    }
    stream.flush().map_err(Error::Io)
}

pub(crate) fn write_http_request(
    stream: &mut TcpStream,
    host: &str,
    method: &str,
    path: &str,
    content_type: &str,
    token: Option<&str>,
    body: &[u8],
) -> Result<(), Error> {
    let norm_path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let mut header = format!(
        "{method} {norm_path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if !body.is_empty() {
        header.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    if let Some(tok) = token {
        header.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    header.push_str("\r\n");

    stream.write_all(header.as_bytes()).map_err(Error::Io)?;
    if !body.is_empty() {
        stream.write_all(body).map_err(Error::Io)?;
    }
    stream.flush().map_err(Error::Io)
}

pub(crate) fn read_http_response(stream: &mut TcpStream) -> Result<Response, Error> {
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    if reader.read_line(&mut status_line).map_err(Error::Io)? == 0 {
        return Err(Error::Protocol("empty response from peer".into()));
    }
    let mut parts = status_line.split_whitespace();
    let _http_ver = parts.next();
    let status: u16 = parts
        .next()
        .ok_or_else(|| Error::Protocol("missing status code".into()))?
        .parse()
        .map_err(|_| Error::Protocol("invalid status code".into()))?;

    let headers = read_headers(&mut reader)?;
    let content_type = headers
        .get("content-type")
        .cloned()
        .unwrap_or_else(|| "application/octet-stream".into());

    let body = if let Some(raw_len) = headers.get("content-length") {
        let len: usize = raw_len
            .parse()
            .map_err(|_| Error::Protocol("invalid content-length".into()))?;
        if len > MAX_BODY_SIZE {
            return Err(Error::Protocol("response exceeds 16 MiB limit".into()));
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).map_err(Error::Io)?;
        buf
    } else {
        let mut buf = Vec::new();
        reader
            .take(MAX_BODY_SIZE as u64)
            .read_to_end(&mut buf)
            .map_err(Error::Io)?;
        buf
    };

    Ok(Response {
        status,
        content_type,
        body,
    })
}

fn read_headers(reader: &mut BufReader<&mut TcpStream>) -> Result<HashMap<String, String>, Error> {
    let mut headers = HashMap::new();
    for _ in 0..128 {
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(Error::Io)? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return Ok(headers);
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Err(Error::Protocol("header section too large or malformed".into()))
}

fn parse_content_length(headers: &HashMap<String, String>) -> Result<usize, Error> {
    let Some(raw) = headers.get("content-length") else {
        return Ok(0);
    };
    let len: usize = raw
        .parse()
        .map_err(|_| Error::Protocol("invalid content-length".into()))?;
    if len > MAX_BODY_SIZE {
        return Err(Error::Protocol("payload exceeds 16 MiB limit".into()));
    }
    Ok(len)
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Response",
    }
}
