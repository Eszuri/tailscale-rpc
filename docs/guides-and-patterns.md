# Integration Guides & Patterns

Practical, copy-pasteable patterns for building applications on top of `tailscale-rpc`.

---

## 1. Smart Client Failover: Prefer Local Wi-Fi, Fallback to Tailscale

If two devices sometimes share the same home/office Wi-Fi (`1–2 ms` latency) and sometimes travel across mobile 4G/5G (`Tailscale`), run the server in `NetworkMode::Any` and let the client try the LAN address with a short timeout before falling back to the Tailscale IP:

### Server (Accepts Both Wi-Fi LAN & Tailscale)
```rust
use tailscale_rpc::{Error, NetworkMode, Response, Server, lan_ip, tailscale_ip};

fn main() -> Result<(), Error> {
    let port = 9400;
    let server = Server::new()
        .mode(NetworkMode::Any)
        .auth_token("app-permanent-key")
        .route("/ping", |_req| Response::text("pong"))
        .bind(port)?;

    println!("Bound on {}", server.local_addr());
    if let Ok(lan) = lan_ip() {
        println!("  LAN endpoint:       {lan}:{port}");
    }
    if let Ok(ts) = tailscale_ip() {
        println!("  Tailscale endpoint: {ts}:{port}");
    }
    server.run_blocking()
}
```

### Client (Fast LAN Probe → Automatic Tailscale Fallback + Retry)
```rust
use std::thread;
use std::time::Duration;
use tailscale_rpc::{Client, Error, Response};

pub struct DualClient {
    lan_addr: Option<String>,
    tailscale_addr: String,
    token: String,
}

impl DualClient {
    pub fn send_with_recovery(&self, path: &str, json: &str) -> Result<Response, Error> {
        // 1. Fast probe over local Wi-Fi (400ms timeout)
        if let Some(lan) = &self.lan_addr {
            if let Ok(c) = Client::connect_addr(lan) {
                let c = c.timeout(Duration::from_millis(400)).auth_token(&self.token);
                if let Ok(resp) = c.post_json(path, json) {
                    return Ok(resp);
                }
            }
        }

        // 2. Fallback to Tailscale with automatic exponential retry
        let mut delay = Duration::from_millis(300);
        let mut last_err = Error::NetworkUnavailable("not attempted".into());

        for _attempt in 0..4 {
            match Client::connect_addr(&self.tailscale_addr) {
                Ok(c) => {
                    let c = c.timeout(Duration::from_secs(6)).auth_token(&self.token);
                    match c.post_json(path, json) {
                        Ok(resp) => return Ok(resp),
                        Err(e) => last_err = e,
                    }
                }
                Err(e) => last_err = e,
            }
            thread::sleep(delay);
            delay = (delay * 2).min(Duration::from_secs(3));
        }
        Err(last_err)
    }
}
```

---

## 2. Sharing Application State Safely Across Handlers

`Server::route` and `Server::on_request` accept any `Send + Sync + 'static` closure, so you can share mutable state across concurrent requests using `Arc<Mutex<T>>` or `Arc<RwLock<T>>`:

```rust
use std::sync::{Arc, Mutex};
use tailscale_rpc::{Error, NetworkMode, Response, Server};

#[derive(Default)]
struct AppState {
    messages: Vec<String>,
}

fn main() -> Result<(), Error> {
    let state = Arc::new(Mutex::new(AppState::default()));

    let push_state = Arc::clone(&state);
    let list_state = Arc::clone(&state);

    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .route("/push", move |req| {
            let msg = req.as_str().unwrap_or("").to_string();
            let mut guard = push_state.lock().unwrap();
            guard.messages.push(msg);
            Response::json(format!(r#"{{"total":{}}}"#, guard.messages.len()))
        })
        .route("/list", move |_req| {
            let guard = list_state.lock().unwrap();
            Response::text(guard.messages.join("\n"))
        })
        .bind(9400)?;

    server.run_blocking()
}
```

---

## 3. Custom Binary Wire Protocol (Zero Overhead)

For custom binary codecs (`bincode`, `prost`/Protobuf, `msgpack`, raw sensor buffers, or encrypted envelopes), skip URL routing altogether with `.on_request` and `Client::request`:

```rust
use tailscale_rpc::{Client, Error, Response, Server};

fn binary_roundtrip() -> Result<(), Error> {
    let srv = Server::new()
        .on_request(|req| {
            if req.body.is_empty() {
                return Response::error(400, "empty frame");
            }
            let opcode = req.body[0];
            let payload = &req.body[1..];
            let mut out = Vec::with_capacity(1 + payload.len());
            out.push(opcode ^ 0xFF);
            out.extend_from_slice(payload);
            Response::bytes(out)
        })
        .bind_addr("127.0.0.1:0".parse().unwrap())?
        .spawn();

    let client = Client::new(srv.local_addr());
    let resp = client.request([0x01, 10, 20, 30])?;
    assert_eq!(resp.body, vec![0xFE, 10, 20, 30]);
    Ok(())
}
```

---

## 4. Auto-Discovering a Peer by Hostname on Your Tailnet

Instead of hardcoding a peer's `100.x.y.z` IP, desktop apps can discover an online peer by hostname (or OS type) using `tailscale_peers()`:

```rust
use tailscale_rpc::{Client, Error, tailscale_peers};

fn connect_to_peer_by_name(target_hostname: &str, port: u16) -> Result<Client, Error> {
    let peers = tailscale_peers()?;
    let found = peers
        .into_iter()
        .find(|p| p.online && p.hostname.eq_ignore_ascii_case(target_hostname))
        .ok_or_else(|| {
            Error::NetworkUnavailable(format!("peer '{target_hostname}' not found or offline"))
        })?;

    Ok(Client::from_ip(found.ip, port))
}
```

*(Alternatively, when Tailscale **MagicDNS** is enabled on your Tailnet, `Client::connect_addr("device-hostname:9400")` resolves the hostname directly through OS DNS).*

---

## 5. Calling a Rust `Server` from Non-Rust Clients

### Android (Kotlin with Coroutines + `HttpURLConnection`)
```kotlin
suspend fun callRustPeer(ip: String, port: Int, token: String, payload: String): String =
    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
        val url = java.net.URL("http://$ip:$port/push")
        val conn = (url.openConnection() as java.net.HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 5000
            readTimeout = 5000
            setRequestProperty("Authorization", "Bearer $token")
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
        }
        conn.outputStream.use { it.write(payload.toByteArray(Charsets.UTF_8)) }
        val stream = if (conn.responseCode in 200..299) conn.inputStream else conn.errorStream
        stream.bufferedReader().use { it.readText() }
    }
```

### Browser / Android WebView / Electron / Tauri (`fetch`)
```javascript
async function requestPeer(peerHostPort, path, data, token) {
  const res = await fetch(`http://${peerHostPort}${path}`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      ...(token ? { "Authorization": `Bearer ${token}` } : {})
    },
    body: JSON.stringify(data)
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
  return res.json();
}
```

### Python (`urllib` — Zero Dependencies)
```python
import urllib.request

req = urllib.request.Request(
    "http://100.123.153.65:9400/push",
    data=b'{"event":"ping"}',
    headers={
        "Authorization": "Bearer app-permanent-key",
        "Content-Type": "application/json",
    },
    method="POST",
)
with urllib.request.urlopen(req, timeout=5) as resp:
    print(resp.status, resp.read().decode("utf-8"))
```
