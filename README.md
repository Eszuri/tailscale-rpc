# tailscale-rpc

Minimal, zero-dependency (`100% std`) Rust library for request/response communication between devices over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

- **Zero external dependencies** — fast compile times, pure Rust standard library.
- **Flexible network scope** — Tailscale only, local Wi-Fi/LAN only, or automatic Wi-Fi-to-Tailscale fallback.
- **Multi-device ready** — list Tailscale peers or connect directly by device name.
- **Encrypted & authenticated** — built-in end-to-end encryption and mutual token authentication.

## Contents

- [Quick Start](#quick-start)
- [Usage Examples](#usage-examples)
- [Notes & Troubleshooting](#notes--troubleshooting)
- [API Reference](#api-reference)
- [License](#license)

---

## Quick Start

### 1. Install

Add `tailscale-rpc` to `Cargo.toml`:

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/Eszuri/tailscale-rpc.git" }
```

*(If connecting across different networks, install and sign into [Tailscale](https://tailscale.com/download) on both devices. On the same Wi-Fi/LAN, Tailscale is optional.)*

### 2. Start a Server (Device A)

```rust
use tailscale_rpc::{Result, Server, tailscale_ip};

fn main() -> Result<()> {
    println!("Listening on {}:9400", tailscale_ip()?);

    Server::tailscale().listen(9400, |req| {
        format!("Hello, {req}!")
    })
}
```

### 3. Send a Request (Device B)

```rust
use tailscale_rpc::{Client, Result};

fn main() -> Result<()> {
    let client = Client::new("100.100.192.93:9400");
    let reply = client.send("World")?;

    println!("{reply}"); // Hello, World!
    Ok(())
}
```

---

## Usage Examples

### Network Modes

Choose which network interfaces the server listens on and accepts connections from:

```rust
Server::tailscale() // Tailscale only (default)
Server::lan()       // Local Wi-Fi / LAN only
Server::any()       // Both local Wi-Fi/LAN and Tailscale
```

### Token Authentication

Protect your server on shared Wi-Fi or shared Tailnets. Both strings and raw key bytes (`[u8; 32]`) are supported:

```rust
// Server
Server::any()
    .token("your-secret-key")
    .listen(9400, |req| format!("verified: {req}"))?;

// Client
let reply = Client::new("192.168.1.10:9400")
    .token("your-secret-key")
    .send("ping")?;
```

### Multiple Devices on Tailscale

List devices in your Tailscale account with `peers()`, or connect to a specific device by its hostname using `Client::peer`:

```rust
use tailscale_rpc::{Client, Result, peers};

fn main() -> Result<()> {
    for p in peers()? {
        println!("{} ({}) - online: {}", p.name, p.ip, p.online);
    }

    let client = Client::peer("realme 14 5G", 9400)?;
    let reply = client.send("ping")?;
    println!("{reply}");
    Ok(())
}
```

### Dual Connection (Wi-Fi First, Fallback to Tailscale)

Use `Server::any()` with `Client::dual(lan_addr, tailscale_addr)` to use fast local Wi-Fi when on the same network and automatically switch to Tailscale when away:

```rust
// Device A
Server::any().token("secret").listen(9400, |req| format!("ack: {req}"))?;

// Device B
let client = Client::dual("192.168.1.10:9400", "100.100.192.93:9400").token("secret");
let reply = client.send("status")?;
```

### Two-Way Communication (Background Server)

Use `spawn` so both devices can send and receive at the same time:

```rust
use tailscale_rpc::{Client, Result, Server};

fn main() -> Result<()> {
    let mut srv = Server::any().spawn(9400, |req| {
        println!("From {}: {req}", req.peer);
        "received"
    })?;

    let reply = Client::new("100.100.192.93:9400").send("hello")?;
    println!("{reply}");

    srv.stop(); // Also stopped automatically when dropped
    Ok(())
}
```

### Text, JSON, & Raw Bytes

`Client::send` accepts text (`&str`, `String`) and raw bytes (`&[u8]`, `Vec<u8>`, `[u8; N]`). Handlers can return text, bytes, `Data`, or `()`:

```rust
Server::any().listen(9400, |req| match req.text() {
    "ping" => "pong".into(),
    "info" => r#"{"ok":true}"#.into(),
    _ => req.into_bytes(), // Echo raw binary payload
})?;
```

### Shared State

Requests are handled concurrently across threads. Wrap shared state in `Arc<Mutex<T>>`:

```rust
use std::sync::{Arc, Mutex};
use tailscale_rpc::{Result, Server};

fn main() -> Result<()> {
    let counter = Arc::new(Mutex::new(0u64));
    let state = Arc::clone(&counter);

    Server::any().listen(9400, move |_| {
        let mut n = state.lock().unwrap();
        *n += 1;
        n.to_string()
    })
}
```

### Timeouts, Limits, & Error Handling

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error, Server};

// Configure server limits
let _srv = Server::any()
    .token("secret")
    .timeout(Duration::from_secs(15))
    .max_payload(256 * 1024)
    .max_connections(64)
    .spawn(9400, |req| req.into_bytes())?;

// Handle client errors
let client = Client::new("100.100.192.93:9400")
    .token("secret")
    .timeout(Duration::from_secs(5));

match client.send("ping") {
    Ok(reply) => println!("Reply: {reply}"),
    Err(Error::Unauthorized) => eprintln!("Authentication failed"),
    Err(Error::ForbiddenPeer) => eprintln!("Peer IP not allowed by server mode"),
    Err(Error::Io(e)) => eprintln!("Network/timeout error: {e}"),
    Err(e) => eprintln!("Error: {e}"),
}
```

---

## Notes & Troubleshooting

- **Disable Tailscale 180-Day Login Expiry**: For unattended PCs or servers, open [Tailscale Machines](https://login.tailscale.com/admin/machines) → click `⋯` on the device → **Disable key expiry**.
- **Auto-Start at OS Boot**: If your app starts before Tailscale finishes connecting, use `Server::any().token(...)` instead of `Server::tailscale()` so the server starts immediately and accepts Tailscale traffic as soon as it connects.
- **Android / iOS Usage**: `tailscale_ip()`, `lan_ip()`, `Server`, `Client::new`, and `Client::dual` all work on mobile. `peers()`, `find_peer()`, and `Client::peer()` require the desktop Tailscale CLI—use IP addresses directly on mobile.
- **Firewall & Port Conflicts**: Allow your chosen TCP port in your OS firewall when using `Server::lan()` or `Server::any()` over Wi-Fi. If a port is busy (`AddrInUse`), pick another port or bind port `0` via `spawn_addr("0.0.0.0:0", ...)`.
- **Large Transfers (`> 16 MiB`)**: A single message is capped at `MAX_PAYLOAD_SIZE` (`16 MiB`). Split larger data into chunks (`data.chunks(4 * 1024 * 1024)`) and send sequentially.

---

## API Reference

### `Server`

Builder and listener for accepting incoming requests (`Default`: `Mode::Tailscale`).

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::new` | `fn(mode: Mode) -> Server` | Creates a server with the specified `Mode`. |
| `Server::tailscale` | `fn() -> Server` | Creates a server bound to Tailscale (`Mode::Tailscale`). |
| `Server::lan` | `fn() -> Server` | Creates a server for local Wi-Fi/LAN (`Mode::Lan`). |
| `Server::any` | `fn() -> Server` | Creates a server accepting both Wi-Fi/LAN and Tailscale (`Mode::Any`). |
| `Server::token` | `fn(self, secret: impl AsRef<[u8]>) -> Server` | Requires clients to authenticate with the matching secret key/token. |
| `Server::timeout` | `fn(self, timeout: Duration) -> Server` | Sets per-connection read/write timeout (default: `10s`). |
| `Server::max_payload` | `fn(self, bytes: usize) -> Server` | Sets max request/response size in bytes (`1..=16 MiB`, default: `16 MiB`). |
| `Server::max_connections` | `fn(self, limit: usize) -> Server` | Sets max concurrent active connections (default: `128`). |
| `Server::listen` | `fn(self, port: u16, handler: F) -> Result<()>` | Binds `port` on the mode interface and serves requests (blocking). |
| `Server::spawn` | `fn(self, port: u16, handler: F) -> Result<RunningServer>` | Binds `port` on the mode interface and runs in a background thread. |
| `Server::listen_addr` | `fn(self, addr: impl ToSocketAddrs, handler: F) -> Result<()>` | Binds a custom socket address and serves requests (blocking). |
| `Server::spawn_addr` | `fn(self, addr: impl ToSocketAddrs, handler: F) -> Result<RunningServer>` | Binds a custom socket address and runs in a background thread. |

*Handler bound for `listen*` and `spawn*`: `F: Fn(Request) -> R + Send + Sync + 'static`, `R: Reply`.*

### `RunningServer`

Handle returned by `Server::spawn` and `Server::spawn_addr`. Automatically stops the background server when dropped.

| Method | Signature | Description |
| :--- | :--- | :--- |
| `RunningServer::addr` | `fn(&self) -> SocketAddr` | Returns the bound local `IP:port` (useful when binding port `0`). |
| `RunningServer::stop` | `fn(&mut self)` | Signals the listener to stop and joins the background thread. |

### `Client`

Request/response client for sending payloads to a peer.

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(target: impl IntoEndpoint) -> Client` | Creates a client targeting `"ip:port"`, `SocketAddr`, or `(ip, port)`. |
| `Client::peer` | `fn(device_name: &str, port: u16) -> Result<Client>` | Resolves a Tailscale device name to its `100.x.y.z:port` endpoint. |
| `Client::dual` | `fn(lan: impl IntoEndpoint, ts: impl IntoEndpoint) -> Client` | Tries `lan` first (`500ms` timeout), falling back to `ts` on connection failure. |
| `Client::token` | `fn(self, secret: impl AsRef<[u8]>) -> Client` | Sets the secret key/token matching `Server::token`. |
| `Client::timeout` | `fn(self, timeout: Duration) -> Client` | Sets connect and read/write timeout (default: `10s`). |
| `Client::max_payload` | `fn(self, bytes: usize) -> Client` | Sets max accepted request/response size (`1..=16 MiB`, default: `16 MiB`). |
| `Client::send` | `fn(&self, data: impl AsRef<[u8]>) -> Result<Data>` | Sends `data` to the peer and returns the `Data` reply. |

### `Mode`

Enum selecting network scope (`#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]`).

| Variant / Method | Signature / Type | Description |
| :--- | :--- | :--- |
| `Mode::Tailscale` | Variant *(default)* | Tailscale IPv4 (`100.64.0.0/10`), Tailscale IPv6 (`fd7a:115c:a1e0::/48`), and loopback. |
| `Mode::Lan` | Variant | Private LAN (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), link-local, and loopback. |
| `Mode::Any` | Variant | Accepts both `Mode::Tailscale` and `Mode::Lan`. |
| `Mode::allows` | `fn(self, ip: IpAddr) -> bool` | Returns `true` if `ip` is permitted by this mode. |

### `Request`

Incoming message passed to a `Server` handler. Implements `Display` and `PartialEq<T: AsRef<[u8]> + ?Sized>`.

| Field / Method | Type / Signature | Description |
| :--- | :--- | :--- |
| `peer` | `pub SocketAddr` | Remote sender's `IP:port`. |
| `data` | `pub Data` | Request payload wrapper. |
| `Request::text` | `fn(&self) -> &str` | Borrows payload as UTF-8 `&str` (returns `""` if non-UTF-8). |
| `Request::as_bytes` | `fn(&self) -> &[u8]` | Borrows raw payload bytes. |
| `Request::into_bytes` | `fn(self) -> Vec<u8>` | Consumes the request and returns the raw `Vec<u8>`. |

### `Data`

Payload wrapper (`pub struct Data(pub Vec<u8>)`) returned by `Client::send` and stored in `Request`. Implements `Deref<Target = [u8]>`, `AsRef<[u8]>`, `From<Data> for Vec<u8>`, `Display`, and `PartialEq<T: AsRef<[u8]> + ?Sized>`.

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Data::new` | `fn(bytes: impl Into<Vec<u8>>) -> Data` | Wraps bytes or a `String` into `Data`. |
| `Data::text` | `fn(&self) -> &str` | Borrows payload as UTF-8 `&str` (returns `""` if non-UTF-8). |
| `Data::as_bytes` | `fn(&self) -> &[u8]` | Borrows raw payload bytes. |
| `Data::into_bytes` | `fn(self) -> Vec<u8>` | Consumes `self` and returns the inner `Vec<u8>`. |

### `Peer`

Tailscale device metadata returned by `peers()` and `find_peer()`.

| Field | Type | Description |
| :--- | :--- | :--- |
| `name` | `pub String` | Device hostname (e.g. `"realme 14 5G"`). |
| `dns_name` | `pub String` | MagicDNS name without trailing dot (e.g. `"realme-14-5g.tailnet.ts.net"`). |
| `ip` | `pub Ipv4Addr` | Tailscale IPv4 address (`100.x.y.z`). |
| `os` | `pub String` | Operating system name (e.g. `"windows"`, `"android"`, `"linux"`). |
| `online` | `pub bool` | `true` if the device is currently online in Tailscale. |

### Network & Discovery Functions

| Function | Signature | Description |
| :--- | :--- | :--- |
| `tailscale_ip` | `fn() -> Result<Ipv4Addr>` | Detects this device's active Tailscale IPv4 address (`100.x.y.z`). |
| `lan_ip` | `fn() -> Result<Ipv4Addr>` | Detects this device's active private Wi-Fi/LAN IPv4 address. |
| `peers` | `fn() -> Result<Vec<Peer>>` | Lists all peer devices registered in the active Tailscale account. |
| `find_peer` | `fn(query: &str) -> Result<Peer>` | Finds a peer by hostname or MagicDNS name (case-insensitive, prefers online). |
| `is_tailscale_v4` | `fn(ip: Ipv4Addr) -> bool` | Returns `true` if `ip` is in `100.64.0.0/10` (excluding `100.100.100.100`). |
| `is_tailscale_ip` | `fn(ip: IpAddr) -> bool` | Returns `true` if `ip` is a Tailscale IPv4 or IPv6 address. |
| `is_lan_ip` | `fn(ip: IpAddr) -> bool` | Returns `true` if `ip` is private LAN, link-local, or loopback. |

### Traits & Constants

| Item | Signature / Value | Description |
| :--- | :--- | :--- |
| `Reply` | `fn into_reply(self) -> Vec<u8>` | Implemented for `()`, `Data`, `Vec<u8>`, `String`, `&String`, `&str`, `&[u8]`, `[u8; N]`, `&[u8; N]`. |
| `IntoEndpoint` | `fn into_endpoint(self) -> String` | Implemented for `&str`, `String`, `&String`, `SocketAddr`, `(Ipv4Addr, u16)`, `(IpAddr, u16)`, `(&str, u16)`. |
| `Result<T>` | `std::result::Result<T, Error>` | Crate result alias. |
| `MAX_PAYLOAD_SIZE` | `16_777_216` (`16 MiB`) | Maximum permitted payload size in bytes. |
| `MAX_TOKEN_LEN` | `1024` | Maximum permitted secret token length in bytes. |
| `DEFAULT_MAX_CONNECTIONS` | `128` | Default concurrent connection limit on `Server`. |

### `Error`

Crate error enum (`impl std::error::Error + Display + From<io::Error>`).

| Variant | Payload | When It Occurs |
| :--- | :--- | :--- |
| `Error::Io` | `std::io::Error` | Connection refused, network unreachable, timeout, or socket I/O error. |
| `Error::InvalidAddress` | `String` | Target endpoint string could not be parsed or resolved. |
| `Error::InvalidToken` | `&'static str` | Provided `.token(...)` is empty (`""`) or exceeds `MAX_TOKEN_LEN` (`1024` bytes). |
| `Error::NetworkUnavailable` | `String` | Local Tailscale or Wi-Fi/LAN interface is disconnected or CLI is unavailable. |
| `Error::PeerNotFound` | `String` | No device in `peers()` matched the given name. |
| `Error::AmbiguousPeer` | `String` | Multiple Tailscale devices matched a partial device name. |
| `Error::Unauthorized` | — | Token mismatch or missing token during peer authentication. |
| `Error::ForbiddenPeer` | — | Sender IP is outside the server's configured `Mode`. |
| `Error::Protocol` | `String` | Invalid frame, failed integrity check, or payload exceeding `max_payload`. |

---

## License

MIT
