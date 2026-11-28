//! Concurrent request/response [`Server`] with bounded concurrency, mutual auth, and E2EE.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::crypto::SecretBytes;
use crate::discovery::tailscale_ip;
use crate::error::Result;
use crate::frame::{
    MAX_PAYLOAD_SIZE, STATUS_FORBIDDEN, server_handle, server_reject_early, validate_token,
};
use crate::types::{Data, Mode, Reply, Request};

/// Default maximum concurrent in-flight connections (`128`).
pub const DEFAULT_MAX_CONNECTIONS: usize = 128;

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

    /// Enables mutual challenge-response authentication + `ChaCha20-HMAC-SHA256` E2EE
    /// derived from `secret` (zeroized in RAM on drop; never transmitted over the network).
    pub fn token(mut self, secret: impl AsRef<[u8]>) -> Self {
        self.token = Some(SecretBytes::new(secret.as_ref().to_vec()));
        self
    }

    /// Sets per-connection read/write timeout (default: `10s`).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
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

    /// Binds `port` on the configured [`Mode`] interface and serves requests (blocking).
    pub fn listen<F, R>(self, port: u16, handler: F) -> Result<()>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let bind_ip = self.resolve_bind_ip()?;
        self.listen_addr((bind_ip, port), handler)
    }

    /// Binds `port` on the configured [`Mode`] interface and serves requests in a background thread.
    pub fn spawn<F, R>(self, port: u16, handler: F) -> Result<RunningServer>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let bind_ip = self.resolve_bind_ip()?;
        self.spawn_addr((bind_ip, port), handler)
    }

    /// Binds an explicit socket address and serves requests (blocking).
    pub fn listen_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> Result<()>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let listener = TcpListener::bind(addr)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let h: Handler = Arc::new(move |req| handler(req).into_reply());
        accept_loop(listener, self, h, shutdown);
        Ok(())
    }

    /// Binds an explicit socket address and serves requests in a background thread.
    pub fn spawn_addr<F, R>(self, addr: impl ToSocketAddrs, handler: F) -> Result<RunningServer>
    where
        F: Fn(Request) -> R + Send + Sync + 'static,
        R: Reply,
    {
        validate_token(self.token.as_ref())?;
        let listener = TcpListener::bind(addr)?;
        let local_addr = listener.local_addr()?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);
        let h: Handler = Arc::new(move |req| handler(req).into_reply());

        let join = thread::spawn(move || accept_loop(listener, self, h, stop_flag));
        Ok(RunningServer {
            addr: local_addr,
            shutdown,
            join: Some(join),
        })
    }

    fn resolve_bind_ip(&self) -> Result<IpAddr> {
        match self.mode {
            Mode::Tailscale => Ok(IpAddr::V4(tailscale_ip()?)),
            Mode::Lan | Mode::Any => Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
        }
    }
}

/// Handle to a background [`Server`] started with [`Server::spawn`].
///
/// Automatically stops the listener when dropped.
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
