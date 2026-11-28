# tailscale-rpc

Minimal, zero-dependency (`100% std`) Rust library for request/response communication between devices over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

- **Zero boilerplate** — plain `fn main()`, no `-> Result<()>`, no `?`, and no type annotations needed.
- **Zero external dependencies** — fast compile times, pure Rust standard library.
- **Flexible network scope** — Tailscale only, Wi-Fi/LAN only, or automatic Wi-Fi-to-Tailscale fallback.
- **Encrypted & authenticated** — built-in end-to-end encryption and mutual token authentication.

## Contents

- [Quick Start](#quick-start)
- [Usage Examples](#usage-examples)
- [API Reference](#api-reference)
- [License](#license)

---

## Quick Start

### 1. Install

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/Eszuri/tailscale-rpc.git" }
```

> **Important:** For cross-network connections, install and sign into [Tailscale](https://tailscale.com/download) on **both** devices (for permanent unattended access, disable key expiry at `https://login.tailscale.com/admin/machines` → `⋯` → **Disable key expiry**).

### 2. Start a Server (Device A)

```rust
fn main() {
    // Put all setup and println! BEFORE listen()
    println!("Tailscale IP: {}", tailscale_rpc::tailscale_ip());
    println!("Wi-Fi IP:     {}", tailscale_rpc::lan_ip());

    tailscale_rpc::listen(9400, |req| format!("Hello, {req}!"));
}
```

> **Important:** `listen()` **blocks forever**—always place `println!` and initialization **above** `listen()`, or use `spawn()` if code below must continue executing.

### 3. Send a Request (Device B)

```rust
fn main() {
    let reply = tailscale_rpc::send("100.100.192.93:9400", "World");
    if reply.ok() {
        println!("{reply}"); // Hello, World!
    }
}
```

> **Important:** Replace `"100.100.192.93:9400"` with **Device A's actual IP or Tailscale device name** and the **same port** used by Device A (omitting `:port` defaults to `9400`).

---

## Usage Examples

### Network Modes

```rust
use tailscale_rpc::Server;

Server::tailscale().listen(9400, |req| format!("Hello, {req}!")); // Tailscale only
Server::lan().listen(9400, |req| format!("Hello, {req}!"));       // Local Wi-Fi / LAN only
Server::any().listen(9400, |req| format!("Hello, {req}!"));       // Both Wi-Fi/LAN and Tailscale
```

> **Important:**
> - `Server::tailscale()` requires Tailscale to be **actively connected** before starting; use `Server::any()` if the app auto-starts at OS boot before Tailscale connects.
> - Allow your TCP port in the OS firewall when accepting Wi-Fi connections (`Server::lan()` or `Server::any()`).

### Token Authentication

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

> **Important:** **Both** `Server` and `Client` must call `.token(...)` with the **exact same non-empty secret** (`1..=1024` bytes, string or `[u8; 32]`), otherwise requests are rejected (`Unauthorized` / `InvalidToken`).

### Multiple Devices on Tailscale

```rust
use tailscale_rpc::{Client, peers, send};

fn main() {
    for p in peers() {
        println!("{} ({}) - online: {}", p.name, p.ip, p.online);
    }

    let reply = send("realme 14 5G:9400", "ping");
    let reply2 = Client::peer("realme 14 5G", 9400).send("ping");
    println!("{reply} / {reply2}");
}
```

> **Important:**
> - Specify the **full unique device name** when multiple devices in your Tailscale account share a similar prefix.
> - `peers()` and device-name lookup require the desktop Tailscale CLI (Windows/Linux/macOS); on **Android/iOS**, always pass IP addresses (`"100.x.y.z:9400"`).

### Dual Connection (Wi-Fi First, Fallback to Tailscale)

```rust
use tailscale_rpc::{Client, Server};

// Device A (MUST use Server::any())
Server::any().token("secret").listen(9400, |req| format!("ack: {req}"));

// Device B (Wi-Fi/LAN address FIRST, Tailscale address SECOND)
let client = Client::dual("192.168.1.10:9400", "100.100.192.93:9400").token("secret");
let reply = client.send("status");
```

> **Important:** Device A **must** run `Server::any()` (not `Server::tailscale()` or `Server::lan()`), and `Client::dual(lan, tailscale)` **must** list the Wi-Fi/LAN address **first** and Tailscale address **second**.

### Two-Way Communication (Background `spawn`)

```rust
fn main() {
    // Store the handle in a named variable (`_srv`), NEVER `let _ = spawn(...)`
    let mut srv = tailscale_rpc::spawn(9400, |req| {
        println!("From {}: {req}", req.peer);
        "received"
    });

    let reply = tailscale_rpc::send("100.100.192.93:9400", "hello");
    println!("{reply}");

    srv.stop(); // Or keep `main()` alive with `std::thread::park()`
}
```

> **Important:** Bind the returned `RunningServer` to a **named variable** (`let _srv = ...`; writing `let _ = spawn(...)` drops and stops the server immediately), and keep `main()` running for as long as the server must stay online.

### Text, Numbers, JSON, & Raw Bytes

```rust
tailscale_rpc::listen(9400, |req| match req.text() {
    "ping" => "pong".to_string(),
    "info" => r#"{"ok":true}"#.to_string(),
    _ => String::from_utf8_lossy(&req).into_owned(),
});

// Raw bytes (no `u8` suffix needed)
let reply = tailscale_rpc::send("100.100.192.93:9400", [1, 2, 3, 4]);
if reply == [1, 2, 3, 4] {
    println!("Matched {} bytes", reply.len());
}
```

> **Important:**
> - All branches of an `if`/`match` inside a handler must return the **same Rust type** (e.g. all `String` or all `Vec<u8>`).
> - Use `.as_bytes()` instead of `.text()` for raw non-UTF-8 binary data (`.text()` returns `""` on non-UTF-8 bytes).
> - Keep each message `<= 16 MiB` (`MAX_PAYLOAD_SIZE`); split larger data into chunks.

### Built-In Shared State

```rust
use tailscale_rpc::Server;

fn main() {
    Server::any().state(0).listen(9400, |_req, count| {
        *count += 1;
        *count
    });
}
```

> **Important:** Calling `.state(init)` changes the handler closure to **2 arguments** (`|req, state|`) and locks `state` for the duration of the closure—keep handler logic non-blocking.

### Error Checks & Non-Panicking Startup (`try_*`)

```rust
use tailscale_rpc::{Client, Error, Server};

// Use `try_listen` / `try_spawn` when port/network bind errors must not panic
let _srv = Server::any().try_spawn(9400, |req| req).expect("port 9400 busy");

let client = Client::new("100.100.192.93:9400").token("secret").timeout_secs(5);

// Style 1: Check `.ok()` / `.err()` on `Response`
let reply = client.send("ping");
if reply.ok() {
    println!("Success: {reply}");
} else if let Some(err) = reply.err() {
    eprintln!("Failed: {err}");
}

// Style 2: Explicit `Result<Data, Error>` via `try_send`
match client.try_send("ping") {
    Ok(data) => println!("Success: {data}"),
    Err(Error::Unauthorized) => eprintln!("Token mismatch"),
    Err(e) => eprintln!("Error: {e}"),
}
```

> **Important:**
> - `send()` **never panics** on failure (failed requests return an empty `Response` with `reply.ok() == false`)—always check `reply.ok()` before using the reply.
> - `listen()` and `spawn()` **panic** if the port is already in use or Tailscale is offline; use `try_listen()` / `try_spawn()` to handle startup errors as `Result`.

---

## API Reference

### Top-Level Functions

| Function | Signature | Description |
| :--- | :--- | :--- |
| `listen` | `fn(target: impl BindTarget, handler: F)` | Blocking `Mode::Any` server on port (`9400`) or `"ip:port"` *(blocks thread; panics on bind error)*. |
| `spawn` | `fn(target: impl BindTarget, handler: F) -> RunningServer` | Background `Mode::Any` server *(keep returned `RunningServer` alive; panics on bind error)*. |
| `send` | `fn(target: impl IntoEndpoint, data: impl Payload) -> Response` | Sends `data` to `target` and returns `Response` *(never panics; check `.ok()`)*. |
| `try_send` | `fn(target: impl IntoEndpoint, data: impl Payload) -> Result<Data>` | Fallible send returning `Result<Data, Error>`. |

### `Server` & `StatefulServer<S>`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::new` | `fn(mode: Mode) -> Server` | Creates a server with the specified `Mode`. |
| `Server::tailscale` | `fn() -> Server` | Tailscale-only server *(Tailscale must be connected before bind)*. |
| `Server::lan` | `fn() -> Server` | Local Wi-Fi/LAN-only server *(rejects Tailscale IPs)*. |
| `Server::any` | `fn() -> Server` | Accepts both Wi-Fi/LAN and Tailscale *(required for `Client::dual`)*. |
| `Server::state` | `fn(self, initial: S) -> StatefulServer<S>` | Attaches shared mutable state; handler becomes `Fn(Request, &mut S) -> R`. |
| `Server::token` | `fn(self, secret: impl Payload) -> Server` | Requires matching non-empty secret (`1..=1024` bytes) on `Client`. |
| `Server::timeout` | `fn(self, timeout: Duration) -> Server` | Sets per-connection I/O timeout (default: `10s`). |
| `Server::timeout_secs` | `fn(self, secs: u64) -> Server` | Sets per-connection timeout in seconds. |
| `Server::timeout_ms` | `fn(self, ms: u64) -> Server` | Sets per-connection timeout in milliseconds. |
| `Server::max_payload` | `fn(self, bytes: usize) -> Server` | Sets max payload size (`1..=16 MiB`, default: `16 MiB`). |
| `Server::max_connections` | `fn(self, limit: usize) -> Server` | Sets max concurrent connections (default: `128`). |
| `Server::listen` | `fn(self, target: impl BindTarget, handler: F)` | Binds port or `"ip:port"` and blocks forever *(place setup above this call)*. |
| `Server::spawn` | `fn(self, target: impl BindTarget, handler: F) -> RunningServer` | Runs in background *(store handle in a named variable; stops on `Drop`)*. |
| `Server::try_listen` | `fn(self, target: impl BindTarget, handler: F) -> Result<()>` | Non-panicking version of `listen`. |
| `Server::try_spawn` | `fn(self, target: impl BindTarget, handler: F) -> Result<RunningServer>` | Non-panicking version of `spawn`. |
| `Server::listen_addr` / `spawn_addr` | `fn(self, impl ToSocketAddrs, handler: F)` | Explicit `ToSocketAddrs` variants (plus `try_listen_addr` / `try_spawn_addr`). |

### `RunningServer`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `RunningServer::addr` | `fn(&self) -> SocketAddr` | Bound local `IP:port` (useful when binding port `0`). |
| `RunningServer::port` | `fn(&self) -> u16` | Bound local TCP port number. |
| `RunningServer::stop` | `fn(&mut self)` | Stops the background listener *(also called automatically when dropped)*. |

### `Client`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(target: impl IntoEndpoint) -> Client` | Targets `"ip:port"`, `"device:port"`, `"ip"`, `"device"`, `(ip, port)`, or `Peer`. |
| `Client::peer` | `fn(device_name: &str, port: u16) -> Client` | Targets a Tailscale device by name *(desktop OSes with Tailscale CLI only)*. |
| `Client::dual` | `fn(lan: impl IntoEndpoint, ts: impl IntoEndpoint) -> Client` | Tries `lan` first (`500ms`), then `ts` *(pass LAN first, Tailscale second)*. |
| `Client::token` | `fn(self, secret: impl Payload) -> Client` | Sets non-empty secret matching `Server::token`. |
| `Client::timeout` | `fn(self, timeout: Duration) -> Client` | Sets connect and I/O timeout (default: `10s`). |
| `Client::timeout_secs` | `fn(self, secs: u64) -> Client` | Sets timeout in seconds. |
| `Client::timeout_ms` | `fn(self, ms: u64) -> Client` | Sets timeout in milliseconds. |
| `Client::max_payload` | `fn(self, bytes: usize) -> Client` | Sets max accepted payload size (`1..=16 MiB`). |
| `Client::send` | `fn(&self, data: impl Payload) -> Response` | Sends `data` and returns `Response` *(never panics; check `.ok()`)*. |
| `Client::try_send` | `fn(&self, data: impl Payload) -> Result<Data>` | Fallible send returning `Result<Data, Error>`. |

### `Response`, `Request`, & `Data`

| Type / Member | Signature | Description |
| :--- | :--- | :--- |
| `Response::ok` / `is_err` | `fn(&self) -> bool` | `true` if request succeeded / `true` if request failed. |
| `Response::err` | `fn(&self) -> Option<&Error>` | Returns `&Error` when `ok() == false`. |
| `Response::text` | `fn(&self) -> &str` | UTF-8 reply text *(`""` if non-UTF-8 or failed—check `.ok()` first)*. |
| `Response::parse` | `fn<T: FromStr>(&self) -> Option<T>` | Parses reply text into `T` (`None` if failed or invalid). |
| `Response::as_bytes` / `into_bytes` | `&[u8]` / `Vec<u8>` | Raw reply bytes (`Deref<Target = [u8]>`, `Display`, `PartialEq`). |
| `Response::into_result` | `fn(self) -> Result<Data>` | Converts `Response` into `Result<Data, Error>`. |
| `Request::peer` / `data` | `SocketAddr` / `Data` | Authenticated sender `IP:port` and payload (`Deref<Target = [u8]>`, `Display`, `PartialEq`). |
| `Request::text` / `parse` | `&str` / `Option<T>` | UTF-8 text (`""` if binary) or parsed value `T`. |
| `Request::as_bytes` / `into_bytes` | `&[u8]` / `Vec<u8>` | Raw request bytes *(use for non-UTF-8 binary payloads)*. |
| `Data(pub Vec<u8>)` | `Data::new`, `text`, `parse`, `as_bytes`, `into_bytes` | Raw byte container (`Deref<Target = [u8]>`, `Display`, `PartialEq`). |

### Network, Discovery, Traits, & Constants

| Item | Signature / Details | Description |
| :--- | :--- | :--- |
| `tailscale_ip` / `lan_ip` | `fn() -> String` | Active IPv4 string *(`""` empty string when interface is offline)*. |
| `peers` / `find_peer` | `fn() -> Vec<Peer>` / `fn(&str) -> Option<Peer>` | Lists/finds Tailscale peers *(returns empty/`None` if CLI unavailable or ambiguous)*. |
| `try_tailscale_ip` / `try_lan_ip` | `fn() -> Result<Ipv4Addr>` | Fallible IPv4 lookup returning `Result<Ipv4Addr>`. |
| `try_peers` / `try_find_peer` | `Result<Vec<Peer>>` / `Result<Peer>` | Fallible peer discovery *(distinguishes `PeerNotFound` vs `AmbiguousPeer`)*. |
| `is_tailscale_ip` / `is_tailscale_v4` / `is_lan_ip` | `fn(...) -> bool` | IP range validation helpers. |
| `Peer` | `name`, `dns_name`, `ip`, `os`, `online` | Tailscale peer device metadata. |
| `Mode` | `Tailscale`, `Lan`, `Any`, `Mode::allows(ip)` | Network scope enum. |
| `BindTarget` | `u16`, `&str`, `String`, `SocketAddr`, `(ip/host, u16)` | Accepted bind targets for `listen` and `spawn`. |
| `IntoEndpoint` | `&str`, `String`, `SocketAddr`, `(ip/host, u16)`, `Peer`, `(&Peer, u16)` | Accepted destination targets *(defaults to port `9400` if omitted)*. |
| `Payload` | `&str`, `String`, `&[u8]`, `Vec<u8>`, `[u8; N]`, `Data`, `Request` | Accepted input types for `send` and `token`. |
| `Reply` | `()`, `String`, `&str`, `Cow`, `Vec<u8>`, `&[u8]`, `[u8; N]`, `Data`, `Request`, `Option<T>`, `bool`, numbers | Supported handler return types *(all branches must return the same type)*. |
| `DEFAULT_PORT` / `MAX_PAYLOAD_SIZE` | `9400` / `16 MiB` | Default port & hard payload limit (`MAX_TOKEN_LEN = 1024`, `DEFAULT_MAX_CONNECTIONS = 128`). |
| `Error` / `Result<T>` | `Io`, `InvalidAddress`, `InvalidToken`, `NetworkUnavailable`, `PeerNotFound`, `AmbiguousPeer`, `Unauthorized`, `ForbiddenPeer`, `Protocol` | Crate error enum & `Result` alias. |

---

## License

MIT
