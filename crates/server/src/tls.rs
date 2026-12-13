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
//! [`listen::Kind::Proxied`]). At the start the listeners serve
//! the stored certificate, or a self-signed one for the name until the
//! first is issued, so the port listens from the first second. The ACME
//! keeper ([`acme::keep`]) gets the certificate from Let's Encrypt by
//! DNS-01 through the Cloudflare DNS API and swaps it in without a restart.
//! Its state (name, end, issued or self-signed, last attempt and error) is
//! in `/healthz` ([`State::snapshot`]). Without `[tls]` nothing changes.

pub mod acme;
pub mod cert;
pub mod cloudflare;
pub mod http_client;
pub mod listen;
pub mod peer;
pub mod proxy;
pub mod token;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use cert::CertInfo;

/// Let's Encrypt's production directory, the default.
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// The wait for a challenge record to reach Cloudflare's name servers.
pub const DEFAULT_PROPAGATION_S: u64 = 20;
/// The longest allowed propagation wait.
pub const MAX_PROPAGATION_S: u64 = 600;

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
    /// The certificate, its key and the ACME account (written by the
    /// server's user, the key and the account owner-only).
    #[serde(default = "default_store")]
    pub store: PathBuf,
    /// The ACME directory (Let's Encrypt production; a loopback `http://`
    /// URL only for a test double).
    #[serde(default = "default_directory")]
    pub directory: String,
    /// The ACME account's contact, if any.
    #[serde(default)]
    pub email: Option<String>,
    /// The wait after writing the challenge record, in seconds.
    #[serde(default = "default_propagation_s")]
    pub propagation_s: u64,
    /// The Cloudflare API (a loopback `http://` URL only for a test double).
    #[serde(default = "default_cloudflare_api")]
    pub cloudflare_api: String,
}

fn default_token_file() -> PathBuf {
    PathBuf::from("/etc/dcontroller/acme.token")
}

fn default_store() -> PathBuf {
    PathBuf::from("/var/lib/dcontroller/tls")
}

fn default_directory() -> String {
    LETS_ENCRYPT.to_owned()
}

fn default_propagation_s() -> u64 {
    DEFAULT_PROPAGATION_S
}

fn default_cloudflare_api() -> String {
    cloudflare::API.to_owned()
}

/// Whether `name` is a DNS name: two labels or more of letters, digits and
/// inner `-`, a top label with a letter.
pub fn is_dns_name(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |label: &&str| {
        (1..=63).contains(&label.len())
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    labels.len() >= 2
        && name.len() <= 253
        && labels.iter().all(label_ok)
        && labels
            .last()
            .is_some_and(|tld| tld.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Whether `value` is an e-mail address for the ACME account's contact.
pub fn is_email(value: &str) -> bool {
    value.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && is_dns_name(domain)
            && !local
                .chars()
                .any(|c| c.is_whitespace() || "\"<>@\\,;".contains(c))
    })
}

/// Whether the server may fetch `url`: `https://…`, or `http://` to a
/// loopback address (a test double), never plain http across a network.
pub fn url_allowed(url: &str) -> bool {
    let Ok(uri) = url.parse::<axum::http::Uri>() else {
        return false;
    };
    let host = uri.host().unwrap_or("");
    match uri.scheme_str() {
        Some("https") => !host.is_empty(),
        Some("http") => {
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            host.eq_ignore_ascii_case("localhost")
                || bare
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }
        _ => false,
    }
}

/// Whether two socket addresses would take the same port (an IPv4 address
/// mapped into IPv6 counts as the IPv4 one).
pub fn clash(a: SocketAddr, b: SocketAddr) -> bool {
    let (x, y) = (a.ip().to_canonical(), b.ip().to_canonical());
    a.port() == b.port() && (x == y || x.is_unspecified() || y.is_unspecified())
}

/// Checks `[tls]` against the plain `bind`: why the server would refuse it.
pub fn check(cfg: &Config, bind: SocketAddr) -> Result<(), String> {
    if !is_dns_name(&cfg.name) {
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
    if !url_allowed(&cfg.directory) {
        return Err(format!(
            "[tls] directory {:?}: an https URL (http only to loopback)",
            cfg.directory
        ));
    }
    if !url_allowed(&cfg.cloudflare_api) {
        return Err(format!(
            "[tls] cloudflare_api {:?}: an https URL (http only to loopback)",
            cfg.cloudflare_api
        ));
    }
    if let Some(email) = &cfg.email
        && !is_email(email)
    {
        return Err(format!(
            "[tls] email {email:?}: an address like owner@example.org"
        ));
    }
    if cfg.propagation_s > MAX_PROPAGATION_S {
        return Err(format!(
            "[tls] propagation_s {} is above {MAX_PROPAGATION_S}",
            cfg.propagation_s
        ));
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
    /// Why the stored certificate is not served (it does not load).
    pub cert_error: Option<String>,
    /// Why the served certificate is not stored yet (it is served from
    /// memory and stored again every 5 min).
    pub store_error: Option<String>,
    /// The ACME keeper's last attempt (Unix seconds), its last success,
    /// the last failure's reason (cleared by a success), the failures in a
    /// row and when it tries again (none while a certificate is kept).
    pub last_attempt: Option<i64>,
    pub last_issued: Option<i64>,
    pub error: Option<String>,
    pub failures: u32,
    pub next_attempt: Option<i64>,
}

#[derive(Debug)]
struct Inner {
    source: Source,
    cert: CertInfo,
    cert_error: Option<String>,
    store_error: Option<String>,
    listen: Vec<ListenStatus>,
    proxied: Vec<ListenStatus>,
    last_attempt: Option<i64>,
    last_issued: Option<i64>,
    error: Option<String>,
    failures: u32,
    next_attempt: Option<i64>,
}

/// What the listeners and the keeper write and `/healthz` reads.
#[derive(Debug)]
pub struct State {
    name: String,
    inner: Mutex<Inner>,
}

impl State {
    /// The state of `cfg`'s name, before anything is served.
    pub fn new(cfg: &Config) -> Self {
        Self {
            name: cfg.name.clone(),
            inner: Mutex::new(Inner {
                source: Source::SelfSigned,
                cert: CertInfo {
                    names: Vec::new(),
                    not_after: 0,
                },
                cert_error: None,
                store_error: None,
                listen: unbound(&cfg.listen),
                proxied: unbound(&cfg.proxied),
                last_attempt: None,
                last_issued: None,
                error: None,
                failures: 0,
                next_attempt: None,
            }),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The listeners serve `cert` from `source`.
    pub fn serving(&self, source: Source, cert: CertInfo) {
        let mut inner = self.inner();
        inner.source = source;
        inner.cert = cert;
        if source == Source::Issued {
            inner.cert_error = None;
        }
    }

    /// What the listeners serve: where it comes from and what it covers.
    pub fn served(&self) -> (Source, CertInfo) {
        let inner = self.inner();
        (inner.source, inner.cert.clone())
    }

    /// The stored certificate is not served, because of `why`.
    pub fn set_cert_error(&self, why: String) {
        self.inner().cert_error = Some(why);
    }

    /// The served certificate is stored (`None`) or not (`Some(why)`).
    pub fn set_store_error(&self, why: Option<String>) {
        self.inner().store_error = why;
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

    /// An ACME attempt starts at `now`.
    pub fn attempt(&self, now: i64) {
        let mut inner = self.inner();
        inner.last_attempt = Some(now);
        inner.next_attempt = None;
    }

    /// The attempt got a certificate at `now`.
    pub fn acme_ok(&self, now: i64) {
        let mut inner = self.inner();
        inner.error = None;
        inner.failures = 0;
        inner.last_issued = Some(now);
    }

    /// The attempt failed because of `why`: how many in a row now, and
    /// whether the one before failed for the same reason.
    pub fn acme_failed(&self, why: String) -> (u32, bool) {
        let mut inner = self.inner();
        let repeated = inner.error.as_ref() == Some(&why);
        inner.error = Some(why);
        inner.failures += 1;
        (inner.failures, repeated)
    }

    /// The next attempt is due at `at` (`None`: none planned before the
    /// next check).
    pub fn set_next_attempt(&self, at: Option<i64>) {
        self.inner().next_attempt = at;
    }

    /// The `tls` part of `/healthz` at `now`.
    pub fn snapshot(&self, now: i64) -> Status {
        let inner = self.inner();
        Status {
            name: self.name.clone(),
            source: inner.source,
            not_after: inner.cert.not_after,
            days_left: inner.cert.days_left(now),
            listen: inner.listen.clone(),
            proxied: inner.proxied.clone(),
            cert_error: inner.cert_error.clone(),
            store_error: inner.store_error.clone(),
            last_attempt: inner.last_attempt,
            last_issued: inner.last_issued,
            error: inner.error.clone(),
            failures: inner.failures,
            next_attempt: inner.next_attempt,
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

/// Starts the TLS side of `cfg` for `router`: the listeners serve the
/// stored certificate (else a self-signed one), each address bound now or
/// tried again until it binds, and the ACME keeper runs for the server's
/// life. Inside a tokio runtime.
pub fn start(cfg: &Config, state: &Arc<State>, router: axum::Router) -> anyhow::Result<Running> {
    cert::install_provider();
    let store = cert::CertStore::new(&cfg.store);
    let first = match acme::stored(&store, &cfg.name) {
        acme::Stored::Serve(pem) => {
            tracing::info!(name = %cfg.name, not_after = pem.info.not_after,
                store = %cfg.store.display(), "TLS: serving the stored certificate");
            state.serving(Source::Issued, pem.info.clone());
            *pem
        }
        other => {
            let why = match other {
                acme::Stored::Unusable(why) => {
                    state.set_cert_error(why.clone());
                    why
                }
                _ => "none stored yet".to_owned(),
            };
            tracing::warn!(name = %cfg.name, store = %cfg.store.display(),
                "TLS: no usable stored certificate ({why}); serving a self-signed one until one is issued");
            let pem = cert::self_signed(&cfg.name).map_err(anyhow::Error::msg)?;
            state.serving(Source::SelfSigned, pem.info.clone());
            pem
        }
    };
    let https = Arc::new(listen::Https::new(&first).map_err(anyhow::Error::msg)?);
    let kinds = (cfg.listen.iter().map(|a| (a, listen::Kind::Direct)))
        .chain(cfg.proxied.iter().map(|a| (a, listen::Kind::Proxied)));
    for (addr, kind) in kinds {
        listen::bind_and_serve(
            *addr,
            kind,
            Arc::clone(&https),
            router.clone(),
            Arc::clone(state),
        );
    }
    // Without its HTTPS client the keeper cannot run; the listeners still
    // serve what they have.
    match http_client::HttpClient::new() {
        Ok(http) => {
            let keeper = Arc::new(acme::Acme::new(cfg, http));
            tokio::spawn(acme::keep(keeper, Arc::clone(&https), Arc::clone(state)));
        }
        Err(e) => {
            let why = format!("the ACME keeper did not start: {e:#}");
            tracing::error!(name = %cfg.name, "TLS: {why}");
            state.acme_failed(why);
        }
    }
    Ok(Running { https })
}

#[cfg(test)]
#[path = "tls/doubles/mod.rs"]
pub(crate) mod doubles;

#[cfg(test)]
#[path = "tls/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tls/proxied_tests.rs"]
mod proxied_tests;
