//! The web UI's own TLS on the rig LAN (#247, owner 11.12.2026: `:8443`,
//! ported from fohmixer's modules of the web-UI standard). An optional
//! `[tls]` in the box's config names the listen addresses (the box's LAN
//! address and loopback, site facts), the certificate's name and where its
//! Cloudflare token and store are:
//!
//! ```toml
//! [tls]
//! listen = ["10.77.9.25:2053", "127.0.0.1:2053"]
//! proxied = ["127.0.0.1:2054"]                  # behind the SNI proxy
//! name = "dcontroller.newlevel.media"
//! token_file = "/etc/dcontroller/acme.token"   # the default
//! store = "/var/lib/dcontroller/tls"            # the default
//! ```
//!
//! The same router serves on every `listen` and `proxied` address and on
//! the plain loopback `bind` (the emergency path). A `proxied` address is a
//! loopback one the box's SNI proxy on :443 (`[sni]`, `crate::sni`)
//! connects to: it takes only loopback peers and names the client by the
//! PROXY protocol v2 header the proxy sends first ([`proxy`],
//! [`listen::Kind::Proxied`]). The certificate is wstack's (#376,
//! `wstack_https::keep`): it gets it from Let's Encrypt by a record at
//! Cloudflare, stores it and renews it without a restart; until there is one
//! the listeners show a self-signed one ([`cert`]). Its state (name, end,
//! issued or self-signed, the error) is in `/healthz` ([`State::snapshot`]).
//! Without `[tls]` nothing changes.

pub mod cert;
pub mod listen;
pub mod peer;
pub mod proxy;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use wstack_https::Store;

/// The longest wait of the listeners for the stored certificate at the
/// start: wstack reads it in a thread of its own, in some milliseconds.
const FIRST_WORD: Duration = Duration::from_secs(5);

/// `[tls]`: the listeners and the certificate of the one name.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The addresses the HTTPS listeners bind (`ip:port`): the box's LAN
    /// address and loopback (the tunnel's origin). Site facts.
    pub listen: Vec<SocketAddr>,
    /// The loopback addresses the box's SNI proxy connects to (`[sni]`):
    /// each takes a PROXY protocol v2 header before the TLS bytes and a
    /// loopback peer only.
    #[serde(default)]
    pub proxied: Vec<SocketAddr>,
    /// The certificate's DNS name, e.g. `dcontroller.newlevel.media`.
    pub name: String,
    /// The Cloudflare API token (Zone > DNS > Edit on the name's zone),
    /// one line, read at each attempt; never in this file.
    #[serde(default = "default_token_file")]
    pub token_file: PathBuf,
    /// The certificate with its key and the account at Let's Encrypt,
    /// owner-only files of the server's user (`wstack_https::Store`).
    #[serde(default = "default_store")]
    pub store: PathBuf,
}

fn default_token_file() -> PathBuf {
    PathBuf::from("/etc/dcontroller/acme.token")
}

fn default_store() -> PathBuf {
    PathBuf::from("/var/lib/dcontroller/tls")
}

/// Whether two socket addresses would take the same port (an IPv4 address
/// mapped into IPv6 counts as the IPv4 one).
pub fn clash(a: SocketAddr, b: SocketAddr) -> bool {
    let (x, y) = (a.ip().to_canonical(), b.ip().to_canonical());
    a.port() == b.port() && (x == y || x.is_unspecified() || y.is_unspecified())
}

/// Checks `[tls]` against the plain `bind`: why the server would refuse it.
pub fn check(cfg: &Config, bind: SocketAddr) -> Result<(), String> {
    if !wstack_https::is_public(&cfg.name) {
        return Err(format!(
            "[tls] name {:?}: a DNS name like dcontroller.example.org",
            cfg.name
        ));
    }
    if cfg.listen.is_empty() {
        return Err("[tls] listen: at least one ip:port".to_owned());
    }
    for (i, addr) in cfg.listen.iter().enumerate() {
        if addr.port() == 0 {
            return Err(format!("[tls] listen {addr}: port 0"));
        }
        // The box's LAN address is a site fact: named, never every address
        // the box has (a wildcard would also listen on the Dante leg).
        if addr.ip().to_canonical().is_unspecified() {
            return Err(format!(
                "[tls] listen {addr}: name the box's LAN address (and 127.0.0.1), not every address"
            ));
        }
        if clash(*addr, bind) {
            return Err(format!("[tls] listen {addr} takes the bind {bind}"));
        }
        if let Some(other) = cfg.listen[..i].iter().find(|o| clash(**o, *addr)) {
            return Err(format!("[tls] listen {addr} takes {other} again"));
        }
    }
    for (i, addr) in cfg.proxied.iter().enumerate() {
        if addr.port() == 0 {
            return Err(format!("[tls] proxied {addr}: port 0"));
        }
        // Only the SNI proxy on this box connects there: a LAN client must
        // never reach a listener that believes the header it sends.
        if !addr.ip().to_canonical().is_loopback() {
            return Err(format!(
                "[tls] proxied {addr}: a loopback address (the SNI proxy on this box connects to it)"
            ));
        }
        if clash(*addr, bind) {
            return Err(format!("[tls] proxied {addr} takes the bind {bind}"));
        }
        let mut taken = cfg.listen.iter().chain(&cfg.proxied[..i]);
        if let Some(other) = taken.find(|o| clash(**o, *addr)) {
            return Err(format!("[tls] proxied {addr} takes {other} again"));
        }
    }
    if cfg.token_file.as_os_str().is_empty() || cfg.store.as_os_str().is_empty() {
        return Err("[tls] token_file and store: paths".to_owned());
    }
    Ok(())
}

/// Where the served certificate comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// The CA's (issued now or before, from the store).
    Issued,
    /// Made at the start for the name: no usable certificate yet.
    SelfSigned,
}

/// One listen address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenStatus {
    pub addr: String,
    pub bound: bool,
    /// Why it is not bound (tried again).
    pub error: Option<String>,
}

/// The certificate's state in `/healthz` (`tls`): values only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub name: String,
    pub source: Source,
    /// The served certificate's end (Unix seconds) and whole days left.
    pub not_after: i64,
    pub days_left: i64,
    pub listen: Vec<ListenStatus>,
    /// The `proxied` addresses (behind the SNI proxy).
    pub proxied: Vec<ListenStatus>,
    /// Why there is no certificate, no newer one, or why the new one is only
    /// in memory (it names the store's file then); also why the TLS side did
    /// not start.
    pub error: Option<String>,
}

#[derive(Debug)]
struct Inner {
    /// The kept certificate's end, once there is one.
    until: Option<i64>,
    /// The self-signed one's.
    own_until: i64,
    error: Option<String>,
    listen: Vec<ListenStatus>,
    proxied: Vec<ListenStatus>,
}

/// What the listeners and wstack's keeper write and `/healthz` reads.
#[derive(Debug)]
pub struct State {
    name: String,
    inner: Mutex<Inner>,
    /// The keeper said something: a certificate is shown, or why not.
    word: Notify,
}

impl State {
    /// The state of `cfg`'s name, before anything is served.
    pub fn new(cfg: &Config) -> Self {
        Self {
            name: cfg.name.clone(),
            inner: Mutex::new(Inner {
                until: None,
                own_until: 0,
                error: None,
                listen: unbound(&cfg.listen),
                proxied: unbound(&cfg.proxied),
            }),
            word: Notify::new(),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The self-signed certificate is good until `until`.
    pub fn own(&self, until: i64) {
        self.inner().own_until = until;
    }

    /// What wstack says of the certificate, whenever it changes.
    pub fn told(&self, https: wstack_https::Https) {
        let said = https.until.is_some() || https.error.is_some();
        {
            let mut inner = self.inner();
            inner.until = https.until.map(|u| i64::try_from(u).unwrap_or(i64::MAX));
            inner.error = https.error;
        }
        if said {
            self.word.notify_one();
        }
    }

    /// The TLS side did not start, because of `why`.
    pub fn failed(&self, why: String) {
        self.inner().error = Some(why);
    }

    /// Waits for the keeper's first word, at most `bound`.
    async fn first_word(&self, bound: Duration) {
        if tokio::time::timeout(bound, self.word.notified())
            .await
            .is_err()
        {
            tracing::warn!(name = %self.name, "TLS: the stored certificate is not shown yet");
        }
    }

    /// `addr` (a `listen` or a `proxied` one) is bound (`None`) or not
    /// (`Some(why)`).
    pub fn set_listen(&self, addr: SocketAddr, error: Option<String>) {
        let addr = addr.to_string();
        let mut inner = self.inner();
        let Inner {
            listen, proxied, ..
        } = &mut *inner;
        if let Some(l) = listen.iter_mut().chain(proxied).find(|l| l.addr == addr) {
            l.bound = error.is_none();
            l.error = error;
        }
    }

    /// The `tls` part of `/healthz` at `now`.
    pub fn snapshot(&self, now: i64) -> Status {
        let inner = self.inner();
        let not_after = inner.until.unwrap_or(inner.own_until);
        Status {
            name: self.name.clone(),
            source: match inner.until {
                Some(_) => Source::Issued,
                None => Source::SelfSigned,
            },
            not_after,
            days_left: (not_after - now).div_euclid(24 * 60 * 60),
            listen: inner.listen.clone(),
            proxied: inner.proxied.clone(),
            error: inner.error.clone(),
        }
    }
}

/// The statuses of `addrs` before any is bound.
fn unbound(addrs: &[SocketAddr]) -> Vec<ListenStatus> {
    addrs
        .iter()
        .map(|a| ListenStatus {
            addr: a.to_string(),
            bound: false,
            error: None,
        })
        .collect()
}

/// Unix seconds now.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The running TLS side: its listeners (for the stop).
pub struct Running {
    pub https: Arc<listen::Https>,
}

/// Starts the TLS side of `cfg` for `router`: wstack keeps the certificate
/// for as long as the listeners are there, and each address is bound now or
/// tried again until it binds. A stored certificate is shown from the first
/// connection on: the listeners open when wstack has read it. Inside a tokio
/// runtime.
pub fn start(cfg: &Config, state: &Arc<State>, router: axum::Router) -> anyhow::Result<Running> {
    let store = Store::new(&cfg.store).token_in(&cfg.token_file);
    let stored = cert::stored(&store, &cfg.store, &cfg.name);
    let (own, until) = cert::self_signed(&cfg.name).map_err(anyhow::Error::msg)?;
    state.own(until);
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let tell = Arc::clone(state);
    let kept = wstack_https::keep(
        cfg.name.clone(),
        &cert::asker(&host),
        format!(
            "no Cloudflare API token: {} is missing",
            cfg.token_file.display()
        ),
        store,
        move |https| tell.told(https),
    );
    let config = wstack_https::config(Arc::new(cert::Shown { kept, own }))?;
    let https = Arc::new(listen::Https::new(config));
    let kinds: Vec<_> = (cfg.listen.iter().map(|a| (*a, listen::Kind::Direct)))
        .chain(cfg.proxied.iter().map(|a| (*a, listen::Kind::Proxied)))
        .collect();
    let (serving, state) = (Arc::clone(&https), Arc::clone(state));
    tokio::spawn(async move {
        if stored {
            state.first_word(FIRST_WORD).await;
        }
        for (addr, kind) in kinds {
            listen::bind_and_serve(
                addr,
                kind,
                Arc::clone(&serving),
                router.clone(),
                Arc::clone(&state),
            );
        }
    });
    Ok(Running { https })
}

#[cfg(test)]
#[path = "tls/test_ca.rs"]
mod test_ca;

#[cfg(test)]
#[path = "tls/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tls/proxied_tests.rs"]
mod proxied_tests;
