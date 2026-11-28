//! Request/response connectivity over Tailscale, LAN, or both (`100% std`).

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
