//! Concurrent TCP request/response server with [`NetworkMode`] peer filtering.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::network::NetworkMode;
use crate::wire::{Error, Request, Response, read_http_request, write_http_response};

/// Thread-safe request handler callback signature.
pub type HandlerFn = Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static>;

/// Builder and router for accepting peer requests over Tailscale, LAN, or both.
#[derive(Clone, Default)]
pub struct Server {
    mode: NetworkMode,
    routes: HashMap<String, HandlerFn>,
    default_handler: Option<HandlerFn>,
    auth_token: Option<String>,
}

impl Server {
    /// Creates a new [`Server`] configured with [`NetworkMode::Tailscale`] by default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets which network interface to bind and which peer IP ranges to accept.
    pub fn mode(mut self, mode: NetworkMode) -> Self {
        self.mode = mode;
        self
    }

    /// Enforces permanent static `Authorization: Bearer <token>` authentication on every
    /// non-`OPTIONS` request. Does not expire unless changed by the application.
    pub fn auth_token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Registers a handler function for an exact URL path (e.g. `"/sync"` or `"sync"`).
    pub fn route<F>(mut self, path: &str, handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        let norm = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        self.routes.insert(norm, Arc::new(handler));
        self
    }

    /// Registers a catch-all handler invoked when no exact `.route(...)` matches
    /// (including raw `Client::request(bytes)` calls to `"/"`).
    pub fn on_request<F>(mut self, handler: F) -> Self
    where
        F: Fn(&Request) -> Response + Send + Sync + 'static,
    {
        self.default_handler = Some(Arc::new(handler));
        self
    }

    /// Resolves the local IP from [`NetworkMode`] and binds a TCP listener on `port`
    /// (pass `0` to let the OS assign an available ephemeral port).
    pub fn bind(self, port: u16) -> Result<BoundServer, Error> {
        let mode = self.mode;
        let ip = mode.resolve_bind_ip()?;
        self.bind_exact(SocketAddr::new(ip, port), Some(mode))
    }

    /// Binds to an explicit `SocketAddr` without automatic [`NetworkMode`] IP filtering.
    pub fn bind_addr(self, addr: SocketAddr) -> Result<BoundServer, Error> {
        self.bind_exact(addr, None)
    }

    fn bind_exact(self, addr: SocketAddr, filter: Option<NetworkMode>) -> Result<BoundServer, Error> {
        let listener = TcpListener::bind(addr).map_err(Error::Io)?;
        let local_addr = listener.local_addr().map_err(Error::Io)?;
        Ok(BoundServer {
            listener,
            local_addr,
            filter,
            server: Arc::new(self),
        })
    }

    fn dispatch(&self, req: &Request) -> Response {
        if req.method == "OPTIONS" {
            return Response {
                status: 204,
                content_type: "text/plain".into(),
                body: Vec::new(),
            };
        }
        if let Some(expected) = &self.auth_token {
            let expected_hdr = format!("Bearer {expected}");
            let got = req.headers.get("authorization").map(String::as_str);
            if got != Some(expected_hdr.as_str()) {
                return Response::error(401, "unauthorized");
            }
        }
        if let Some(h) = self.routes.get(&req.path) {
            return h(req);
        }
        if let Some(fb) = &self.default_handler {
            return fb(req);
        }
        Response::error(404, format!("route not found: {}", req.path))
    }
}

/// A [`Server`] bound to a local TCP socket, ready to run either blocking or in the background.
pub struct BoundServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    filter: Option<NetworkMode>,
    server: Arc<Server>,
}

impl BoundServer {
    /// Returns the actual local `IP:port` socket address bound by the listener.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Accepts and serves incoming peer requests on the current thread until an unrecoverable error.
    pub fn run_blocking(self) -> Result<(), Error> {
        let stop = Arc::new(AtomicBool::new(false));
        accept_loop(self.listener, self.server, self.filter, stop)
    }

    /// Spawns the accept loop onto a background thread and returns a [`RunningServer`] handle.
    pub fn spawn(self) -> RunningServer {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let addr = self.local_addr;
        let filter = self.filter;
        let srv = self.server;
        let listener = self.listener;

        let join = thread::spawn(move || {
            let _ = accept_loop(listener, srv, filter, stop_flag);
        });

        RunningServer {
            local_addr: addr,
            stop,
            join: Some(join),
        }
    }
}

/// Handle to a background server started via [`BoundServer::spawn`].
///
/// Automatically stops the listener when dropped or when [`RunningServer::shutdown`] is called.
pub struct RunningServer {
    local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RunningServer {
    /// Returns the local `IP:port` socket address of the running server.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Signals the accept loop to stop and waits for the listener thread to exit.
    pub fn shutdown(&mut self) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(150));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(
    listener: TcpListener,
    server: Arc<Server>,
    filter: Option<NetworkMode>,
    stop: Arc<AtomicBool>,
) -> Result<(), Error> {
    for incoming in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(mut stream) = incoming else {
            continue;
        };
        let Ok(peer) = stream.peer_addr() else {
            continue;
        };
        if let Some(mode) = filter
            && !mode.allows_peer(peer.ip())
        {
            let _ = write_http_response(&mut stream, &Response::error(403, "forbidden network peer"));
            continue;
        }

        let srv = Arc::clone(&server);
        thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
            let _ = stream.set_nodelay(true);
            if let Ok(req) = read_http_request(&mut stream, peer) {
                let resp = srv.dispatch(&req);
                let _ = write_http_response(&mut stream, &resp);
            }
        });
    }
    Ok(())
}
