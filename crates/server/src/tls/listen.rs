//! The HTTPS listeners of the `[tls]` name (#247, fohmixer's `https.rs` on
//! axum-server's rustls acceptor): one per `listen` address, all serving
//! one configuration, so a renewed certificate is swapped in for every new
//! connection at once without a restart. An address that cannot be bound
//! (the LAN address not up yet, the port taken) costs only that listener:
//! it is logged, shown in `/healthz` and tried again every
//! [`BIND_RETRY`]; the plain loopback `bind` serves meanwhile.
//!
//! The listeners face the rig LAN, so a connection is bounded ([`Limits`]):
//! at most [`MAX_CONNECTIONS`] at once on all of them (one over the cap is
//! closed before its handshake), the TLS handshake within 10 s
//! (axum-server's), a request head within [`HEADER_READ`] (hyper's), and a
//! connection that moves no byte either way for [`IDLE`] is closed. HTTP/1
//! only.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum_server::Handle;
use axum_server::accept::Accept;
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

use super::State;
use super::cert::{self, Pem};

/// The wait before an address that did not bind is tried again.
pub const BIND_RETRY: Duration = Duration::from_secs(30);
/// The most TLS connections open at once, on all listeners.
pub const MAX_CONNECTIONS: usize = 256;
/// The bound of a request head.
pub const HEADER_READ: Duration = Duration::from_secs(15);
/// A connection that moves no byte either way for this long is closed (a
/// page polls every few seconds; the longest request, a scene switch or a
/// re-route, answers within ~20 s).
pub const IDLE: Duration = Duration::from_secs(120);

/// A connection's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_connections: usize,
    pub header_read: Duration,
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_connections: MAX_CONNECTIONS,
            header_read: HEADER_READ,
            idle: IDLE,
        }
    }
}

/// A connection's stream with its place under the cap: the place is given
/// back when the connection ends. A read that waits longer than the idle
/// bound since the last byte moved either way ends the connection.
pub struct Guarded<S> {
    inner: S,
    idle: Duration,
    deadline: Pin<Box<tokio::time::Sleep>>,
    _permit: OwnedSemaphorePermit,
}

impl<S> Guarded<S> {
    fn new(inner: S, idle: Duration, permit: OwnedSemaphorePermit) -> Self {
        Self {
            inner,
            idle,
            deadline: Box::pin(tokio::time::sleep(idle)),
            _permit: permit,
        }
    }

    fn moved(&mut self) {
        let at = tokio::time::Instant::now() + self.idle;
        self.deadline.as_mut().reset(at);
    }

    /// What a wait (a read, a write, a flush or a shutdown that is pending)
    /// becomes once no byte moved for the idle bound: the connection's end.
    /// A client that never reads (its answers pile up) is cut the same way
    /// as one that never sends.
    fn waiting<T>(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<T>> {
        match self.deadline.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the connection was idle too long",
            ))),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Guarded<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        match Pin::new(&mut this.inner).poll_read(cx, buf) {
            Poll::Ready(result) => {
                if buf.filled().len() > before {
                    this.moved();
                }
                Poll::Ready(result)
            }
            Poll::Pending => this.waiting(cx),
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Guarded<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_write(cx, data) {
            Poll::Ready(written) => {
                if matches!(written, Ok(n) if n > 0) {
                    this.moved();
                }
                Poll::Ready(written)
            }
            Poll::Pending => this.waiting(cx),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_flush(cx) {
            Poll::Ready(flushed) => Poll::Ready(flushed),
            Poll::Pending => this.waiting(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_shutdown(cx) {
            Poll::Ready(done) => Poll::Ready(done),
            Poll::Pending => this.waiting(cx),
        }
    }
}

/// The TLS acceptor under the cap: a connection over it is closed before
/// its handshake (logged at most once a minute).
#[derive(Clone)]
pub struct Capped {
    tls: RustlsAcceptor,
    places: Arc<Semaphore>,
    idle: Duration,
    last_warned: Arc<AtomicI64>,
}

impl<S: Send + 'static> Accept<TcpStream, S> for Capped {
    type Stream = Guarded<<RustlsAcceptor as Accept<TcpStream, S>>::Stream>;
    type Service = S;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, S)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let place = Arc::clone(&self.places).try_acquire_owned();
        let idle = self.idle;
        let Ok(place) = place else {
            let now = super::now_secs();
            let last = self.last_warned.load(Ordering::Relaxed);
            if now - last >= 60
                && self
                    .last_warned
                    .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                tracing::warn!(peer = ?stream.peer_addr().ok(),
                    "TLS: too many connections; closing new ones until some end");
            }
            return Box::pin(async { Err(io::Error::other("too many TLS connections")) });
        };
        let handshake = self.tls.accept(stream, service);
        Box::pin(async move {
            let (tls, service) = handshake.await?;
            Ok((Guarded::new(tls, idle, place), service))
        })
    }
}

/// The listeners' shared TLS configuration, their bounds and their stop.
/// Each listener has its own cap: a flood on the LAN address never locks
/// out the loopback one (the tunnel's origin).
pub struct Https {
    rustls: RustlsConfig,
    handle: Handle<SocketAddr>,
    limits: Limits,
    last_warned: Arc<AtomicI64>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Https {
    /// Serving `first` (the stored certificate, or a self-signed one).
    pub fn new(first: &Pem) -> Result<Self, String> {
        Self::with_limits(first, Limits::default())
    }

    /// [`Https::new`] with its own bounds (tests).
    pub fn with_limits(first: &Pem, limits: Limits) -> Result<Self, String> {
        let key = cert::certified_key(&first.chain, &first.key)?;
        Ok(Self {
            rustls: RustlsConfig::from_config(cert::server_config(key)?),
            handle: Handle::new(),
            limits,
            last_warned: Arc::default(),
            tasks: Mutex::default(),
        })
    }

    /// Serves `pem` from the next connection on, on every listener. A pair
    /// that does not go together is refused and changes nothing.
    pub fn set_cert(&self, pem: &Pem) -> Result<(), String> {
        let key = cert::certified_key(&pem.chain, &pem.key)?;
        self.rustls.reload_from_config(cert::server_config(key)?);
        tracing::info!(names = ?pem.info.names, not_after = pem.info.not_after,
            "TLS: certificate swapped in");
        Ok(())
    }

    /// Serves `app` with TLS on the bound `listener` (a task), under a cap
    /// of its own; each request is marked by its peer first
    /// ([`super::peer::by_peer`], the listener's address as the local one).
    /// Inside a tokio runtime.
    pub fn serve(&self, listener: std::net::TcpListener, app: Router) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let acceptor = Capped {
            tls: RustlsAcceptor::new(self.rustls.clone()),
            places: Arc::new(Semaphore::new(self.limits.max_connections)),
            idle: self.limits.idle,
            last_warned: Arc::clone(&self.last_warned),
        };
        let mut server = axum_server::from_tcp(listener)?
            .acceptor(acceptor)
            .handle(self.handle.clone())
            .http1_only();
        server
            .http_builder()
            .http1()
            .timer(hyper_util::rt::TokioTimer::new())
            .header_read_timeout(self.limits.header_read);
        let app = app.layer(axum::middleware::from_fn(super::peer::by_peer));
        // Each connection's service knows its peer and this listener's
        // address (axum-server hands a make-service only the peer's).
        let make = tower::service_fn(move |remote: SocketAddr| {
            let peer = super::peer::Peer {
                remote,
                local: Some(addr),
            };
            let service = tower::Layer::layer(
                &axum::Extension(axum::extract::ConnectInfo(peer)),
                app.clone(),
            );
            std::future::ready(Ok::<_, std::convert::Infallible>(service))
        });
        let task = tokio::spawn(async move {
            let served = server.serve(make).await;
            match served {
                Ok(()) => tracing::info!(%addr, "TLS: listener stopped"),
                Err(e) => tracing::error!(%addr, error = %e, "TLS: listener failed"),
            }
        });
        lock(&self.tasks).push(task);
        Ok(())
    }

    /// The stop: the sockets close, open requests get `drain`.
    pub fn stop(&self, drain: Duration) {
        self.handle.graceful_shutdown(Some(drain));
    }

    /// Waits up to `bound` for every listener to end after [`Https::stop`]:
    /// whether they all did.
    pub async fn stopped(&self, bound: Duration) -> bool {
        let tasks: Vec<JoinHandle<()>> = lock(&self.tasks).drain(..).collect();
        tokio::time::timeout(bound, async {
            for task in tasks {
                if let Err(e) = task.await {
                    tracing::error!(error = %e, "TLS: a listener's task failed");
                }
            }
        })
        .await
        .is_ok()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Binds `addr` and serves `router` there, now or, while it does not bind,
/// every [`BIND_RETRY`] (a task). Inside a tokio runtime.
pub fn bind_and_serve(addr: SocketAddr, https: Arc<Https>, router: Router, state: Arc<State>) {
    bind_and_serve_every(addr, https, router, state, BIND_RETRY);
}

/// [`bind_and_serve`] with its own retry wait (tests).
pub fn bind_and_serve_every(
    addr: SocketAddr,
    https: Arc<Https>,
    router: Router,
    state: Arc<State>,
    retry: Duration,
) {
    tokio::spawn(async move {
        let mut last: Option<String> = None;
        loop {
            let bound =
                std::net::TcpListener::bind(addr).and_then(|l| https.serve(l, router.clone()));
            match bound {
                Ok(()) => {
                    state.set_listen(addr, None);
                    tracing::info!(%addr, "TLS: listening");
                    return;
                }
                Err(e) => {
                    let why = format!("binding {addr}: {e}");
                    if last.as_ref() == Some(&why) {
                        tracing::debug!(%addr, "TLS: still not bound: {why}");
                    } else {
                        tracing::warn!(%addr, retry_s = retry.as_secs(),
                            "TLS: not listening: {why}");
                    }
                    state.set_listen(addr, Some(why.clone()));
                    last = Some(why);
                    tokio::time::sleep(retry).await;
                }
            }
        }
    });
}
