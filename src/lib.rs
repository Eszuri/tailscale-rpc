//! # tailscale-rpc
//!
//! Zero-dependency (`100% std`) Rust connectivity library for peer-to-peer
//! **request/response** communication over **Tailscale** (`100.64.0.0/10` and
//! `fd7a:115c:a1e0::/48`), **local Wi-Fi / LAN**, or **both**.
//!
//! ## Core Components
//! - [`Server`] — Listens on a Tailscale, LAN, or wildcard interface, enforces peer IP
//!   boundaries and optional Bearer token authentication, and dispatches incoming [`Request`]s.
//! - [`Client`] — Connects to a remote peer address and sends raw bytes, UTF-8 text, JSON,
//!   or custom HTTP method requests, returning a [`Response`].
//! - [`NetworkMode`] — Selects `Tailscale`, `Lan`, or `Any` (hybrid Wi-Fi + Tailscale).
//! - Discovery utilities: [`tailscale_ip`], [`lan_ip`], and [`tailscale_peers`].
//!
//! ## Minimal Example
//! ```rust,no_run
//! use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};
//!
//! fn main() -> Result<(), Error> {
//!     let server = Server::new()
//!         .mode(NetworkMode::Tailscale)
//!         .on_request(|req| Response::bytes(req.body.clone()))
//!         .bind(9400)?
//!         .spawn();
//!
//!     let client = Client::new(server.local_addr());
//!     let reply = client.request(b"ping")?;
//!     assert_eq!(reply.as_str().unwrap_or(""), "ping");
//!     Ok(())
//! }
//! ```

pub mod client;
pub mod network;
pub mod server;
pub mod wire;

pub use client::Client;
pub use network::{
    NetworkMode, Peer, is_lan_ip, is_tailscale_ip, is_tailscale_v4, lan_ip, tailscale_ip,
    tailscale_peers,
};
pub use server::{BoundServer, HandlerFn, RunningServer, Server};
pub use wire::{Error, Request, Response};
