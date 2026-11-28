# tailscale-rpc

Zero-dependency (`100% std`) Rust connectivity library for peer-to-peer **request/response** communication over **Tailscale** (`100.64.0.0/10` / `fd7a:115c:a1e0::/48`), **local Wi-Fi / LAN**, or **both**.

`tailscale-rpc` handles only **peer discovery, network boundary enforcement, and request/response transport**—leaving data formats, routes, and application logic completely in the developer's hands.

---

## Documentation Index

| Document | Contents |
| :--- | :--- |
| **[Tailscale Setup & Permanent Auth](docs/tailscale-setup-and-permanent-auth.md)** | How to prevent Tailscale's 180-day node key expiry (`Disable key expiry`, `ACL Tags`, `OAuth Clients`), cross-account Node Sharing, permanent app Bearer tokens, and OS always-on setup |
| **[Complete API Reference](docs/api-reference.md)** | Every module, struct, enum, field, method signature, dispatch priority, wire constant, and error variant |
| **[Integration Guides & Patterns](docs/guides-and-patterns.md)** | Wi-Fi → Tailscale auto-failover & retry, shared `Arc<Mutex<T>>` server state, custom binary frames, hostname auto-discovery, and Kotlin / JS / Python client snippets |
| **Rustdoc (`cargo doc --open`)** | Full inline IDE & HTML API documentation across all exported items |

---

## Highlights

- **Zero External Dependencies**: Pure Rust `std`—compiles in ~1 second with no `serde`/`tokio`/`hyper` bloat.
- **Three Network Modes**:
  - `NetworkMode::Tailscale` *(default)* — Binds to local `100.x.y.z` and restricts peers strictly to Tailscale IPs.
  - `NetworkMode::Lan` — Binds to local Wi-Fi/LAN IPv4 for offline same-network communication.
  - `NetworkMode::Any` — Accepts both local Wi-Fi/LAN and Tailscale peers seamlessly.
- **Permanent Authentication**: Supports static non-expiring `.auth_token(...)` at the library layer + permanent Tailscale node keys (`Expiry disabled` / `ACL Tags`).
- **Any Payload & Any Client Language**: Send raw bytes (`Vec<u8>`), UTF-8 text, or JSON. Uses standard HTTP/1.1 framing with CORS headers so Rust, Android (Kotlin/WebView), Swift, Python, Go, or `curl` peers interoperate out of the box.

---

## Installation

```toml
[dependencies]
tailscale-rpc = { git = "https://github.com/YOUR_USERNAME/tailscale-rpc.git" }
```

Or via local path:

```toml
[dependencies]
tailscale-rpc = { path = "../tailscale-rpc" }
```

---

## Quick Start

### 1. Raw Payload Mode (No URLs Required)

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .auth_token("permanent-app-secret")
        .on_request(|req| Response::bytes(req.body.clone()))
        .bind(9400)?
        .spawn();

    let client = Client::new(server.local_addr())
        .auth_token("permanent-app-secret");

    let reply = client.request(b"hello peer")?;
    println!("[{}] {}", reply.status, reply.as_str().unwrap_or(""));
    Ok(())
}
```

### 2. Multi-Route Mode (`GET` / `POST` / JSON / Binary)

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn main() -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Any) // Accept both local Wi-Fi and Tailscale
        .route("/ping", |_req| Response::text("pong"))
        .route("/sync", |req| {
            let body = req.as_str().unwrap_or("{}");
            Response::json(format!(r#"{{"received":true,"data":{body}}}"#))
        })
        .bind(9400)?;

    println!("Listening on {}", server.local_addr());
    server.run_blocking()
}
```

Call from another Rust node:

```rust
use std::time::Duration;
use tailscale_rpc::{Client, Error};

fn main() -> Result<(), Error> {
    let client = Client::connect_addr("100.101.102.103:9400")?
        .timeout(Duration::from_secs(5));

    println!("{}", client.get("/ping")?.as_str().unwrap_or(""));
    println!("{}", client.post_json("/sync", r#"{"seq":1}"#)?.as_str().unwrap_or(""));
    Ok(())
}
```

---

## Making Tailscale Auth Permanent (Summary)

Tailscale user logins expire after **180 days** unless disabled. To keep devices connected permanently:

1. **Manual (Admin Console)**: Open [Tailscale Machines](https://login.tailscale.com/admin/machines) → click **`⋯`** on each device → **Disable key expiry** (`Expiry disabled`).
2. **Automatic (ACL Tags)**: Assign a tag (e.g. `tailscale up --advertise-tags=tag:rpc-node`); tagged nodes have key expiry disabled permanently by default.
3. **App Layer**: Optional `.auth_token("...")` in `tailscale-rpc` is static and never expires.

See **[docs/tailscale-setup-and-permanent-auth.md](docs/tailscale-setup-and-permanent-auth.md)** for full details including OAuth unattended provisioning and cross-account Node Sharing.

---

## Running the Included Example

```bash
cargo run --example basic
```

Generate and browse local HTML API documentation:

```bash
cargo doc --no-deps --open
```

---

## License

MIT
