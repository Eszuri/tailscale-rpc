# tailscale-rpc

Zero-dependency (`100% std`) Rust library for request/response communication between devices over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

## Contents

- [Quick Start (Step-by-Step)](#quick-start-step-by-step)
- [Usage Examples](#usage-examples)
  - [1. One-Liner Raw Request / Response](#1-one-liner-raw-request--response)
  - [2. Token Authentication](#2-token-authentication)
  - [3. Shared State (Built-In, No `Arc<Mutex>` Needed)](#3-shared-state-built-in-no-arcmutex-needed)
  - [4. Connect by Device Hostname & Peer Discovery](#4-connect-by-device-hostname--peer-discovery)
  - [5. Wi-Fi to Tailscale Auto-Failover](#5-wi-fi-to-tailscale-auto-failover)
  - [6. Background Server & Two-Way Peer-to-Peer](#6-background-server--two-way-peer-to-peer)
  - [7. All Payload Types & Custom Status Codes](#7-all-payload-types--custom-status-codes)
  - [8. Non-Rust Clients (JS, Kotlin, curl)](#8-non-rust-clients-js-kotlin-curl)
- [Network Modes](#network-modes)
- [Permanent Auth Setup](#permanent-auth-setup)
- [API Reference](#api-reference)
- [Protocol & Limits](#protocol--limits)
- [License](#license)

---

## Quick Start (Step-by-Step)

### Step 1: Prepare Network

- **Different Networks (Internet / 4G / Different Wi-Fi)**: Install and sign into [Tailscale](https://tailscale.com/download) on **Device A** and **Device B**.
- **Same Wi-Fi / LAN**: No Tailscale needed (use `Server::lan()` in Step 3).

### Step 2: Add Dependency

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/Eszuri/tailscale-rpc.git" }
```

### Step 3: Start `Server` on Device A

Handlers can return `&str`, `String`, `Vec<u8>`, `(status, body)`, `Result<T, E>`, or `json(...)` directly:

```rust
use tailscale_rpc::{Error, Server, json};

fn main() -> Result<(), Error> {
    Server::tailscale() // Or Server::lan() / Server::any()
        .route("/ping", |_| "pong")
        .route("/hello", |req| json(format!(r#"{{"reply":"Hello, {}!"}}"#, req.text())))
        .serve(9400)
}
```

### Step 4: Send `Request` from Device B

Replace `100.101.102.103` with Device A's IP:

```rust
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::new("100.101.102.103:9400");

    println!("{}", client.get("/ping")?);
    println!("{}", client.post("/hello", "Device B")?);
    Ok(())
}
```

Output on **Device B**:
```text
pong
{"reply":"Hello, Device B!"}
```

---

## Usage Examples

### 1. One-Liner Raw Request / Response

When you do not need URL routes at all:

```rust
// Device A
tailscale_rpc::serve(9400, |req| format!("echo: {}", req.text()))?;
```

```rust
// Device B
let reply = tailscale_rpc::request("100.101.102.103:9400", "hello")?;
println!("{reply}"); // echo: hello
```

One-liner `get` and `post` are also available at the crate root:

```rust
let pong = tailscale_rpc::get("100.101.102.103:9400", "/ping")?;
let resp = tailscale_rpc::post("100.101.102.103:9400", "/hello", "world")?;
```

### 2. Token Authentication

```rust
// Server
Server::tailscale()
    .token("my-secret")
    .route("/data", |_| "authorized")
    .serve(9400)?;
```

```rust
// Client
let res = Client::new("100.101.102.103:9400")
    .token("my-secret")
    .get("/data")?;
```

### 3. Shared State (Built-In, No `Arc<Mutex>` Needed)

Use `.with_state(initial)` to access mutable state directly inside handlers:

```rust
Server::tailscale()
    .with_state(Vec::<String>::new())
    .route("/add", |req, list| {
        list.push(req.text().into());
        "saved"
    })
    .route("/all", |_, list| list.join("\n"))
    .serve(9400)?;
```

### 4. Connect by Device Hostname & Peer Discovery

Connect using the peer's Tailscale machine name without hardcoding its IP:

```rust
use tailscale_rpc::{Client, lan_ip, tailscale_ip, tailscale_peers};

let client = Client::peer("my-desktop", 9400)?;
println!("{}", client.get("/ping")?);

// Optional manual inspection:
println!("Tailscale IP: {:?}", tailscale_ip());
println!("LAN IP: {:?}", lan_ip());
for p in tailscale_peers().unwrap_or_default() {
    println!("{} -> {} (online={})", p.hostname, p.ip, p.online);
}
```

### 5. Wi-Fi to Tailscale Auto-Failover

Run `Server::any()` on the host (accepts both Wi-Fi and Tailscale). On the client, `Client::failover` probes Wi-Fi first (`450ms`) and falls back to Tailscale automatically:

```rust
// Server
Server::any().route("/ping", |_| "pong").serve(9400)?;
```

```rust
// Client
let client = Client::failover(["192.168.1.10:9400", "100.101.102.103:9400"]);
println!("{}", client.get("/ping")?);
```

### 6. Background Server & Two-Way Peer-to-Peer

Use `.start(port)` to run a non-blocking background server so both devices can send and receive simultaneously:

```rust
let mut srv = Server::tailscale()
    .route("/event", |req| format!("ack: {}", req.text()))
    .start(9400)?;

println!("Listening on {}", srv.local_addr());

let reply = Client::new("100.101.102.103:9400").post("/event", "ready")?;
println!("{reply}");

srv.shutdown(); // Also stops automatically on Drop
```

### 7. All Payload Types & Custom Status Codes

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Server, json};

let srv = Server::tailscale()
    .route("/created", |_| (201, "created"))
    .route("/json", |_| json(r#"{"ok":true}"#))
    .route("/bytes", |req| req.body.clone())
    .route("/query", |req| req.query_param("id").unwrap_or("none").to_string())
    .start(0)?;

let client = Client::new(srv.local_addr()).timeout(Duration::from_secs(5));
let r1 = client.get("/created")?;              // r1.status == 201
let r2 = client.json("/json", r#"{"a":1}"#)?;  // Content-Type: application/json
let r3 = client.post("/bytes", [1u8, 2, 3])?;  // r3.body == vec![1, 2, 3]
let r4 = client.get("/query?id=42")?;          // r4.text() == "42"
```

### 8. Non-Rust Clients (JS, Kotlin, curl)

**JavaScript / WebView:**
```javascript
const res = await fetch("http://100.101.102.103:9400/hello", {
  method: "POST",
  headers: { "Authorization": "Bearer my-secret" },
  body: "Android"
});
console.log(await res.json());
```

**Kotlin (Android):**
```kotlin
val conn = (java.net.URL("http://100.101.102.103:9400/ping").openConnection() as java.net.HttpURLConnection).apply {
    requestMethod = "GET"
    setRequestProperty("Authorization", "Bearer my-secret")
}
val reply = conn.inputStream.bufferedReader().use { it.readText() }
```

**curl:**
```bash
curl -H "Authorization: Bearer my-secret" http://100.101.102.103:9400/ping
```

---

## Network Modes

| Constructor / Mode | Bind IP | Allowed Peer IPs |
| :--- | :--- | :--- |
| `Server::tailscale()` / `NetworkMode::Tailscale` | Local Tailscale IPv4 (`100.x.y.z`) | `100.64.0.0/10`, `fd7a:115c:a1e0::/48` |
| `Server::lan()` / `NetworkMode::Lan` | Local private IPv4 | Private RFC1918, ULA, link-local, loopback |
| `Server::any()` / `NetworkMode::Any` | `0.0.0.0` | Tailscale + Private LAN + Loopback |

---

## Permanent Auth Setup

- **App Token (`.token("...")`)**: Permanent—never expires.
- **Tailscale Login (expires every 180 days by default)**:
  1. Open `https://login.tailscale.com/admin/machines`.
  2. Click **`⋯`** next to each device → **Disable key expiry** (`Expiry disabled`).
  *(Devices registered with `--advertise-tags=tag:...` also never expire. Use **Share...** to connect across different Tailscale accounts).*

---

## API Reference

### Top-Level Shortcuts (`tailscale_rpc`)

| Function | Signature | Description |
| :--- | :--- | :--- |
| `serve` | `fn(u16, F) -> Result<(), Error>` | Runs a blocking Tailscale server with one handler |
| `request` | `fn(impl ToEndpoint, impl IntoBody) -> Result<Response, Error>` | One-call `POST /` |
| `get` | `fn(impl ToEndpoint, &str) -> Result<Response, Error>` | One-call `GET <path>` |
| `post` | `fn(impl ToEndpoint, &str, impl IntoBody) -> Result<Response, Error>` | One-call `POST <path>` |
| `json` | `fn(impl Into<String>) -> Response` | Builds a `200` JSON `Response` |

### Discovery (`tailscale_rpc::network`)

| Function | Signature | Description |
| :--- | :--- | :--- |
| `tailscale_ip` | `fn() -> Result<Ipv4Addr, Error>` | Active local `100.64.0.0/10` IPv4 |
| `lan_ip` | `fn() -> Result<Ipv4Addr, Error>` | Active local private RFC1918 IPv4 |
| `tailscale_peers` | `fn() -> Result<Vec<Peer>, Error>` | Peers from `tailscale status --json` |
| `is_tailscale_v4` | `fn(Ipv4Addr) -> bool` | Checks `100.64.0.0/10` |
| `is_tailscale_ip` | `fn(IpAddr) -> bool` | Checks `100.64.0.0/10` or `fd7a:115c:a1e0::/48` |
| `is_lan_ip` | `fn(IpAddr) -> bool` | Checks RFC1918, ULA (`fc00::/7`), or link-local |

`Peer` fields: `hostname: String`, `ip: Ipv4Addr`, `os: String`, `online: bool`.

### Server & StateServer (`tailscale_rpc::server`)

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::tailscale` / `lan` / `any` | `fn() -> Server` | Shortcut constructors per `NetworkMode` |
| `Server::new` | `fn() -> Server` | Default `NetworkMode::Tailscale` |
| `.with_state` | `fn(self, S) -> StateServer<S>` | Managed mutable state (`\|req, state\|` handlers) |
| `.mode` | `fn(self, NetworkMode) -> Self` | Sets bind & peer filter mode |
| `.token` | `fn(self, impl Into<String>) -> Self` | Requires `Authorization: Bearer <token>` |
| `.route` | `fn(self, &str, F) -> Self` | Exact path handler returning `impl IntoResponse` |
| `.on_request` | `fn(self, F) -> Self` | Catch-all / raw handler returning `impl IntoResponse` |
| `.serve` | `fn(self, u16) -> Result<(), Error>` | Binds `port` and runs blocking |
| `.start` | `fn(self, u16) -> Result<RunningServer, Error>` | Binds `port` (`0` = auto) and spawns in background |
| `.bind` | `fn(self, u16) -> Result<BoundServer, Error>` | Binds `port` without starting accept loop yet |
| `.bind_addr` | `fn(self, SocketAddr) -> Result<BoundServer, Error>` | Binds explicit `SocketAddr` without IP filter |
| `RunningServer::local_addr` | `fn(&self) -> SocketAddr` | Bound `IP:port` |
| `RunningServer::shutdown` | `fn(&mut self)` | Stops background listener (also runs on `Drop`) |

**`IntoResponse` Implementations**: `Response`, `&str`, `String`, `Vec<u8>`, `&[u8]`, `[u8; N]`, `()`, `(u16, R)`, `Result<R, E: Display>`.

### Client (`tailscale_rpc::client`)

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(impl ToEndpoint) -> Client` | Targets `"ip:port"`, `SocketAddr`, `(ip, port)`, or `("host", port)` |
| `Client::failover` | `fn(IntoIterator<Item = impl ToEndpoint>) -> Client` | Tries endpoints in order (`450ms` probe before last) |
| `Client::peer` | `fn(&str, u16) -> Result<Client, Error>` | Finds online Tailscale peer by `hostname` |
| `.timeout` | `fn(self, Duration) -> Client` | Connect, read, and write timeout (`10s` default) |
| `.token` | `fn(self, impl Into<String>) -> Client` | Sends `Authorization: Bearer <token>` |
| `.request` | `fn(&self, impl IntoBody) -> Result<Response, Error>` | `POST /` with text or bytes |
| `.get` | `fn(&self, &str) -> Result<Response, Error>` | `GET <path>` |
| `.post` | `fn(&self, &str, impl IntoBody) -> Result<Response, Error>` | `POST <path>` with `&str`, `String`, `&[u8]`, `Vec<u8>`, `[u8; N]` |
| `.json` | `fn(&self, &str, impl AsRef<str>) -> Result<Response, Error>` | `POST <path>` with `application/json` |
| `.send` | `fn(&self, &str, &str, &str, &[u8]) -> Result<Response, Error>` | Custom HTTP method, path, content-type, and body |

### Wire Types (`tailscale_rpc::wire`)

**`Request`**:
- Fields: `method: String`, `path: String`, `query: String`, `headers: HashMap<String, String>`, `body: Vec<u8>`, `remote_addr: SocketAddr`
- Methods: `text(&self) -> &str`, `try_text(&self) -> Result<&str, Utf8Error>`, `header(&self, &str) -> Option<&str>`, `query_param(&self, &str) -> Option<&str>`

**`Response`** *(implements `Display`)*:
- Fields: `status: u16`, `content_type: String`, `body: Vec<u8>`
- Constructors: `json(body)` / `Response::json(body)`, `Response::text_reply(body)`, `Response::bytes(body)`, `Response::error(status, msg)`
- Methods: `text(&self) -> &str`, `try_text(&self) -> Result<&str, Utf8Error>`, `is_ok(&self) -> bool`, `with_status(self, u16) -> Response`

**`Error`**: `Io(io::Error)`, `InvalidAddress(String)`, `Protocol(String)`, `NetworkUnavailable(String)`, `UnauthorizedPeer(SocketAddr)`.

---

## Protocol & Limits

- **Framing**: HTTP/1.1 (`Content-Length`, `Connection: close`, `TCP_NODELAY`, CORS enabled)
- **Max Body Size**: `16 MiB` (`tailscale_rpc::wire::MAX_BODY_SIZE`)
- **Max Header Lines**: `128`
- **Timeouts**: Server `15s` read/write; Client `10s` default (`450ms` failover probe)

---

## License

MIT
