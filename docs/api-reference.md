# Complete API Reference

Full technical specification of every public module, struct, enum, constant, and function exported by `tailscale-rpc`.

---

## Crate Root Re-exports (`tailscale_rpc`)

```rust
pub use client::Client;
pub use network::{
    NetworkMode, Peer, is_lan_ip, is_tailscale_ip, is_tailscale_v4, lan_ip, tailscale_ip,
    tailscale_peers,
};
pub use server::{BoundServer, HandlerFn, RunningServer, Server};
pub use wire::{Error, Request, Response};
```

Submodules (`tailscale_rpc::client`, `tailscale_rpc::network`, `tailscale_rpc::server`, `tailscale_rpc::wire`) are also publicly accessible—for example `tailscale_rpc::wire::MAX_BODY_SIZE`.

---

## 1. Module `tailscale_rpc::network`

### `enum NetworkMode`

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkMode {
    #[default]
    Tailscale,
    Lan,
    Any,
}
```

- **`NetworkMode::Tailscale`** *(default)*
  - `resolve_bind_ip()` → Calls `tailscale_ip()`, returning this machine's `100.x.y.z` IPv4.
  - `allows_peer(ip)` → `true` iff `is_tailscale_ip(ip)` (`100.64.0.0/10` or `fd7a:115c:a1e0::/48`).
- **`NetworkMode::Lan`**
  - `resolve_bind_ip()` → Calls `lan_ip()`, returning this machine's private RFC1918 IPv4.
  - `allows_peer(ip)` → `true` iff `is_lan_ip(ip) || ip.is_loopback()`.
- **`NetworkMode::Any`**
  - `resolve_bind_ip()` → Returns `0.0.0.0` (`Ipv4Addr::UNSPECIFIED`), listening on all IPv4 interfaces simultaneously.
  - `allows_peer(ip)` → `true` iff `is_tailscale_ip(ip) || is_lan_ip(ip) || ip.is_loopback()`.

---

### `struct Peer`

```rust
#[derive(Debug, Clone)]
pub struct Peer {
    pub hostname: String,
    pub ip: Ipv4Addr,
    pub os: String,
    pub online: bool,
}
```

Returned by `tailscale_peers()`. Represents a peer device registered in the local machine's Tailnet map.

---

### Discovery & Validation Functions

#### `pub fn tailscale_ip() -> Result<Ipv4Addr, Error>`
Resolves the active local Tailscale IPv4 (`100.64.0.0/10`):
1. Executes `tailscale ip -4` (checking `PATH` and standard install paths; uses `CREATE_NO_WINDOW` on Windows so GUI apps never flash a console).
2. If the CLI is absent (e.g., on Android/iOS or minimal containers), binds an ephemeral UDP socket (`0.0.0.0:0`) and calls `connect("100.100.100.100:80")` (zero network packets transmitted) to inspect the kernel's selected source IP.
3. Returns `Err(Error::NetworkUnavailable(_))` if Tailscale is disconnected.

#### `pub fn lan_ip() -> Result<Ipv4Addr, Error>`
Performs a zero-packet UDP kernel route lookup against common gateway/public targets (`192.168.1.1:80`, `10.0.0.1:80`, `1.1.1.1:80`) and returns the first active RFC1918 private local IPv4 address, or `Err(Error::NetworkUnavailable(_))`.

#### `pub fn tailscale_peers() -> Result<Vec<Peer>, Error>`
Invokes `tailscale status --json` and parses each entry's `HostName`, `OS`, `Online` flag, and `100.64.0.0/10` IPv4 address.

#### `pub fn is_tailscale_v4(ip: Ipv4Addr) -> bool`
Checks `100.64.0.0/10` (`octets[0] == 100 && (64..=127).contains(&octets[1])`).

#### `pub fn is_tailscale_ip(ip: IpAddr) -> bool`
Checks `is_tailscale_v4` for IPv4 or prefix `fd7a:115c:a1e0::/48` for IPv6.

#### `pub fn is_lan_ip(ip: IpAddr) -> bool`
Checks RFC1918 private (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or link-local (`169.254.0.0/16`) for IPv4, and Unique Local (`fc00::/7`) or unicast link-local (`fe80::/10`) for IPv6.

---

## 2. Module `tailscale_rpc::server`

### `type HandlerFn`
```rust
pub type HandlerFn = Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static>;
```

### `struct Server`

Builder for configuring network scope, authentication, and request handlers:

- **`Server::new() -> Self`**: Initializes an empty router with `NetworkMode::Tailscale` and no auth token.
- **`.mode(self, mode: NetworkMode) -> Self`**: Sets interface resolution and peer IP filtering mode.
- **`.auth_token(self, token: impl Into<String>) -> Self`**: Requires `Authorization: Bearer <token>` on every request (except CORS `OPTIONS` preflight). Missing or mismatched headers automatically receive `401 Unauthorized`.
- **`.route<F>(self, path: &str, handler: F) -> Self`**: Registers an exact-path handler (`"status"` and `"/status"` normalize identically to `"/status"`). Dispatch priority:
  1. `OPTIONS` preflight → `204 No Content` with CORS headers
  2. Bearer token check (if configured) → `401 Unauthorized` on mismatch
  3. Exact match in `.route(path, ...)`
  4. Catch-all `.on_request(...)` (if configured)
  5. Built-in `404 Not Found` (`{"error":"route not found: ..."}`)
- **`.on_request<F>(self, handler: F) -> Self`**: Registers a catch-all handler for any path not matched by `.route(...)` (including `Client::request(payload)` which sends `POST /`).
- **`.bind(self, port: u16) -> Result<BoundServer, Error>`**: Resolves bind IP via `NetworkMode::resolve_bind_ip()`, binds a `TcpListener`, and enables peer IP filtering for that `NetworkMode`. Pass `port = 0` for an OS-assigned port.
- **`.bind_addr(self, addr: SocketAddr) -> Result<BoundServer, Error>`**: Binds directly to `addr` without automatic IP-range filtering (useful for `127.0.0.1` local testing).

---

### `struct BoundServer`

- **`.local_addr(&self) -> SocketAddr`**: Returns the bound `IP:port`.
- **`.run_blocking(self) -> Result<(), Error>`**: Runs the accept loop on the calling thread. Each accepted connection is handled on a dedicated worker thread with `15s` read/write timeouts and `TCP_NODELAY`. Disallowed peer IPs receive `403 Forbidden`.
- **`.spawn(self) -> RunningServer`**: Moves the accept loop onto a background thread and immediately returns a `RunningServer` handle.

---

### `struct RunningServer`

- **`.local_addr(&self) -> SocketAddr`**: Returns the bound `IP:port`.
- **`.shutdown(&mut self)`**: Sets the atomic stop flag, wakes the blocking `accept()` call with a local probe, and joins the listener thread. Also invoked automatically by `Drop`.

---

## 3. Module `tailscale_rpc::client`

### `struct Client`

Cloneable, thread-safe (`Send + Sync`) stateless client configuration:

- **`Client::new(target: SocketAddr) -> Self`**: Targets `target` with `Duration::from_secs(10)` default timeout.
- **`Client::connect_addr(addr: &str) -> Result<Self, Error>`**: Resolves `"100.x.y.z:9400"`, `"192.168.1.10:9400"`, or Tailscale MagicDNS `"my-pc:9400"` via `ToSocketAddrs`.
- **`Client::from_ip(ip: Ipv4Addr, port: u16) -> Self`**: Convenience constructor from `Ipv4Addr` and port.
- **`.timeout(self, timeout: Duration) -> Self`**: Sets TCP connect, read, and write timeouts.
- **`.auth_token(self, token: impl Into<String>) -> Self`**: Sends `Authorization: Bearer <token>` on every request.
- **`.request(&self, payload: impl AsRef<[u8]>) -> Result<Response, Error>`**: Sends `POST /` with `application/octet-stream`.
- **`.get(&self, path: &str) -> Result<Response, Error>`**: Sends `GET <path>` with empty body.
- **`.post_json(&self, path: &str, json_body: &str) -> Result<Response, Error>`**: Sends `POST <path>` with `application/json; charset=utf-8`.
- **`.post_text(&self, path: &str, text_body: &str) -> Result<Response, Error>`**: Sends `POST <path>` with `text/plain; charset=utf-8`.
- **`.post_bytes(&self, path: &str, body: &[u8]) -> Result<Response, Error>`**: Sends `POST <path>` with `application/octet-stream`.
- **`.send(&self, method: &str, path: &str, content_type: &str, body: &[u8]) -> Result<Response, Error>`**: Low-level method supporting any HTTP verb (`PUT`, `DELETE`, `PATCH`, etc.) and custom MIME type.

---

## 4. Module `tailscale_rpc::wire`

### `pub const MAX_BODY_SIZE: usize = 16 * 1024 * 1024`
Hard `16 MiB` ceiling enforced on incoming request bodies and incoming client response bodies.

### `struct Request`
| Field / Method | Type | Description |
| :--- | :--- | :--- |
| `method` | `String` | Uppercase HTTP verb (`"GET"`, `"POST"`, etc.) |
| `path` | `String` | URL path without query string (always starts with `'/'`) |
| `query` | `String` | Raw query string after `'?'` (empty if absent) |
| `headers` | `HashMap<String, String>` | Lowercase header names mapped to trimmed values |
| `body` | `Vec<u8>` | Raw request payload |
| `remote_addr` | `SocketAddr` | Peer `IP:port` |
| `.as_str(&self)` | `Result<&str, Utf8Error>` | Views `body` as `&str` without copying |

### `struct Response`
| Constructor / Method | Status | Content-Type |
| :--- | :---: | :--- |
| `Response::json(body)` | `200` | `application/json; charset=utf-8` |
| `Response::text(body)` | `200` | `text/plain; charset=utf-8` |
| `Response::bytes(body)` | `200` | `application/octet-stream` |
| `Response::error(status, msg)` | `status` | `application/json; charset=utf-8` (`{"error":"..."}`) |
| `.with_status(code)` | `code` | Preserves existing `content_type` |
| `.as_str(&self)` | — | Views `body` as `Result<&str, Utf8Error>` |

### `enum Error`
Implements `std::fmt::Display`, `std::fmt::Debug`, and `std::error::Error`:
- `Error::Io(std::io::Error)`
- `Error::InvalidAddress(String)`
- `Error::Protocol(String)`
- `Error::NetworkUnavailable(String)`
- `Error::UnauthorizedPeer(SocketAddr)`
