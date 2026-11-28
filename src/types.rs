//! Core types: [`Mode`], [`Peer`], [`Data`], [`Response`], [`Request`], [`Payload`], and [`Reply`].

use std::borrow::Cow;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::ops::Deref;
use std::str::FromStr;

use crate::discovery::{is_lan_ip, is_tailscale_ip};
use crate::error::{Error, Result};

/// Default TCP port (`9400`) used when an endpoint omits `:port`.
pub const DEFAULT_PORT: u16 = 9400;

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
#[derive(Debug, Clone, Default, Eq)]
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

    /// Parses the trimmed UTF-8 text into `T` (e.g. `i32`, `u64`, `f64`, `bool`).
    pub fn parse<T: FromStr>(&self) -> Option<T> {
        self.text().trim().parse().ok()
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

/// Ergonomic reply returned by [`crate::Client::send`] and [`crate::send`] without requiring `?`.
///
/// Prints directly via `println!("{reply}")`, compares directly (`reply == "pong"`, `reply == [1, 2, 3]`),
/// and exposes `.ok()` / `.err()` for non-panicking error checks.
#[derive(Debug)]
pub struct Response {
    data: Data,
    error: Option<Error>,
}

impl Response {
    pub(crate) fn from_result(res: Result<Data>) -> Self {
        match res {
            Ok(data) => Self { data, error: None },
            Err(err) => Self {
                data: Data::default(),
                error: Some(err),
            },
        }
    }

    /// Returns `true` if the request succeeded.
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }

    /// Returns `true` if the request failed.
    pub fn is_err(&self) -> bool {
        self.error.is_some()
    }

    /// Returns the underlying [`Error`] if the request failed.
    pub fn err(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Borrows the reply payload as UTF-8 `&str` (returns `""` if non-UTF-8 or failed).
    pub fn text(&self) -> &str {
        self.data.text()
    }

    /// Parses the trimmed UTF-8 reply into `T` (returns `None` if failed or unparseable).
    pub fn parse<T: FromStr>(&self) -> Option<T> {
        if self.error.is_some() {
            return None;
        }
        self.data.parse()
    }

    /// Borrows raw reply bytes (empty slice if failed).
    pub fn as_bytes(&self) -> &[u8] {
        self.data.as_bytes()
    }

    /// Consumes `self` and returns raw bytes (empty `Vec` if failed).
    pub fn into_bytes(self) -> Vec<u8> {
        self.data.into_bytes()
    }

    /// Converts `self` into a standard `Result<Data, Error>`.
    pub fn into_result(self) -> Result<Data> {
        match self.error {
            Some(e) => Err(e),
            None => Ok(self.data),
        }
    }
}

impl Deref for Response {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data.0
    }
}

impl AsRef<[u8]> for Response {
    fn as_ref(&self) -> &[u8] {
        &self.data.0
    }
}

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.data, f)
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

    /// Parses trimmed UTF-8 request text into `T` (e.g. `i32`, `u64`, `bool`).
    pub fn parse<T: FromStr>(&self) -> Option<T> {
        self.data.parse()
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

impl Deref for Request {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data.0
    }
}

impl AsRef<[u8]> for Request {
    fn as_ref(&self) -> &[u8] {
        &self.data.0
    }
}

impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.data, f)
    }
}

macro_rules! impl_bytes_eq {
    ($lhs:ty, |$s:ident| $check:expr) => {
        impl PartialEq<&str> for $lhs {
            fn eq(&self, other: &&str) -> bool { let $s = self; $check == other.as_bytes() }
        }
        impl PartialEq<str> for $lhs {
            fn eq(&self, other: &str) -> bool { let $s = self; $check == other.as_bytes() }
        }
        impl PartialEq<String> for $lhs {
            fn eq(&self, other: &String) -> bool { let $s = self; $check == other.as_bytes() }
        }
        impl PartialEq<[u8]> for $lhs {
            fn eq(&self, other: &[u8]) -> bool { let $s = self; $check == other }
        }
        impl PartialEq<&[u8]> for $lhs {
            fn eq(&self, other: &&[u8]) -> bool { let $s = self; $check == *other }
        }
        impl PartialEq<Vec<u8>> for $lhs {
            fn eq(&self, other: &Vec<u8>) -> bool { let $s = self; $check == other.as_slice() }
        }
        impl<const N: usize> PartialEq<[u8; N]> for $lhs {
            fn eq(&self, other: &[u8; N]) -> bool { let $s = self; $check == other.as_slice() }
        }
        impl<const N: usize> PartialEq<&[u8; N]> for $lhs {
            fn eq(&self, other: &&[u8; N]) -> bool { let $s = self; $check == other.as_slice() }
        }
    };
}

impl PartialEq for Data {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl_bytes_eq!(Data, |s| s.0.as_slice());
impl_bytes_eq!(Request, |s| s.data.0.as_slice());

impl PartialEq<&str> for Response {
    fn eq(&self, other: &&str) -> bool {
        self.ok() && self.data.0.as_slice() == other.as_bytes()
    }
}
impl PartialEq<String> for Response {
    fn eq(&self, other: &String) -> bool {
        self.ok() && self.data.0.as_slice() == other.as_bytes()
    }
}
impl PartialEq<[u8]> for Response {
    fn eq(&self, other: &[u8]) -> bool {
        self.ok() && self.data.0.as_slice() == other
    }
}
impl PartialEq<&[u8]> for Response {
    fn eq(&self, other: &&[u8]) -> bool {
        self.ok() && self.data.0.as_slice() == *other
    }
}
impl PartialEq<Vec<u8>> for Response {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.ok() && self.data.0.as_slice() == other.as_slice()
    }
}
impl<const N: usize> PartialEq<[u8; N]> for Response {
    fn eq(&self, other: &[u8; N]) -> bool {
        self.ok() && self.data.0.as_slice() == other.as_slice()
    }
}
impl<const N: usize> PartialEq<&[u8; N]> for Response {
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.ok() && self.data.0.as_slice() == other.as_slice()
    }
}

/// Input payload types accepted by [`crate::Client::send`], [`crate::send`], and `.token(...)`.
pub trait Payload {
    /// Borrows `self` as raw bytes.
    fn as_payload(&self) -> &[u8];
}

impl Payload for str {
    fn as_payload(&self) -> &[u8] {
        self.as_bytes()
    }
}
impl Payload for &str {
    fn as_payload(&self) -> &[u8] {
        self.as_bytes()
    }
}
impl Payload for String {
    fn as_payload(&self) -> &[u8] {
        self.as_bytes()
    }
}
impl Payload for &String {
    fn as_payload(&self) -> &[u8] {
        self.as_bytes()
    }
}
impl Payload for [u8] {
    fn as_payload(&self) -> &[u8] {
        self
    }
}
impl Payload for &[u8] {
    fn as_payload(&self) -> &[u8] {
        self
    }
}
impl Payload for Vec<u8> {
    fn as_payload(&self) -> &[u8] {
        self.as_slice()
    }
}
impl Payload for &Vec<u8> {
    fn as_payload(&self) -> &[u8] {
        self.as_slice()
    }
}
impl<const N: usize> Payload for [u8; N] {
    fn as_payload(&self) -> &[u8] {
        self.as_slice()
    }
}
impl<const N: usize> Payload for &[u8; N] {
    fn as_payload(&self) -> &[u8] {
        self.as_slice()
    }
}
impl Payload for Data {
    fn as_payload(&self) -> &[u8] {
        &self.0
    }
}
impl Payload for &Data {
    fn as_payload(&self) -> &[u8] {
        &self.0
    }
}
impl Payload for Request {
    fn as_payload(&self) -> &[u8] {
        &self.data.0
    }
}
impl Payload for &Request {
    fn as_payload(&self) -> &[u8] {
        &self.data.0
    }
}

/// Values that a [`crate::Server`] handler can return directly without conversions.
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
impl Reply for Request {
    fn into_reply(self) -> Vec<u8> {
        self.data.0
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
impl Reply for Cow<'_, str> {
    fn into_reply(self) -> Vec<u8> {
        self.into_owned().into_bytes()
    }
}
impl Reply for Cow<'_, [u8]> {
    fn into_reply(self) -> Vec<u8> {
        self.into_owned()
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
impl<T: Reply> Reply for Option<T> {
    fn into_reply(self) -> Vec<u8> {
        self.map_or_else(Vec::new, Reply::into_reply)
    }
}

macro_rules! impl_display_reply {
    ($($t:ty),+ $(,)?) => {
        $(impl Reply for $t {
            fn into_reply(self) -> Vec<u8> {
                self.to_string().into_bytes()
            }
        })+
    };
}

impl_display_reply!(
    bool, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);
