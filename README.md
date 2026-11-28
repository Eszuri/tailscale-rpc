# tailscale-rpc

Minimal, zero-dependency (`100% std`) Rust library for request/response communication between devices over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

- **Zero boilerplate** — plain `fn main()`, no `-> Result<()>`, no `?`, and no type annotations needed.
- **Zero external dependencies** — fast compile times, pure Rust standard library.
- **Flexible network scope** — Tailscale only, Wi-Fi/LAN only, or automatic Wi-Fi-to-Tailscale fallback.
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

*(For different networks, install and sign into [Tailscale](https://tailscale.com/download) on both devices. On the same Wi-Fi/LAN, Tailscale is optional.)*

### 2. Start a Server (Device A)

```rust
fn main() {
    println!("Tailscale IP: {}", tailscale_rpc::tailscale_ip());

    tailscale_rpc::listen(9400, |req| format!("Hello, {req}!"));
}
```

### 3. Send a Request (Device B)

```rust
fn main() {
    let reply = tailscale_rpc::send("100.100.192.93:9400", "World");
    println!("{reply}"); // Hello, World!
}
```

---

## Usage Examples

### Network Modes

Restrict which network interfaces the server listens on and accepts connections from:

```rust
use tailscale_rpc::Server;

Server::tailscale().listen(9400, |req| format!("Hello, {req}!")); // Tailscale only
Server::lan().listen(9400, |req| format!("Hello, {req}!"));       // Local Wi-Fi / LAN only
Server::any().listen(9400, |req| format!("Hello, {req}!"));       // Both Wi-Fi/LAN and Tailscale
```

### Token Authentication

Protect your server on shared Wi-Fi or shared Tailnets (supports strings and `[u8; 32]` keys):

```rust
use tailscale_rpc::{Client, Server};

// Server
Server::any()
    .token("secret-key")
    .listen(9400, |req| format!("verified: {req}"));

// Client
let reply = Client::new("192.168.1.10:9400")
    .token("secret-key")
    .send("ping");
```

### Multiple Devices on Tailscale

List devices in your Tailscale account with `peers()`, or connect directly by **device name** (no `?` needed):

```rust
use tailscale_rpc::{Client, peers, send};

fn main() {
    for p in peers() {
        println!("{} ({}) - online: {}", p.name, p.ip, p.online);
    }

    // Connect by device name via `send` or `Client::peer`
    let reply = send("realme 14 5G:9400", "ping");
    let reply2 = Client::peer("realme 14 5G", 9400).send("ping");
    println!("{reply} / {reply2}");
}
```

### Dual Connection (Wi-Fi First, Fallback to Tailscale)

Use `Client::dual(lan_addr, tailscale_addr)` to connect over fast local Wi-Fi when on the same network and automatically switch to Tailscale when away:

```rust
use tailscale_rpc::{Client, Server};

// Device A
Server::any().token("secret").listen(9400, |req| format!("ack: {req}"));

// Device B
let client = Client::dual("192.168.1.10:9400", "100.100.192.93:9400").token("secret");
let reply = client.send("status");
```

### Two-Way Communication (Background Server)

```rust
fn main() {
    let mut srv = tailscale_rpc::spawn(9400, |req| {
        println!("From {}: {req}", req.peer);
        "received"
    });

    let reply = tailscale_rpc::send("100.100.192.93:9400", "hello");
    println!("{reply}");

    srv.stop(); // Also stopped automatically when dropped
}
```

### Text, Numbers, JSON, & Raw Bytes

`send` accepts strings and byte arrays (`[1, 2, 3]` without `u8` suffixes). Handlers can directly return strings, numbers, booleans, byte slices/vectors, `Option<T>`, or `()`:

```rust
tailscale_rpc::listen(9400, |req| match req.text() {
    "ping" => "pong".to_string(),
    "info" => r#"{"ok":true}"#.to_string(),
    _ => String::from_utf8_lossy(&req).into_owned(),
});

// Send raw bytes directly
let reply = tailscale_rpc::send("100.100.192.93:9400", [1, 2, 3, 4]);
if reply == [1, 2, 3, 4] {
    println!("Matched {} bytes", reply.len());
}
```

### Built-In Shared State (No `Arc<Mutex>` Needed)

Attach shared mutable state directly with `.state(initial)`:

```rust
use tailscale_rpc::Server;

fn main() {
    Server::any().state(0).listen(9400, |_req, count| {
        *count += 1;
        *count // Numbers implement `Reply` directly
    });
}
```

### Non-Panicking Error Checks & Optional `Result` (`try_*`)

`send` never panics on network errors—check `reply.ok()` / `reply.err()`, or use `try_send` / `try_listen` when you want standard `Result<T, Error>`:

```rust
use tailscale_rpc::{Client, Error};

let client = Client::new("100.100.192.93:9400")
    .token("secret")
    .timeout_secs(5);

// Style 1: Simple check without `Result` or `?`
let reply = client.send("ping");
if reply.ok() {
    println!("Success: {reply}");
} else if let Some(err) = reply.err() {
    eprintln!("Failed: {err}");
}

// Style 2: Explicit `Result` matching via `try_send`
match client.try_send("ping") {
    Ok(data) => println!("Success: {data}"),
    Err(Error::Unauthorized) => eprintln!("Wrong token"),
    Err(e) => eprintln!("Error: {e}"),
}
```

---

## Notes & Troubleshooting

- **Disable Tailscale 180-Day Login Expiry**: Open [Tailscale Machines](https://login.tailscale.com/admin/machines) → click `⋯` on the device → **Disable key expiry**.
- **Default Port (`9400`)**: Omitting `:port` in `Client::new("100.100.192.93")` or `send("realme 14 5G", "hi")` automatically uses `DEFAULT_PORT` (`9400`).
- **Auto-Start at OS Boot**: Use `Server::any().token(...)` (or `tailscale_rpc::listen`) so the server starts even before Tailscale connects.
- **Android / iOS Usage**: `tailscale_ip()`, `lan_ip()`, `Server`, `Client::new`, and `Client::dual` work on mobile. `peers()` and device-name lookup require the desktop Tailscale CLI—use IP addresses directly on mobile.
- **Large Transfers (`> 16 MiB`)**: Single payloads are capped at `MAX_PAYLOAD_SIZE` (`16 MiB`). Split larger data with `data.chunks(4 * 1024 * 1024)`.

---

## API Reference

### Top-Level Functions

| Function | Signature | Description |
| :--- | :--- | :--- |
| `listen` | `fn(port: u16, handler: F)` | Starts a blocking `Mode::Any` server on `port`. |
| `spawn` | `fn(port: u16, handler: F) -> RunningServer` | Starts a background `Mode::Any` server on `port`. |
| `send` | `fn(target: impl IntoEndpoint, data: impl Payload) -> Response` | Sends `data` to `target` and returns `Response` (no `?`). |
| `try_send` | `fn(target: impl IntoEndpoint, data: impl Payload) -> Result<Data>` | Fallible send returning `Result<Data, Error>`. |

### `Server` & `StatefulServer<S>`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::new` | `fn(mode: Mode) -> Server` | Creates a server with the specified `Mode`. |
| `Server::tailscale` | `fn() -> Server` | Creates a Tailscale-only server (`Mode::Tailscale`). |
| `Server::lan` | `fn() -> Server` | Creates a local Wi-Fi/LAN-only server (`Mode::Lan`). |
| `Server::any` | `fn() -> Server` | Creates a dual Wi-Fi/LAN + Tailscale server (`Mode::Any`). |
| `Server::state` | `fn(self, initial: S) -> StatefulServer<S>` | Attaches thread-safe mutable state `(Request, &mut S)` to handlers. |
| `Server::token` | `fn(self, secret: impl Payload) -> Server` | Enables mutual authentication and E2EE with `secret`. |
| `Server::timeout` | `fn(self, timeout: Duration) -> Server` | Sets per-connection I/O timeout (default: `10s`). |
| `Server::timeout_secs` | `fn(self, secs: u64) -> Server` | Sets per-connection timeout in seconds. |
| `Server::timeout_ms` | `fn(self, ms: u64) -> Server` | Sets per-connection timeout in milliseconds. |
| `Server::max_payload` | `fn(self, bytes: usize) -> Server` | Sets max payload size (`1..=16 MiB`, default: `16 MiB`). |
| `Server::max_connections` | `fn(self, limit: usize) -> Server` | Sets max concurrent connections (default: `128`). |
| `Server::listen` | `fn(self, target: impl BindTarget, handler: F)` | Binds a port (`9400`) or address (`"127.0.0.1:0"`) and blocks (no `?`). |
| `Server::spawn` | `fn(self, target: impl BindTarget, handler: F) -> RunningServer` | Binds a port (`9400`) or address (`"127.0.0.1:0"`) in background (no `?`). |
| `Server::try_listen` | `fn(self, target: impl BindTarget, handler: F) -> Result<()>` | Fallible version of `listen`. |
| `Server::try_spawn` | `fn(self, target: impl BindTarget, handler: F) -> Result<RunningServer>` | Fallible version of `spawn`. |
| `Server::listen_addr` / `spawn_addr` | `fn(self, impl ToSocketAddrs, handler: F)` | Explicit `ToSocketAddrs` variants (with `try_listen_addr` / `try_spawn_addr`). |

*(`StatefulServer<S>` provides the same configuration, `listen`, `spawn`, `try_listen`, and `try_spawn` methods with `Fn(Request, &mut S) -> R`.)*

### `RunningServer`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `RunningServer::addr` | `fn(&self) -> SocketAddr` | Bound local `IP:port`. |
| `RunningServer::port` | `fn(&self) -> u16` | Bound local TCP port number. |
| `RunningServer::stop` | `fn(&mut self)` | Stops the background listener (also called automatically on `Drop`). |

### `Client`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(target: impl IntoEndpoint) -> Client` | Targets `"ip:port"`, `"device:port"`, `"ip"`, `"device"`, `(ip, port)`, or `Peer`. |
| `Client::peer` | `fn(device_name: &str, port: u16) -> Client` | Targets a Tailscale device by hostname and port (no `?`). |
| `Client::dual` | `fn(lan: impl IntoEndpoint, ts: impl IntoEndpoint) -> Client` | Tries `lan` (`500ms` timeout), falling back to `ts`. |
| `Client::token` | `fn(self, secret: impl Payload) -> Client` | Sets the secret key/token matching `Server::token`. |
| `Client::timeout` | `fn(self, timeout: Duration) -> Client` | Sets connect and I/O timeout (default: `10s`). |
| `Client::timeout_secs` | `fn(self, secs: u64) -> Client` | Sets timeout in seconds. |
| `Client::timeout_ms` | `fn(self, ms: u64) -> Client` | Sets timeout in milliseconds. |
| `Client::max_payload` | `fn(self, bytes: usize) -> Client` | Sets max accepted payload size (`1..=16 MiB`). |
| `Client::send` | `fn(&self, data: impl Payload) -> Response` | Sends `data` and returns `Response` directly (never panics, no `?`). |
| `Client::try_send` | `fn(&self, data: impl Payload) -> Result<Data>` | Fallible send returning `Result<Data, Error>`. |

### `Response`, `Request`, & `Data`

| Type / Member | Signature | Description |
| :--- | :--- | :--- |
| `Response::ok` / `is_err` | `fn(&self) -> bool` | Checks whether `send` succeeded or failed. |
| `Response::err` | `fn(&self) -> Option<&Error>` | Borrows the `Error` if the request failed. |
| `Response::text` | `fn(&self) -> &str` | UTF-8 reply string (`""` if non-UTF-8 or failed). |
| `Response::parse` | `fn<T: FromStr>(&self) -> Option<T>` | Parses reply text into `T` (e.g. `i32`, `u64`, `bool`). |
| `Response::as_bytes` / `into_bytes` | `&[u8]` / `Vec<u8>` | Raw reply bytes (also `Deref<Target = [u8]>`, `Display`, `PartialEq`). |
| `Response::into_result` | `fn(self) -> Result<Data>` | Converts `Response` into `Result<Data, Error>`. |
| `Request::peer` / `data` | `SocketAddr` / `Data` | Sender address and decrypted payload (`Deref<Target = [u8]>`, `Display`, `PartialEq`). |
| `Request::text` / `parse` | `&str` / `Option<T>` | Borrows UTF-8 text or parses into `T`. |
| `Request::as_bytes` / `into_bytes` | `&[u8]` / `Vec<u8>` | Borrows or consumes raw request bytes. |
| `Data(pub Vec<u8>)` | `Data::new`, `text`, `parse`, `as_bytes`, `into_bytes` | Raw payload container (`Deref<Target = [u8]>`, `Display`, `PartialEq`). |

### Network, Discovery, Traits, & Constants

| Item | Signature / Details | Description |
| :--- | :--- | :--- |
| `tailscale_ip` / `lan_ip` | `fn() -> String` | Active local Tailscale or Wi-Fi/LAN IPv4 string (`""` if offline, no `?`). |
| `peers` / `find_peer` | `fn() -> Vec<Peer>` / `fn(&str) -> Option<Peer>` | Lists Tailscale devices or finds one by name (no `?`). |
| `try_tailscale_ip` / `try_lan_ip` | `fn() -> Result<Ipv4Addr>` | Fallible IP detection returning `Result<Ipv4Addr>`. |
| `try_peers` / `try_find_peer` | `Result<Vec<Peer>>` / `Result<Peer>` | Fallible Tailscale peer discovery. |
| `is_tailscale_ip` / `is_tailscale_v4` / `is_lan_ip` | `fn(...) -> bool` | IP range validation helpers. |
| `Peer` | `name`, `dns_name`, `ip`, `os`, `online` | Tailscale peer device info. |
| `Mode` | `Tailscale`, `Lan`, `Any`, `Mode::allows(ip)` | Server network scope enum. |
| `Payload` | `&str`, `String`, `&[u8]`, `Vec<u8>`, `[u8; N]`, `Data`, `Request` | Accepted input types for `send` and `token`. |
| `Reply` | `()`, `String`, `&str`, `Cow`, `Vec<u8>`, `&[u8]`, `[u8; N]`, `Data`, `Request`, `Option<T>`, `bool`, numbers | Supported handler return types. |
| `IntoEndpoint` | `&str`, `String`, `SocketAddr`, `(ip/host, port)`, `Peer`, `(&Peer, port)` | Accepted target address formats. |
| `DEFAULT_PORT` / `MAX_PAYLOAD_SIZE` | `9400` / `16 MiB` | Default port & maximum payload size (`MAX_TOKEN_LEN = 1024`, `DEFAULT_MAX_CONNECTIONS = 128`). |
| `Error` / `Result<T>` | `Io`, `InvalidAddress`, `InvalidToken`, `NetworkUnavailable`, `PeerNotFound`, `AmbiguousPeer`, `Unauthorized`, `ForbiddenPeer`, `Protocol` | Crate error enum & `Result` alias. |

---

## License

MIT
