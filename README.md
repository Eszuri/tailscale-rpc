# tailscale-rpc

Zero-dependency (`100% std`) Rust library for request/response communication between devices over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

## Contents

- [Quick Start (Step-by-Step)](#quick-start-step-by-step)
- [Usage Examples](#usage-examples)
  - [1. Raw Bytes Without Routes](#1-raw-bytes-without-routes)
  - [2. Token Authentication](#2-token-authentication)
  - [3. Client Request Methods](#3-client-request-methods)
  - [4. Detect IP & Discover Tailscale Peers](#4-detect-ip--discover-tailscale-peers)
  - [5. Run Server in Background Thread](#5-run-server-in-background-thread)
  - [6. Shared State Across Requests](#6-shared-state-across-requests)
  - [7. Two-Way Communication (Peer-to-Peer)](#7-two-way-communication-peer-to-peer)
  - [8. Wi-Fi to Tailscale Auto-Failover](#8-wi-fi-to-tailscale-auto-failover)
  - [9. Non-Rust Clients (JS, Kotlin, curl)](#9-non-rust-clients-js-kotlin-curl)
- [Network Modes](#network-modes)
- [Permanent Auth Setup](#permanent-auth-setup)
- [API Reference](#api-reference)
- [Protocol & Limits](#protocol--limits)
- [License](#license)

---

## Quick Start (Step-by-Step)

### Step 1: Prepare Network

Choose how your two devices (**Device A** and **Device B**) are connected:
- **Different Networks (Internet / 4G / Different Wi-Fi)**: Install and sign into [Tailscale](https://tailscale.com/download) on both devices.
- **Same Wi-Fi / LAN**: No Tailscale needed (use `NetworkMode::Lan` in Step 3).

### Step 2: Add Dependency

Add `tailscale-rpc` to `Cargo.toml`:

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/Eszuri/tailscale-rpc.git" }
```

### Step 3: Run `Server` on Device A

Create the receiver on **Device A**. It automatically detects Device A's Tailscale IP (`100.x.y.z`) and listens on port `9400`:

```rust
use tailscale_rpc::{Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Tailscale) // Or NetworkMode::Lan / NetworkMode::Any
        .route("/ping", |_req| Response::text("pong"))
        .route("/hello", |req| {
            let name = req.as_str().unwrap_or("guest");
            Response::json(format!(r#"{{"reply":"Hello, {name}!"}}"#))
        })
        .bind(9400)?;

    println!("Listening on {}", server.local_addr());
    server.run_blocking()
}
```

Output on **Device A**:
```text
Listening on 100.101.102.103:9400
```

### Step 4: Send `Request` from Device B

On **Device B**, connect to the address printed on Device A (`100.101.102.103:9400`), send a request, and read the response:

```rust
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::connect_addr("100.101.102.103:9400")?;

    let r1 = client.get("/ping")?;
    println!("[{}] {}", r1.status, r1.as_str().unwrap_or(""));

    let r2 = client.post_text("/hello", "Device B")?;
    println!("[{}] {}", r2.status, r2.as_str().unwrap_or(""));

    Ok(())
}
```

Output on **Device B**:
```text
[200] pong
[200] {"reply":"Hello, Device B!"}
```

---

## Usage Examples

### 1. Raw Bytes Without Routes

Skip URL paths when sending custom binary frames or raw byte buffers:

```rust
// Device A (Server)
let server = Server::new()
    .mode(NetworkMode::Tailscale)
    .on_request(|req| Response::bytes(req.body.clone()))
    .bind(9400)?;
server.run_blocking()?;
```

```rust
// Device B (Client)
let client = Client::connect_addr("100.101.102.103:9400")?;
let res = client.request([0x01, 0x02, 0x03])?;
println!("Received: {:?}", res.body);
```

### 2. Token Authentication

Require a static `Bearer` token so only your application can access the server:

```rust
// Server
let server = Server::new()
    .auth_token("my-app-secret")
    .route("/secure", |_req| Response::text("authorized"))
    .bind(9400)?;
```

```rust
// Client
let client = Client::connect_addr("100.101.102.103:9400")?
    .auth_token("my-app-secret");
let res = client.get("/secure")?; // Without token -> status 401
```

### 3. Client Request Methods

```rust
use std::time::Duration;
use tailscale_rpc::Client;

let client = Client::connect_addr("100.101.102.103:9400")?
    .timeout(Duration::from_secs(5));

let a = client.get("/items?limit=10")?;
let b = client.post_json("/items", r#"{"name":"book"}"#)?;
let c = client.post_text("/note", "plain text")?;
let d = client.post_bytes("/upload", &[10, 20, 30])?;
let e = client.send("DELETE", "/items/1", "text/plain", b"")?;
```

### 4. Detect IP & Discover Tailscale Peers

Find this device's IP or locate online peers automatically without hardcoding IPs:

```rust
use tailscale_rpc::{Client, lan_ip, tailscale_ip, tailscale_peers};

if let Ok(ip) = tailscale_ip() {
    println!("My Tailscale IP: {ip}");
}
if let Ok(ip) = lan_ip() {
    println!("My Wi-Fi/LAN IP: {ip}");
}

if let Ok(peers) = tailscale_peers() {
    for p in peers.into_iter().filter(|p| p.online) {
        println!("Online peer: {} -> {} ({})", p.hostname, p.ip, p.os);
        let client = Client::from_ip(p.ip, 9400);
        let _ = client.get("/ping");
    }
}
```

### 5. Run Server in Background Thread

Use `.spawn()` when your app also runs a UI, CLI loop, or other tasks on the main thread:

```rust
let mut bg_server = Server::new()
    .route("/ping", |_req| Response::text("pong"))
    .bind(0)? // 0 = auto-assign free port
    .spawn();

println!("Running in background at {}", bg_server.local_addr());

// ... do other work ...

bg_server.shutdown(); // Also called automatically when dropped
```

### 6. Shared State Across Requests

Share state safely across concurrent request handlers with `Arc<Mutex<T>>`:

```rust
use std::sync::{Arc, Mutex};
use tailscale_rpc::{Response, Server};

let logs = Arc::new(Mutex::new(Vec::<String>::new()));
let logs_push = Arc::clone(&logs);
let logs_read = Arc::clone(&logs);

let server = Server::new()
    .route("/add", move |req| {
        let entry = req.as_str().unwrap_or("").to_string();
        logs_push.lock().unwrap().push(entry);
        Response::json(r#"{"saved":true}"#)
    })
    .route("/all", move |_req| {
        let items = logs_read.lock().unwrap().join("\n");
        Response::text(items)
    })
    .bind(9400)?;
```

### 7. Two-Way Communication (Peer-to-Peer)

Because both devices have their own IP, running `.spawn()` on both sides lets **Device A call Device B** and **Device B call Device A**:

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn run_node(my_port: u16, peer_addr: &str) -> Result<(), Error> {
    let _inbox = Server::new()
        .mode(NetworkMode::Tailscale)
        .route("/event", |req| {
            println!("From {}: {}", req.remote_addr, req.as_str().unwrap_or(""));
            Response::text("ack")
        })
        .bind(my_port)?
        .spawn();

    let outbox = Client::connect_addr(peer_addr)?;
    let reply = outbox.post_text("/event", "ready")?;
    println!("Peer replied: {}", reply.as_str().unwrap_or(""));
    Ok(())
}
```

### 8. Wi-Fi to Tailscale Auto-Failover

Bind the server to `NetworkMode::Any` (accepts both Wi-Fi and Tailscale). On the client, try fast local Wi-Fi first and fall back to Tailscale when away:

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error, Response};

fn call_with_failover(lan_addr: &str, ts_addr: &str, path: &str) -> Result<Response, Error> {
    if let Ok(lan) = Client::connect_addr(lan_addr) {
        if let Ok(res) = lan.timeout(Duration::from_millis(400)).get(path) {
            return Ok(res);
        }
    }
    Client::connect_addr(ts_addr)?
        .timeout(Duration::from_secs(5))
        .get(path)
}
```

### 9. Non-Rust Clients (JS, Kotlin, curl)

`Server` uses standard HTTP/1.1 with CORS enabled, so non-Rust apps can call it directly.

**JavaScript / WebView / React Native:**
```javascript
const res = await fetch("http://100.101.102.103:9400/hello", {
  method: "POST",
  headers: { "Authorization": "Bearer my-app-secret" },
  body: "Android"
});
console.log(await res.json());
```

**Kotlin (Android):**
```kotlin
val conn = (java.net.URL("http://100.101.102.103:9400/ping").openConnection() as java.net.HttpURLConnection).apply {
    requestMethod = "GET"
    setRequestProperty("Authorization", "Bearer my-app-secret")
    connectTimeout = 5000
    readTimeout = 5000
}
val text = conn.inputStream.bufferedReader().use { it.readText() }
```

**curl:**
```bash
curl -H "Authorization: Bearer my-app-secret" http://100.101.102.103:9400/ping
```

---

## Network Modes

| Mode | Bind IP | Allowed Peer IPs |
| :--- | :--- | :--- |
| `NetworkMode::Tailscale` *(default)* | Local Tailscale IPv4 (`100.x.y.z`) | `100.64.0.0/10`, `fd7a:115c:a1e0::/48` |
| `NetworkMode::Lan` | Local private IPv4 | Private RFC1918, ULA, link-local, loopback |
| `NetworkMode::Any` | `0.0.0.0` | Tailscale + Private LAN + Loopback |

---

## Permanent Auth Setup

- **App Token (`.auth_token`)**: Static and permanent—never expires.
- **Tailscale Login (expires every 180 days by default)**: To make Tailscale login permanent:
  1. Open `https://login.tailscale.com/admin/machines`.
  2. Click **`⋯`** next to each device → select **Disable key expiry**.
  3. Confirm the badge shows **`Expiry disabled`**.
  *(Alternatively, devices registered with `--advertise-tags=tag:...` automatically have key expiry disabled permanently. To connect devices from two different Tailscale accounts, click `⋯` → **Share...**).*

---

## API Reference

### Root Exports (`tailscale_rpc`)

- **Types**: `Server`, `BoundServer`, `RunningServer`, `HandlerFn`, `Client`, `NetworkMode`, `Peer`, `Request`, `Response`, `Error`
- **Functions**: `tailscale_ip`, `lan_ip`, `tailscale_peers`, `is_tailscale_v4`, `is_tailscale_ip`, `is_lan_ip`
- **Constant**: `tailscale_rpc::wire::MAX_BODY_SIZE` (`16 * 1024 * 1024` bytes)

### Discovery (`tailscale_rpc::network`)

| Item | Signature | Description |
| :--- | :--- | :--- |
| `tailscale_ip` | `fn() -> Result<Ipv4Addr, Error>` | Active local `100.64.0.0/10` IPv4 (CLI + UDP `100.100.100.100:80` fallback) |
| `lan_ip` | `fn() -> Result<Ipv4Addr, Error>` | Active local private RFC1918 IPv4 |
| `tailscale_peers` | `fn() -> Result<Vec<Peer>, Error>` | Peers from `tailscale status --json` |
| `is_tailscale_v4` | `fn(Ipv4Addr) -> bool` | Checks `100.64.0.0/10` |
| `is_tailscale_ip` | `fn(IpAddr) -> bool` | Checks `100.64.0.0/10` or `fd7a:115c:a1e0::/48` |
| `is_lan_ip` | `fn(IpAddr) -> bool` | Checks RFC1918, ULA (`fc00::/7`), or link-local |
| `NetworkMode::allows_peer` | `fn(self, IpAddr) -> bool` | Validates peer IP against mode |
| `NetworkMode::resolve_bind_ip` | `fn(self) -> Result<IpAddr, Error>` | Resolves local bind IP for mode |

`Peer` fields: `pub hostname: String`, `pub ip: Ipv4Addr`, `pub os: String`, `pub online: bool`.

### Server (`tailscale_rpc::server`)

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::new` | `fn() -> Server` | Default `NetworkMode::Tailscale`, no token |
| `.mode` | `fn(self, NetworkMode) -> Server` | Sets bind & peer filter mode |
| `.auth_token` | `fn(self, impl Into<String>) -> Server` | Requires `Authorization: Bearer <token>` |
| `.route` | `fn(self, &str, F) -> Server` | Exact path handler (`F: Fn(&Request) -> Response + Send + Sync + 'static`) |
| `.on_request` | `fn(self, F) -> Server` | Catch-all / raw handler when no route matches |
| `.bind` | `fn(self, u16) -> Result<BoundServer, Error>` | Binds mode IP + port (`0` = OS ephemeral port) with peer filter |
| `.bind_addr` | `fn(self, SocketAddr) -> Result<BoundServer, Error>` | Binds explicit address without IP-range filter |
| `BoundServer::local_addr` | `fn(&self) -> SocketAddr` | Bound `IP:port` |
| `BoundServer::run_blocking` | `fn(self) -> Result<(), Error>` | Runs accept loop on current thread |
| `BoundServer::spawn` | `fn(self) -> RunningServer` | Runs accept loop on background thread |
| `RunningServer::local_addr` | `fn(&self) -> SocketAddr` | Bound `IP:port` |
| `RunningServer::shutdown` | `fn(&mut self)` | Stops listener and joins background thread |

**Server Dispatch Order**:
1. Peer IP check (when bound via `.bind(...)`) → `403 Forbidden`
2. `OPTIONS` preflight → `204 No Content`
3. `.auth_token(...)` check (when set) → `401 Unauthorized`
4. Exact `.route(path, ...)` match
5. `.on_request(...)` fallback (when set)
6. `404 Not Found`

### Client (`tailscale_rpc::client`)

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(SocketAddr) -> Client` | Targets `SocketAddr` (`10s` default timeout) |
| `Client::connect_addr` | `fn(&str) -> Result<Client, Error>` | Resolves `"host:port"` or `"ip:port"` |
| `Client::from_ip` | `fn(Ipv4Addr, u16) -> Client` | Targets `Ipv4Addr` and port |
| `.timeout` | `fn(self, Duration) -> Client` | Connect, read, and write timeout |
| `.auth_token` | `fn(self, impl Into<String>) -> Client` | Sends `Authorization: Bearer <token>` |
| `.request` | `fn(&self, impl AsRef<[u8]>) -> Result<Response, Error>` | `POST /` (`application/octet-stream`) |
| `.get` | `fn(&self, &str) -> Result<Response, Error>` | `GET <path>` |
| `.post_json` | `fn(&self, &str, &str) -> Result<Response, Error>` | `POST <path>` (`application/json; charset=utf-8`) |
| `.post_text` | `fn(&self, &str, &str) -> Result<Response, Error>` | `POST <path>` (`text/plain; charset=utf-8`) |
| `.post_bytes` | `fn(&self, &str, &[u8]) -> Result<Response, Error>` | `POST <path>` (`application/octet-stream`) |
| `.send` | `fn(&self, &str, &str, &str, &[u8]) -> Result<Response, Error>` | Custom HTTP method, path, content-type, and body |

### Wire Types (`tailscale_rpc::wire`)

**`Request`**:
- Fields: `method: String`, `path: String`, `query: String`, `headers: HashMap<String, String>` *(lowercase keys)*, `body: Vec<u8>`, `remote_addr: SocketAddr`
- Method: `as_str(&self) -> Result<&str, Utf8Error>`

**`Response`**:
- Fields: `status: u16`, `content_type: String`, `body: Vec<u8>`
- Constructors: `Response::json(impl Into<String>)`, `Response::text(impl Into<String>)`, `Response::bytes(impl Into<Vec<u8>>)`, `Response::error(u16, impl Into<String>)`
- Methods: `with_status(self, u16) -> Response`, `as_str(&self) -> Result<&str, Utf8Error>`

**`Error`**:
- `Error::Io(std::io::Error)` — Socket bind, connect, timeout, or I/O error
- `Error::InvalidAddress(String)` — Unresolvable address passed to `Client::connect_addr`
- `Error::Protocol(String)` — Invalid HTTP framing or payload exceeding `MAX_BODY_SIZE`
- `Error::NetworkUnavailable(String)` — Requested Tailscale or LAN interface is not active
- `Error::UnauthorizedPeer(SocketAddr)` — Disallowed peer socket address

---

## Protocol & Limits

- **Framing**: HTTP/1.1 (`Content-Length`, `Connection: close`, `TCP_NODELAY`)
- **Max Body Size**: `16 MiB` (`16,777,216` bytes)
- **Max Header Lines**: `128`
- **Server Socket Timeout**: `15s` read / `15s` write
- **Client Default Timeout**: `10s` connect / `10s` read / `10s` write

---

## License

MIT
