//! Concurrent TCP server with [`IntoResponse`] handlers and built-in state management.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::network::NetworkMode;
use crate::wire::{Error, IntoResponse, Request, Response, read_http_request, write_http_response};

/// Thread-safe stateless request handler callback signature.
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
    /// Creates a new [`Server`] defaulting to [`NetworkMode::Tailscale`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`Server`] pre-configured with [`NetworkMode::Tailscale`].
    pub fn tailscale() -> Self {
        Self::new().mode(NetworkMode::Tailscale)
    }

    /// Creates a [`Server`] pre-configured with [`NetworkMode::Lan`] (local Wi-Fi/LAN).
    pub fn lan() -> Self {
        Self::new().mode(NetworkMode::Lan)
    }

    /// Creates a [`Server`] pre-configured with [`NetworkMode::Any`] (both Wi-Fi/LAN and Tailscale).
    pub fn any() -> Self {
        Self::new().mode(NetworkMode::Any)
    }

    /// Attaches managed shared state `S`, returning a [`StateServer<S>`] whose handlers
    /// receive `(&Request, &mut S)` without manual `Arc<Mutex<S>>` boilerplate.
    pub fn with_state<S: Send + 'static>(self, initial: S) -> StateServer<S> {
        StateServer {
            inner: self,
            state: Arc::new(Mutex::new(initial)),
        }
    }

    /// Sets which network interface to bind and which peer IP ranges to accept.
    pub fn mode(mut self, mode: NetworkMode) -> Self {
        self.mode = mode;
        self
    }

    /// Enforces permanent static `Authorization: Bearer <token>` authentication.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Registers a handler for an exact URL path returning any [`IntoResponse`] value.
    pub fn route<F, R>(mut self, path: &str, handler: F) -> Self
    where
        F: Fn(&Request) -> R + Send + Sync + 'static,
        R: IntoResponse,
    {
        let norm = normalize_path(path);
        self.routes
            .insert(norm, Arc::new(move |req| handler(req).into_response()));
        self
    }

    /// Registers a catch-all handler returning any [`IntoResponse`] value.
    pub fn on_request<F, R>(mut self, handler: F) -> Self
    where
        F: Fn(&Request) -> R + Send + Sync + 'static,
        R: IntoResponse,
    {
        self.default_handler = Some(Arc::new(move |req| handler(req).into_response()));
        self
    }

    /// Binds to `port` on the selected [`NetworkMode`] interface and serves blocking.
    pub fn serve(self, port: u16) -> Result<(), Error> {
        self.bind(port)?.run_blocking()
    }

    /// Binds to `port` on the selected [`NetworkMode`] interface and spawns in the background.
    pub fn start(self, port: u16) -> Result<RunningServer, Error> {
        Ok(self.bind(port)?.spawn())
    }

    /// Resolves the local IP from [`NetworkMode`] and binds a TCP listener on `port` (`0` = auto).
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
            if req.header("authorization") != Some(expected_hdr.as_str()) {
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

/// Stateful server builder created via [`Server::with_state`].
pub struct StateServer<S> {
    inner: Server,
    state: Arc<Mutex<S>>,
}

impl<S: Send + 'static> StateServer<S> {
    /// Sets which network interface to bind and which peer IP ranges to accept.
    pub fn mode(mut self, mode: NetworkMode) -> Self {
        self.inner = self.inner.mode(mode);
        self
    }

    /// Enforces permanent static `Authorization: Bearer <token>` authentication.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.inner = self.inner.token(token);
        self
    }

    /// Registers an exact-path handler receiving `(&Request, &mut S)`.
    pub fn route<F, R>(mut self, path: &str, handler: F) -> Self
    where
        F: Fn(&Request, &mut S) -> R + Send + Sync + 'static,
        R: IntoResponse,
    {
        let st = Arc::clone(&self.state);
        self.inner = self.inner.route(path, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        });
        self
    }

    /// Registers a catch-all handler receiving `(&Request, &mut S)`.
    pub fn on_request<F, R>(mut self, handler: F) -> Self
    where
        F: Fn(&Request, &mut S) -> R + Send + Sync + 'static,
        R: IntoResponse,
    {
        let st = Arc::clone(&self.state);
        self.inner = self.inner.on_request(move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        });
        self
    }

    /// Binds to `port` and runs blocking on the current thread.
    pub fn serve(self, port: u16) -> Result<(), Error> {
        self.inner.serve(port)
    }

    /// Binds to `port` and spawns in the background.
    pub fn start(self, port: u16) -> Result<RunningServer, Error> {
        self.inner.start(port)
    }

    /// Resolves the local IP from [`NetworkMode`] and binds on `port`.
    pub fn bind(self, port: u16) -> Result<BoundServer, Error> {
        self.inner.bind(port)
    }

    /// Binds to an explicit `SocketAddr` without automatic IP-range filtering.
    pub fn bind_addr(self, addr: SocketAddr) -> Result<BoundServer, Error> {
        self.inner.bind_addr(addr)
    }
}

/// A [`Server`] bound to a local TCP socket.
pub struct BoundServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    filter: Option<NetworkMode>,
    server: Arc<Server>,
}

impl BoundServer {
    /// Returns the bound local `IP:port`.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Runs the accept loop blocking on the current thread.
    pub fn run_blocking(self) -> Result<(), Error> {
        let stop = Arc::new(AtomicBool::new(false));
        accept_loop(self.listener, self.server, self.filter, stop)
    }

    /// Spawns the accept loop on a background thread.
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

/// Handle to a background server started via [`Server::start`] or [`BoundServer::spawn`].
pub struct RunningServer {
    local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RunningServer {
    /// Returns the bound local `IP:port`.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stops the background listener and waits for exit.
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

fn normalize_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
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
