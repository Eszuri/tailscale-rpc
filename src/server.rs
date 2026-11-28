//! Concurrent request/response [`Server`], [`StatefulServer`], and [`RunningServer`].

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::crypto::SecretBytes;
use crate::discovery::try_tailscale_ip;
use crate::error::Result;
use crate::frame::{
    MAX_PAYLOAD_SIZE, STATUS_FORBIDDEN, server_handle, server_reject_early, validate_token,
};
use crate::types::{Data, Mode, Payload, Reply, Request};

/// Default maximum concurrent in-flight connections (`128`).
pub const DEFAULT_MAX_CONNECTIONS: usize = 128;

/// Accepted bind targets for [`Server::listen`] and [`Server::spawn`] (`9400`, `"127.0.0.1:9400"`, `SocketAddr`).
pub trait BindTarget {
    #[doc(hidden)]
    fn bind_listener(self, mode: Mode) -> Result<TcpListener>;
}

impl BindTarget for u16 {
    fn bind_listener(self, mode: Mode) -> Result<TcpListener> {
        let ip = match mode {
            Mode::Tailscale => IpAddr::V4(try_tailscale_ip()?),
            Mode::Lan | Mode::Any => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        };
        Ok(TcpListener::bind((ip, self))?)
    }
}

impl BindTarget for &str {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self)?)
    }
}

impl BindTarget for String {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self.as_str())?)
    }
}

impl BindTarget for SocketAddr {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self)?)
    }
}

impl BindTarget for (Ipv4Addr, u16) {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self)?)
    }
}

impl BindTarget for (IpAddr, u16) {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self)?)
    }
}

impl BindTarget for (&str, u16) {
    fn bind_listener(self, _mode: Mode) -> Result<TcpListener> {
        Ok(TcpListener::bind(self)?)
    }
}

type Handler = Arc<dyn Fn(Request) -> Vec<u8> + Send + Sync + 'static>;

/// Request/response server over Tailscale, Wi-Fi/LAN, or both.
#[derive(Debug, Clone)]
pub struct Server {
    mode: Mode,
    token: Option<SecretBytes>,
    timeout: Duration,
    max_payload: usize,
    max_connections: usize,
}

impl Default for Server {
    fn default() -> Self {
        Self::new(Mode::Tailscale)
    }
}

impl Server {
    /// Creates a new [`Server`] with the specified network [`Mode`].
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            token: None,
            timeout: Duration::from_secs(10),
            max_payload: MAX_PAYLOAD_SIZE,
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }

    /// Shortcut for `Server::new(Mode::Tailscale)`.
    pub fn tailscale() -> Self {
        Self::new(Mode::Tailscale)
    }

    /// Shortcut for `Server::new(Mode::Lan)` (local Wi-Fi / LAN).
    pub fn lan() -> Self {
        Self::new(Mode::Lan)
    }

    /// Shortcut for `Server::new(Mode::Any)` (both Wi-Fi/LAN and Tailscale).
    pub fn any() -> Self {
        Self::new(Mode::Any)
    }

    /// Attaches shared mutable state `S`, eliminating manual `Arc<Mutex<S>>` boilerplate.
    pub fn state<S: Send + 'static>(self, initial: S) -> StatefulServer<S> {
        StatefulServer {
            inner: self,
            state: Arc::new(Mutex::new(initial)),
        }
    }

    /// Enables mutual authentication + `ChaCha20-HMAC-SHA256` E2EE derived from `secret`.
    pub fn token(mut self, secret: impl Payload) -> Self {
        self.token = Some(SecretBytes::new(secret.as_payload().to_vec()));
        self
    }

    /// Sets per-connection read/write timeout (default: `10s`).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets per-connection timeout in seconds without needing to import `Duration`.
    pub fn timeout_secs(mut self, secs: u64) -> Self {
        self.timeout = Duration::from_secs(secs);
        self
    }

    /// Sets per-connection timeout in milliseconds without needing to import `Duration`.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout = Duration::from_millis(ms);
        self
    }

    /// Caps maximum request/response payload size in bytes (default & ceiling: `16 MiB`).
    pub fn max_payload(mut self, bytes: usize) -> Self {
        self.max_payload = bytes.clamp(1, MAX_PAYLOAD_SIZE);
        self
    }

    /// Caps maximum simultaneous client connections (default: `128`).
    pub fn max_connections(mut self, limit: usize) -> Self {
        self.max_connections = limit.max(1);
        self
    }

    /// Binds `target` (`9400` port or `"ip:port"` address) and serves requests (blocking, no `?`).
    pub fn listen<B, F, R>(self, target: B, handler: F)
    where
        B: BindTarget,
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        self.try_listen(target, handler)
            .unwrap_or_else(|e| panic!("tailscale-rpc server failed to start: {e}"));
    }

    /// Binds `target` (`9400` port or `"ip:port"` address) in a background thread (no `?`).
    pub fn spawn<B, F, R>(self, target: B, handler: F) -> RunningServer
    where
        B: BindTarget,
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        self.try_spawn(target, handler)
            .unwrap_or_else(|e| panic!("tailscale-rpc server failed to spawn: {e}"))
    }

    /// Binds an explicit socket address and serves requests (blocking, no `?`).
    pub fn listen_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F)
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        self.try_listen_addr(addr, handler)
            .unwrap_or_else(|e| panic!("tailscale-rpc server failed to bind address: {e}"));
    }

    /// Binds an explicit socket address and serves requests in a background thread (no `?`).
    pub fn spawn_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> RunningServer
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        self.try_spawn_addr(addr, handler)
            .unwrap_or_else(|e| panic!("tailscale-rpc server failed to spawn on address: {e}"))
    }

    /// Fallible version of [`Server::listen`] returning `Result<()>`.
    pub fn try_listen<B, F, R>(self, target: B, handler: F) -> Result<()>
    where
        B: BindTarget,
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let listener = target.bind_listener(self.mode)?;
        self.serve_bound(listener, handler)
    }

    /// Fallible version of [`Server::spawn`] returning `Result<RunningServer>`.
    pub fn try_spawn<B, F, R>(self, target: B, handler: F) -> Result<RunningServer>
    where
        B: BindTarget,
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let listener = target.bind_listener(self.mode)?;
        self.spawn_bound(listener, handler)
    }

    /// Fallible version of [`Server::listen_addr`] returning `Result<()>`.
    pub fn try_listen_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> Result<()>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        self.serve_bound(TcpListener::bind(addr)?, handler)
    }

    /// Fallible version of [`Server::spawn_addr`] returning `Result<RunningServer>`.
    pub fn try_spawn_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> Result<RunningServer>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        self.spawn_bound(TcpListener::bind(addr)?, handler)
    }

    fn serve_bound<F, R>(self, listener: TcpListener, handler: F) -> Result<()>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let h: Handler = Arc::new(move |req| handler(req).into_reply());
        accept_loop(listener, self, h, Arc::new(AtomicBool::new(false)));
        Ok(())
    }

    fn spawn_bound<F, R>(self, listener: TcpListener, handler: F) -> Result<RunningServer>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let addr = listener.local_addr()?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);
        let h: Handler = Arc::new(move |req| handler(req).into_reply());
        let join = thread::spawn(move || accept_loop(listener, self, h, stop_flag));
        Ok(RunningServer {
            addr,
            shutdown,
            join: Some(join),
        })
    }
}

/// Server builder carrying managed shared state `S` (`Server::state(initial)`).
#[derive(Clone)]
pub struct StatefulServer<S> {
    inner: Server,
    state: Arc<Mutex<S>>,
}

impl<S: Send + 'static> StatefulServer<S> {
    /// Enables mutual authentication + `ChaCha20-HMAC-SHA256` E2EE derived from `secret`.
    pub fn token(mut self, secret: impl Payload) -> Self {
        self.inner = self.inner.token(secret);
        self
    }

    /// Sets per-connection read/write timeout.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.inner = self.inner.timeout(timeout);
        self
    }

    /// Sets per-connection timeout in seconds.
    pub fn timeout_secs(mut self, secs: u64) -> Self {
        self.inner = self.inner.timeout_secs(secs);
        self
    }

    /// Sets per-connection timeout in milliseconds.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.inner = self.inner.timeout_ms(ms);
        self
    }

    /// Caps maximum request/response payload size in bytes.
    pub fn max_payload(mut self, bytes: usize) -> Self {
        self.inner = self.inner.max_payload(bytes);
        self
    }

    /// Caps maximum simultaneous client connections.
    pub fn max_connections(mut self, limit: usize) -> Self {
        self.inner = self.inner.max_connections(limit);
        self
    }

    /// Binds `target` (`9400` port or `"ip:port"` address) and serves stateful requests (blocking, no `?`).
    pub fn listen<B, F, R>(self, target: B, handler: F)
    where
        B: BindTarget,
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.listen(target, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        });
    }

    /// Binds `target` (`9400` port or `"ip:port"` address) in the background (no `?`).
    pub fn spawn<B, F, R>(self, target: B, handler: F) -> RunningServer
    where
        B: BindTarget,
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.spawn(target, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        })
    }

    /// Binds an explicit socket address and serves stateful requests (blocking, no `?`).
    pub fn listen_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F)
    where
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.listen_addr(addr, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        });
    }

    /// Binds an explicit socket address in the background (no `?`).
    pub fn spawn_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> RunningServer
    where
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.spawn_addr(addr, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        })
    }

    /// Fallible version of [`StatefulServer::listen`].
    pub fn try_listen<B, F, R>(self, target: B, handler: F) -> Result<()>
    where
        B: BindTarget,
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.try_listen(target, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        })
    }

    /// Fallible version of [`StatefulServer::spawn`].
    pub fn try_spawn<B, F, R>(self, target: B, handler: F) -> Result<RunningServer>
    where
        B: BindTarget,
        F: Fn(Request, &mut S) -> R + Send + Sync + 'static,
        R: Reply,
    {
        let st = self.state;
        self.inner.try_spawn(target, move |req| {
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            handler(req, &mut *guard)
        })
    }
}

/// Handle to a background [`Server`] started with [`Server::spawn`] or [`crate::spawn`].
pub struct RunningServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RunningServer {
    /// Returns the local `IP:port` the server is bound to.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns the bound TCP port number.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Signals the background server to stop and waits for the accept thread to exit.
    pub fn stop(&mut self) {
        if !self.shutdown.swap(true, Ordering::SeqCst) {
            let wake_ip = if self.addr.ip().is_unspecified() {
                IpAddr::V4(Ipv4Addr::LOCALHOST)
            } else {
                self.addr.ip()
            };
            let _ = TcpStream::connect_timeout(
                &SocketAddr::new(wake_ip, self.addr.port()),
                Duration::from_millis(100),
            );
        }
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_loop(
    listener: TcpListener,
    cfg: Server,
    handler: Handler,
    shutdown: Arc<AtomicBool>,
) {
    let secret = Arc::new(cfg.token);
    let active = Arc::new(AtomicUsize::new(0));

    for incoming in listener.incoming() {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        let Ok(mut stream) = incoming else { continue };
        if active.load(Ordering::SeqCst) >= cfg.max_connections {
            continue;
        }
        let Ok(peer) = stream.peer_addr() else { continue };
        let Ok(local) = stream.local_addr() else { continue };

        active.fetch_add(1, Ordering::SeqCst);
        let guard = ActiveGuard(Arc::clone(&active));
        let mode = cfg.mode;
        let timeout = cfg.timeout;
        let max_payload = cfg.max_payload;
        let secret = Arc::clone(&secret);
        let handler = Arc::clone(&handler);

        thread::spawn(move || {
            let _guard = guard;
            let _ = stream.set_nodelay(true);

            if !mode.allows_socket(peer.ip(), local.ip()) {
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                server_reject_early(&mut stream, STATUS_FORBIDDEN);
                return;
            }

            server_handle(&mut stream, secret.as_ref().as_ref(), timeout, max_payload, |plain| {
                handler(Request {
                    peer,
                    data: Data(plain),
                })
            });
        });
    }
}
