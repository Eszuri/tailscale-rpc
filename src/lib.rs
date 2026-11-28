//! Secure, zero-dependency (`100% std`) request/response library over Tailscale and Wi-Fi/LAN.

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
};
pub use error::{Error, Result};
pub use frame::{MAX_PAYLOAD_SIZE, MAX_TOKEN_LEN};
pub use server::{DEFAULT_MAX_CONNECTIONS, RunningServer, Server};
pub use types::{Data, Mode, Peer, Reply, Request};
