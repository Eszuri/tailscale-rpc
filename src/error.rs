//! Error and result types for `tailscale-rpc`.

use std::fmt;
use std::io;

/// Alias for `std::result::Result<T, Error>`.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors returned by `tailscale-rpc` operations.
#[derive(Debug)]
pub enum Error {
    /// Underlying socket, timeout, or OS CSPRNG failure.
    Io(io::Error),
    /// Target endpoint string could not be resolved to a socket address.
    InvalidAddress(String),
    /// Provided `.token(...)` was empty or exceeded `1024` bytes.
    InvalidToken(&'static str),
    /// Requested local network interface (Tailscale or Wi-Fi/LAN) is not active.
    NetworkUnavailable(String),
    /// No Tailscale peer matched the requested device name.
    PeerNotFound(String),
    /// Multiple Tailscale peers matched a partial device name.
    AmbiguousPeer(String),
    /// Mutual challenge-response authentication failed (wrong or mismatched token).
    Unauthorized,
    /// Sender IP or receiving interface is outside the server's allowed [`crate::Mode`].
    ForbiddenPeer,
    /// Malformed frame header, tampered ciphertext MAC, or payload exceeding limit.
    Protocol(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::InvalidAddress(a) => write!(f, "invalid address: {a}"),
            Self::InvalidToken(m) => write!(f, "invalid token: {m}"),
            Self::NetworkUnavailable(m) => write!(f, "{m}"),
            Self::PeerNotFound(name) => write!(f, "tailscale peer not found: {name}"),
            Self::AmbiguousPeer(msg) => write!(f, "ambiguous tailscale peer: {msg}"),
            Self::Unauthorized => write!(f, "unauthorized peer or token mismatch"),
            Self::ForbiddenPeer => write!(f, "forbidden peer network"),
            Self::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
