//! The HTTPS listeners of the `[tls]` name (#247, fohmixer's `https.rs` on
//! axum-server's rustls acceptor): one per `listen` address, all serving
//! one configuration, so a renewed certificate is swapped in for every new
//! connection at once without a restart. An address that cannot be bound
//! (the LAN address not up yet, the port taken) costs only that listener:
//! it is logged, shown in `/healthz` and tried again every
//! [`BIND_RETRY`]; the plain loopback `bind` serves meanwhile.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum_server::Handle;
use axum_server::tls_rustls::RustlsConfig;

use super::State;
use super::cert::{self, Pem};

/// The wait before an address that did not bind is tried again.
pub const BIND_RETRY: Duration = Duration::from_secs(30);

/// The listeners' shared TLS configuration and their stop.
pub struct Https {
    rustls: RustlsConfig,
    handle: Handle<SocketAddr>,
}

impl Https {
    /// Serving `first` (the stored certificate, or a self-signed one).
    pub fn new(first: &Pem) -> Result<Self, String> {
        let key = cert::certified_key(&first.chain, &first.key)?;
        Ok(Self {
            rustls: RustlsConfig::from_config(cert::server_config(key)?),
            handle: Handle::new(),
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

    /// Serves `app` with TLS on the bound `listener` (a task); each request
    /// is marked by its peer first ([`super::peer::tls`]). Inside a tokio
    /// runtime.
    pub fn serve(&self, listener: std::net::TcpListener, app: Router) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let server = axum_server::from_tcp_rustls(listener, self.rustls.clone())?
            .handle(self.handle.clone());
        let app = app.layer(axum::middleware::from_fn(super::peer::tls));
        tokio::spawn(async move {
            let served = server
                .serve(app.into_make_service_with_connect_info::<SocketAddr>())
                .await;
            match served {
                Ok(()) => tracing::info!(%addr, "TLS: listener stopped"),
                Err(e) => tracing::error!(%addr, error = %e, "TLS: listener failed"),
            }
        });
        Ok(())
    }

    /// The stop: the sockets close, open requests get `drain`.
    pub fn stop(&self, drain: Duration) {
        self.handle.graceful_shutdown(Some(drain));
    }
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
