# tailscale-rpc

Zero-dependency Rust library for peer-to-peer **request/response** connectivity over **Tailscale** (`100.64.0.0/10` / `fd7a:115c:a1e0::/48`), **local Wi-Fi / LAN**, or **both**.

`tailscale-rpc` focuses strictly on **transport and peer connectivity** (`100% std`, zero external crates). Application payloads, routing schemas, and business logic remain completely up to the developer.

---

## Table of Contents

1. [Key Features](#key-features)
2. [How It Works](#how-it-works)
3. [Requirements](#requirements)
4. [Installation](#installation)
5. [Quick Start](#quick-start)
6. [Network Modes](#network-modes)
7. [Network & Peer Discovery](#network--peer-discovery)
8. [Server Guide](#server-guide)
9. [Client Guide](#client-guide)
10. [Bidirectional Peer-to-Peer Pattern](#bidirectional-peer-to-peer-pattern)
11. [Cross-Language & Mobile Interoperability](#cross-language--mobile-interoperability)
12. [API Reference](#api-reference)
13. [Wire Protocol & Limits](#wire-protocol--limits)
14. [Error Handling](#error-handling)
15. [License](#license)

---

## Key Features

- **Zero External Dependencies**: Built entirely on the Rust standard library (`std::net`, `std::io`, `std::thread`). Compiles in ~1 second with no transitive crate bloat.
- **Selectable Network Scope**: Choose `NetworkMode::Tailscale` (cross-network Tailnet only), `NetworkMode::Lan` (same Wi-Fi/LAN only), or `NetworkMode::Any` (both local Wi-Fi and Tailscale).
- **Automatic Interface Detection**: Resolves the active local Tailscale IPv4 via the Tailscale CLI when available, with a zero-packet UDP kernel route fallback (`100.100.100.100:80`) for environments without a CLI (such as Android or embedded Linux).
- **Payload Agnostic**: Send and receive raw binary (`Vec<u8>`), UTF-8 text, or JSON—either via named routes (`/sync`, `/status`) or a single raw handler (`on_request`).
- **Cross-Language Compatible**: Uses standard HTTP/1.1 framing with CORS headers over TCP (`TCP_NODELAY`), allowing non-Rust peers (Android Kotlin/Java, WebView `fetch`, Swift, Python, `curl`) to communicate directly with a Rust `Server`.
- **Defense-in-Depth**: Combines Tailscale's WireGuard layer with peer IP range filtering and optional `Bearer` token verification.

---

## How It Works

```text
┌───────────────────────────┐         Tailscale WireGuard Tunnel         ┌───────────────────────────┐
│        Device A           │         (100.64.0.0/10) or Wi-Fi LAN       │        Device B           │
│                           │                                            │                           │
│  tailscale_rpc::Client ───┼───────► Request (bytes / text / JSON) ────►│  tailscale_rpc::Server    │
│                           │◄─────── Response (status + payload) ───────┼─── route / on_request     │
│  tailscale_rpc::Server ◄──┼───────  (optional reverse requests) ───────┼─── tailscale_rpc::Client  │
└───────────────────────────┘                                            └───────────────────────────┘
```

1. **Bind**: `Server` resolves the target interface (`Tailscale`, `Lan`, or `0.0.0.0`) and listens on a TCP port.
2. **Verify Peer**: Incoming connections are checked against the active `NetworkMode` IP range (and optional `Bearer` token).
3. **Dispatch**: Matching `.route("/path", ...)` or catch-all `.on_request(...)` executes synchronously in a worker thread and returns a `Response`.

---

## Requirements

- **Rust**: Edition `2024` (`rustc >= 1.85`)
- **Tailscale** *(when using `NetworkMode::Tailscale`)*: Tailscale installed and connected on participating devices under the same Tailnet (or shared via Tailscale Node Sharing). No port forwarding or firewall NAT configuration is needed.

---

## Installation

Add `tailscale-rpc` to your `Cargo.toml`:

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/Eszuri/tailscale-rpc" }
```

Or from a local directory during development:

```toml
[dependencies]
tailscale-rpc = { path = "../tailscale-rpc" }
```

---

## Quick Start

### 1. Minimal Raw Request / Response (No URLs Needed)

If you just want to send bytes/messages from one device and return a reply from the other:

**Receiver (`Server`):**
```rust
use tailscale_rpc::{Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .on_request(|req| {
            println!("Received {} bytes from {}", req.body.len(), req.remote_addr);
            Response::bytes(req.body.clone())
        })
        .bind(9400)?;

    println!("Listening on {}", server.local_addr());
    server.run_blocking()
}
```

**Sender (`Client`):**
```rust
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::connect_addr("100.101.102.103:9400")?;
    let resp = client.request(b"ping payload")?;
    println!("Status: {}, Reply: {}", resp.status, resp.as_str().unwrap_or(""));
    Ok(())
}
```

---

## Network Modes

Configure how `Server::bind(port)` selects its network interface and filters incoming peers:

| Mode | Bind Address | Accepted Peer IPs | Typical Use Case |
| :--- | :--- | :--- | :--- |
| `NetworkMode::Tailscale` *(default)* | Detected `100.x.y.z` | `100.64.0.0/10`, `fd7a:115c:a1e0::/48` | Cross-network communication strictly over Tailscale |
| `NetworkMode::Lan` | Detected private LAN IPv4 | RFC1918 private LAN, link-local, loopback | Offline / same Wi-Fi router without Tailscale |
| `NetworkMode::Any` | `0.0.0.0` | Tailscale + Private LAN + Loopback | Seamless hybrid access over local Wi-Fi or Tailscale |

```rust
use tailscale_rpc::{NetworkMode, Server};

let tailscale_only = Server::new().mode(NetworkMode::Tailscale);
let wifi_only      = Server::new().mode(NetworkMode::Lan);
let hybrid         = Server::new().mode(NetworkMode::Any);
```

For custom socket binding without automatic peer-range filtering (for example `127.0.0.1:0` in local integration workflows), use `Server::bind_addr(SocketAddr)`.

---

## Network & Peer Discovery

`tailscale-rpc` provides standalone discovery utilities in the crate root:

```rust
use tailscale_rpc::{
    is_lan_ip, is_tailscale_ip, lan_ip, tailscale_ip, tailscale_peers,
};

fn inspect_network() {
    if let Ok(ts) = tailscale_ip() {
        println!("My Tailscale IPv4: {ts}");
        assert!(is_tailscale_ip(ts.into()));
    }

    if let Ok(lan) = lan_ip() {
        println!("My Wi-Fi/LAN IPv4: {lan}");
        assert!(is_lan_ip(lan.into()));
    }

    if let Ok(peers) = tailscale_peers() {
        for peer in peers {
            println!(
                "Peer: {} | IP: {} | OS: {} | Online: {}",
                peer.hostname, peer.ip, peer.os, peer.online
            );
        }
    }
}
```

> **Platform Note**: `tailscale_ip()` works on Desktop (Windows, Linux, macOS) via CLI + UDP route probe, and on mobile/sandboxed OSes (Android/iOS with Tailscale VPN active) via the zero-packet UDP route probe. `tailscale_peers()` requires the `tailscale` CLI on desktop hosts.

---

## Server Guide

### Multi-Route Handling, Query Strings, Headers & Auth Token

```rust
use tailscale_rpc::{Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Any)
        .auth_token("my-shared-secret")
        .route("/health", |_req| {
            Response::json(r#"{"ok":true}"#)
        })
        .route("/echo-text", |req| {
            let text = req.as_str().unwrap_or("");
            Response::text(format!("Method={} Query={} Body={}", req.method, req.query, text))
        })
        .route("/binary", |req| {
            if req.body.is_empty() {
                return Response::error(400, "empty binary payload");
            }
            Response::bytes(req.body.clone()).with_status(200)
        })
        .on_request(|req| {
            Response::error(404, format!("unhandled path: {}", req.path))
        })
        .bind(9400)?;

    println!("Server listening at {}", server.local_addr());
    server.run_blocking()
}
```

### Background Execution & Graceful Shutdown

When embedding `Server` inside a GUI app, Tauri/Electron backend, game loop, or mobile service, use `.spawn()` instead of `.run_blocking()`:

```rust
use tailscale_rpc::{Error, Response, Server};

fn main() -> Result<(), Error> {
    let mut handle = Server::new()
        .route("/ping", |_req| Response::text("pong"))
        .bind(0)? // port 0 lets the OS pick a free port
        .spawn();

    println!("Background server active on {}", handle.local_addr());

    // ... run application work ...

    handle.shutdown(); // Also called automatically when `handle` is dropped
    Ok(())
}
```

---

## Client Guide

`Client` provides helper methods for common payload formats as well as full custom HTTP method control:

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::connect_addr("100.123.153.65:9400")?
        .timeout(Duration::from_secs(5))
        .auth_token("my-shared-secret");

    // 1. GET request
    let r1 = client.get("/health")?;
    println!("Health [{}]: {}", r1.status, r1.as_str().unwrap_or(""));

    // 2. POST UTF-8 text (with query string)
    let r2 = client.post_text("/echo-text?source=desktop", "hello world")?;
    println!("Echo [{}]: {}", r2.status, r2.as_str().unwrap_or(""));

    // 3. POST JSON
    let r3 = client.post_json("/data", r#"{"key":"value"}"#)?;
    println!("JSON status: {}", r3.status);

    // 4. POST binary slice
    let r4 = client.post_bytes("/binary", &[0xDE, 0xAD, 0xBE, 0xEF])?;
    println!("Binary reply len: {}", r4.body.len());

    // 5. Custom method & content-type
    let r5 = client.send("PUT", "/item/1", "application/json", br#"{"updated":true}"#)?;
    println!("PUT status: {}", r5.status);

    Ok(())
}
```

---

## Bidirectional Peer-to-Peer Pattern

Because every device on Tailscale gets a dedicated reachable `100.x.y.z` address, two devices can both send and receive requests at any time by spawning a `Server` on each side and using `Client` to call the peer:

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn run_node(listen_port: u16, peer_addr: &str) -> Result<(), Error> {
    let _listener = Server::new()
        .mode(NetworkMode::Tailscale)
        .route("/event", |req| {
            println!("Incoming event from {}: {}", req.remote_addr, req.as_str().unwrap_or(""));
            Response::json(r#"{"ack":true}"#)
        })
        .bind(listen_port)?
        .spawn();

    let peer = Client::connect_addr(peer_addr)?;
    let reply = peer.post_json("/event", r#"{"type":"sync_ready"}"#)?;
    println!("Peer replied [{}]: {}", reply.status, reply.as_str().unwrap_or(""));
    Ok(())
}
```

---

## Cross-Language & Mobile Interoperability

Because `tailscale-rpc` speaks standard HTTP/1.1 with built-in CORS (`OPTIONS` preflight + `Access-Control-Allow-Origin: *`), non-Rust clients on the same Tailnet or LAN can interact with a Rust `Server` directly without FFI bindings.

### JavaScript / TypeScript / Android WebView / React Native
```javascript
const response = await fetch("http://100.123.153.65:9400/echo-text", {
  method: "POST",
  headers: {
    "Authorization": "Bearer my-shared-secret",
    "Content-Type": "text/plain; charset=utf-8"
  },
  body: "hello from mobile"
});
const text = await response.text();
```

### Kotlin (Android `HttpURLConnection`)
```kotlin
val url = java.net.URL("http://100.123.153.65:9400/health")
val conn = (url.openConnection() as java.net.HttpURLConnection).apply {
    requestMethod = "GET"
    setRequestProperty("Authorization", "Bearer my-shared-secret")
    connectTimeout = 5000
    readTimeout = 5000
}
val body = conn.inputStream.bufferedReader().use { it.readText() }
```

### CLI (`curl`)
```bash
curl -H "Authorization: Bearer my-shared-secret" http://100.123.153.65:9400/health
```

---

## API Reference

### Discovery Functions (`tailscale_rpc::network`)

| Function | Signature | Description |
| :--- | :--- | :--- |
| `tailscale_ip` | `fn() -> Result<Ipv4Addr, Error>` | Detects this device's active `100.64.0.0/10` Tailscale IPv4 address |
| `lan_ip` | `fn() -> Result<Ipv4Addr, Error>` | Detects this device's active private LAN/Wi-Fi IPv4 address |
| `tailscale_peers` | `fn() -> Result<Vec<Peer>, Error>` | Lists peers reported by `tailscale status --json` |
| `is_tailscale_v4` | `fn(Ipv4Addr) -> bool` | Returns `true` if IPv4 is inside `100.64.0.0/10` |
| `is_tailscale_ip` | `fn(IpAddr) -> bool` | Returns `true` for Tailscale IPv4 (`100.64.0.0/10`) or IPv6 (`fd7a:115c:a1e0::/48`) |
| `is_lan_ip` | `fn(IpAddr) -> bool` | Returns `true` for private RFC1918, ULA, or link-local addresses |

### `Server`, `BoundServer`, & `RunningServer`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Server::new` | `fn() -> Server` | Creates a server defaulting to `NetworkMode::Tailscale` |
| `.mode` | `fn(self, NetworkMode) -> Server` | Sets network interface and peer-IP filter mode |
| `.auth_token` | `fn(self, impl Into<String>) -> Server` | Requires `Authorization: Bearer <token>` on requests |
| `.route` | `fn(self, &str, F) -> Server` | Registers a handler for an exact URL path |
| `.on_request` | `fn(self, F) -> Server` | Registers a default/catch-all handler for unmatched paths or raw requests |
| `.bind` | `fn(self, port: u16) -> Result<BoundServer, Error>` | Resolves IP from `NetworkMode` and binds TCP listener |
| `.bind_addr` | `fn(self, SocketAddr) -> Result<BoundServer, Error>` | Binds to an explicit `SocketAddr` without IP-range filtering |
| `BoundServer::local_addr` | `fn(&self) -> SocketAddr` | Returns the bound socket address (useful when `port == 0`) |
| `BoundServer::run_blocking` | `fn(self) -> Result<(), Error>` | Runs the accept loop on the current thread |
| `BoundServer::spawn` | `fn(self) -> RunningServer` | Spawns the accept loop on a background thread |
| `RunningServer::shutdown` | `fn(&mut self)` | Stops the background accept loop cleanly |

### `Client`

| Method | Signature | Description |
| :--- | :--- | :--- |
| `Client::new` | `fn(SocketAddr) -> Client` | Creates a client targeting a `SocketAddr` (`10s` default timeout) |
| `Client::connect_addr` | `fn(&str) -> Result<Client, Error>` | Resolves `"host:port"` or `"ip:port"` into a `Client` |
| `Client::from_ip` | `fn(Ipv4Addr, u16) -> Client` | Creates a client from an `Ipv4Addr` and port |
| `.timeout` | `fn(self, Duration) -> Client` | Sets connect, read, and write socket timeouts |
| `.auth_token` | `fn(self, impl Into<String>) -> Client` | Sends `Authorization: Bearer <token>` header |
| `.request` | `fn(&self, impl AsRef<[u8]>) -> Result<Response, Error>` | Sends raw bytes via `POST /` |
| `.get` | `fn(&self, &str) -> Result<Response, Error>` | Sends a `GET` request to `path` |
| `.post_json` | `fn(&self, &str, &str) -> Result<Response, Error>` | Sends `POST` with `application/json; charset=utf-8` |
| `.post_text` | `fn(&self, &str, &str) -> Result<Response, Error>` | Sends `POST` with `text/plain; charset=utf-8` |
| `.post_bytes` | `fn(&self, &str, &[u8]) -> Result<Response, Error>` | Sends `POST` with `application/octet-stream` |
| `.send` | `fn(&self, &str, &str, &str, &[u8]) -> Result<Response, Error>` | Sends custom HTTP method, path, content-type, and body |

### `Request` & `Response`

- **`Request` fields**: `method: String`, `path: String`, `query: String`, `headers: HashMap<String, String>` *(lowercase keys)*, `body: Vec<u8>`, `remote_addr: SocketAddr`, plus `.as_str() -> Result<&str, Utf8Error>`.
- **`Response` constructors & fields**:
  - `Response::json(impl Into<String>)` (`200`, `application/json; charset=utf-8`)
  - `Response::text(impl Into<String>)` (`200`, `text/plain; charset=utf-8`)
  - `Response::bytes(impl Into<Vec<u8>>)` (`200`, `application/octet-stream`)
  - `Response::error(status: u16, message: impl Into<String>)` (`{"error":"..."}`)
  - `.with_status(u16)` to override HTTP status code
  - Fields: `status: u16`, `content_type: String`, `body: Vec<u8>`, plus `.as_str() -> Result<&str, Utf8Error>`.

---

## Wire Protocol & Limits

- **Framing**: HTTP/1.1 with explicit `Content-Length` and `Connection: close` per exchange.
- **Socket Options**: `TCP_NODELAY` enabled on both client and server sockets for low-latency small messages.
- **Max Payload Size**: `16 MiB` (`16,777,216` bytes) per request or response body to prevent memory exhaustion.
- **Max Header Lines**: `128` header lines per request/response.
- **Server Per-Connection Timeout**: `15s` read / `15s` write timeout.
- **Client Default Timeout**: `10s` connect / read / write timeout (configurable via `Client::timeout`).

---

## Error Handling

All fallible operations return `Result<T, tailscale_rpc::Error>`:

| Variant | Cause |
| :--- | :--- |
| `Error::Io(std::io::Error)` | TCP socket bind, connect, timeout, or read/write failure |
| `Error::InvalidAddress(String)` | Unresolvable `"host:port"` passed to `Client::connect_addr` |
| `Error::Protocol(String)` | Malformed HTTP framing, invalid status/length, or payload `> 16 MiB` |
| `Error::NetworkUnavailable(String)` | Requested Tailscale or LAN interface is offline or not active |
| `Error::UnauthorizedPeer(SocketAddr)` | Peer address is outside the allowed `NetworkMode` range |

---

## License

MIT
