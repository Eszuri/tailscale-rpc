//! Request/response connectivity over Tailscale, LAN, or both (`100% std`).

pub mod client;
pub mod network;
pub mod server;
pub mod wire;

pub use client::{Client, ToEndpoint};
pub use network::{
    NetworkMode, Peer, is_lan_ip, is_tailscale_ip, is_tailscale_v4, lan_ip, tailscale_ip,
    tailscale_peers,
};
pub use server::{BoundServer, HandlerFn, RunningServer, Server, StateServer};
pub use wire::{Error, IntoBody, IntoResponse, Request, Response, json};

/// Starts a blocking Tailscale server on `port` with a single raw/catch-all handler.
pub fn serve<F, R>(port: u16, handler: F) -> Result<(), Error>
where
    F: Fn(&Request) -> R + Send + Sync + 'static,
    R: IntoResponse,
{
    Server::tailscale().on_request(handler).serve(port)
}

/// Sends a raw `POST /` payload to `endpoint` in one call.
pub fn request(endpoint: impl ToEndpoint, body: impl IntoBody) -> Result<Response, Error> {
    Client::new(endpoint).request(body)
}

/// Sends a `GET <path>` request to `endpoint` in one call.
pub fn get(endpoint: impl ToEndpoint, path: &str) -> Result<Response, Error> {
    Client::new(endpoint).get(path)
}

/// Sends a `POST <path>` request with `body` to `endpoint` in one call.
pub fn post(endpoint: impl ToEndpoint, path: &str, body: impl IntoBody) -> Result<Response, Error> {
    Client::new(endpoint).post(path, body)
}
