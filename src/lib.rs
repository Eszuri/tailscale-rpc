//! Minimal, zero-dependency (`100% std`) request/response library over Tailscale and Wi-Fi/LAN.

pub mod client;
mod crypto;
pub mod discovery;
pub mod error;
mod frame;
pub mod server;
pub mod types;

pub use client::{Client, IntoEndpoint};
pub use discovery::{
    find_peer, is_lan_ip, is_tailscale_ip, is_tailscale_v4, lan_ip, peers, tailscale_ip,
    try_find_peer, try_lan_ip, try_peers, try_tailscale_ip,
};
pub use error::{Error, Result};
pub use frame::{MAX_PAYLOAD_SIZE, MAX_TOKEN_LEN};
pub use server::{BindTarget, DEFAULT_MAX_CONNECTIONS, RunningServer, Server, StatefulServer};
pub use types::{DEFAULT_PORT, Data, Mode, Payload, Peer, Reply, Request, Response};

/// Starts a blocking server on `target` (`9400` port or `"ip:port"`) accepting Wi-Fi/LAN and Tailscale.
pub fn listen<B, F, R>(target: B, handler: F)
where
    B: BindTarget,
    F: Fn(Request) -> R + Send + Sync + 'static,
    R: Reply,
{
    Server::any().listen(target, handler);
}

/// Starts a background server on `target` (`9400` port or `"ip:port"`) accepting Wi-Fi/LAN and Tailscale.
pub fn spawn<B, F, R>(target: B, handler: F) -> RunningServer
where
    B: BindTarget,
    F: Fn(Request) -> R + Send + Sync + 'static,
    R: Reply,
{
    Server::any().spawn(target, handler)
}

/// Sends `data` to `target` (`"ip:port"`, `"device-name:port"`, or `Peer`) and returns [`Response`] without `?`.
pub fn send(target: impl IntoEndpoint, data: impl Payload) -> Response {
    Client::new(target).send(data)
}

/// Fallible version of [`send`] returning `Result<Data, Error>`.
pub fn try_send(target: impl IntoEndpoint, data: impl Payload) -> Result<Data> {
    Client::new(target).try_send(data)
}
