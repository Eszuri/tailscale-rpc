# tailscale-rpc

Zero-dependency (`100% std`) Rust library for request/response communication over **Tailscale**, **local Wi-Fi/LAN**, or **both**.

## Contents

- [Installation](#installation)
- [Permanent Auth Setup](#permanent-auth-setup)
- [Quick Start](#quick-start)
- [Network Modes](#network-modes)
- [Discovery](#discovery)
- [Server](#server)
- [Client](#client)
- [Bidirectional Peer-to-Peer](#bidirectional-peer-to-peer)
- [LAN-to-Tailscale Failover](#lan-to-tailscale-failover)
- [Non-Rust Clients](#non-rust-clients)
- [API Reference](#api-reference)
- [Protocol & Limits](#protocol--limits)
- [License](#license)

---

## Installation

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/YOUR_USERNAME/tailscale-rpc.git" }
```

Local path:

```toml
[dependencies]
tailscale-rpc = { path = "../tailscale-rpc" }
```

---

## Permanent Auth Setup

1. **Tailscale Node Auth (default expires in 180 days)**:
   - **Admin Console**: Open `https://login.tailscale.com/admin/machines` → click **`⋯`** on each device → **Disable key expiry** (`Expiry disabled`).
   - **ACL Tag (automatic)**: Register or tag devices with `tag:...` (`tailscale up --advertise-tags=tag:rpc-node`); tagged nodes never expire.
   - **Cross-Account**: Use **Share...** on a machine in the Admin Console to connect devices across different Tailscale accounts.
2. **Application Auth (`.auth_token`)**:
   - Static `Bearer` token checked by `Server` and sent by `Client`. Never expires.

---

## Quick Start

### Raw Payload (No Routes)

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .on_request(|req| Response::bytes(req.body.clone()))
        .bind(9400)?
        .spawn();

    let client = Client::new(server.local_addr());
    let res = client.request(b"ping")?;
    println!("[{}] {}", res.status, res.as_str().unwrap_or(""));
    Ok(())
}
```

### Multi-Route

```rust
use tailscale_rpc::{Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    Server::new()
        .mode(NetworkMode::Any)
        .auth_token("secret-token")
        .route("/ping", |_req| Response::text("pong"))
        .route("/echo", |req| {
            let body = req.as_str().unwrap_or("{}");
            Response::json(format!(r#"{{"data":{body}}}"#))
        })
        .bind(9400)?
        .run_blocking()
}
```

---

## Network Modes

| Variant | Bind IP | Allowed Peer IPs |
| :--- | :--- | :--- |
| `NetworkMode::Tailscale` *(default)* | Local Tailscale IPv4 (`100.x.y.z`) | `100.64.0.0/10`, `fd7a:115c:a1e0::/48` |
| `NetworkMode::Lan` | Local private IPv4 | Private RFC1918, ULA, link-local, loopback |
| `NetworkMode::Any` | `0.0.0.0` | Tailscale + Private LAN + Loopback |

---

## Discovery

```rust
use tailscale_rpc::{is_lan_ip, is_tailscale_ip, lan_ip, tailscale_ip, tailscale_peers};

if let Ok(ip) = tailscale_ip() {
    assert!(is_tailscale_ip(ip.into()));
    println!("Tailscale IP: {ip}");
}

if let Ok(ip) = lan_ip() {
    assert!(is_lan_ip(ip.into()));
    println!("LAN IP: {ip}");
}

if let Ok(peers) = tailscale_peers() {
    for p in peers {
        println!("{} | {} | {} | online={}", p.hostname, p.ip, p.os, p.online);
    }
}
```

- `tailscale_ip()` uses `tailscale ip -4` when available and falls back to a zero-packet UDP route lookup (`100.100.100.100:80`) on platforms without the CLI (e.g. Android).
- `tailscale_peers()` reads `tailscale status --json` via the desktop CLI.

---

## Server

### Shared State & Custom Status

```rust
use std::sync::{Arc, Mutex};
use tailscale_rpc::{Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let counter = Arc::new(Mutex::new(0u64));
    let c = Arc::clone(&counter);

    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .auth_token("secret-token")
        .route("/inc", move |_req| {
            let mut n = c.lock().unwrap();
            *n += 1;
            Response::json(format!(r#"{{"count":{n}}}"#)).with_status(200)
        })
        .on_request(|req| Response::error(404, format!("unknown: {}", req.path)))
        .bind(9400)?;

    server.run_blocking()
}
```

### Background Thread & Shutdown

```rust
let mut running = Server::new()
    .route("/ping", |_req| Response::text("pong"))
    .bind(0)?
    .spawn();

let addr = running.local_addr();
running.shutdown(); // Also stops automatically on Drop
```

---

## Client

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::connect_addr("100.101.102.103:9400")?
        .timeout(Duration::from_secs(5))
        .auth_token("secret-token");

    let r1 = client.get("/ping")?;
    let r2 = client.post_text("/note?id=1", "hello")?;
    let r3 = client.post_json("/echo", r#"{"ok":true}"#)?;
    let r4 = client.post_bytes("/bin", &[1, 2, 3, 4])?;
    let r5 = client.request(b"raw")?;
    let r6 = client.send("PUT", "/item", "application/json", br#"{"v":2}"#)?;

    println!("{} {} {} {} {} {}", r1.status, r2.status, r3.status, r4.status, r5.status, r6.status);
    Ok(())
}
```

---

## Bidirectional Peer-to-Peer

Run a background `Server` on both peers so either side can initiate requests at any time:

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn start_peer(listen_port: u16, remote_peer: &str) -> Result<(), Error> {
    let _srv = Server::new()
        .mode(NetworkMode::Tailscale)
        .route("/msg", |req| Response::text(req.as_str().unwrap_or("")))
        .bind(listen_port)?
        .spawn();

    let client = Client::connect_addr(remote_peer)?;
    let reply = client.post_text("/msg", "hello")?;
    println!("{}", reply.as_str().unwrap_or(""));
    Ok(())
}
```

---

## LAN-to-Tailscale Failover

Bind the server with `NetworkMode::Any`, probe LAN first on the client, and fall back to Tailscale:

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error, Response};

fn call_prefer_lan(lan_addr: &str, ts_addr: &str, path: &str) -> Result<Response, Error> {
    if let Ok(c) = Client::connect_addr(lan_addr) {
        if let Ok(res) = c.timeout(Duration::from_millis(400)).get(path) {
            return Ok(res);
        }
    }
    Client::connect_addr(ts_addr)?
        .timeout(Duration::from_secs(5))
        .get(path)
}
```

---

## Non-Rust Clients

Wire framing is standard HTTP/1.1 with CORS enabled (`Access-Control-Allow-Origin: *`).

### JavaScript / WebView
```javascript
const res = await fetch("http://100.101.102.103:9400/echo", {
  method: "POST",
  headers: {
    "Authorization": "Bearer secret-token",
    "Content-Type": "application/json"
  },
  body: JSON.stringify({ ok: true })
});
const data = await res.json();
```

### Kotlin (Android)
```kotlin
val conn = (java.net.URL("http://100.101.102.103:9400/ping").openConnection() as java.net.HttpURLConnection).apply {
    requestMethod = "GET"
    setRequestProperty("Authorization", "Bearer secret-token")
    connectTimeout = 5000
    readTimeout = 5000
}
val reply = conn.inputStream.bufferedReader().use { it.readText() }
```

### curl
```bash
curl -H "Authorization: Bearer secret-token" http://100.101.102.103:9400/ping
```

---

## API Reference

### Root Exports (`tailscale_rpc`)

- **Types**: `Server`, `BoundServer`, `RunningServer`, `HandlerFn`, `Client`, `NetworkMode`, `Peer`, `Request`, `Response`, `Error`
- **Functions**: `tailscale_ip`, `lan_ip`, `tailscale_peers`, `is_tailscale_v4`, `is_tailscale_ip`, `is_lan_ip`
- **Constant**: `tailscale_rpc::wire::MAX_BODY_SIZE` (`16 * 1024 * 1024` bytes)

### Discovery (`tailscale_rpc::network`)

| Item | Signature | Description |
| :--- | :--- | :--- |
| `tailscale_ip` | `fn() -> Result<Ipv4Addr, Error>` | Active local `100.64.0.0/10` IPv4 |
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
1. Peer IP check (if bound via `.bind(...)`) → `403 Forbidden` on mismatch
2. `OPTIONS` preflight → `204 No Content`
3. `.auth_token(...)` check (if set) → `401 Unauthorized` on mismatch
4. Exact `.route(path, ...)` match
5. `.on_request(...)` fallback (if set)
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
