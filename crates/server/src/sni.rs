//! `[sni]`: the box's SNI proxy on :443 (#247, owner 13.12.2026 option 2).
//! HAProxy (`dcontroller-sni.service`, `haproxy -Ws -f
//! /etc/dcontroller/sni.cfg`) owns the box's :443, reads only the TLS
//! ClientHello's name and passes the bytes through to the app of that
//! name, so dcontroller and presenter-serve both answer on :443 with their
//! own certificates. TLS never ends at the proxy. Each backend may get a
//! PROXY protocol v2 header first (`send_proxy_v2`) naming the client: both
//! apps need it, since every connection reaches them from loopback.
//!
//! The listen addresses, the names and the backends are site facts in the
//! box's config:
//!
//! ```toml
//! [sni]
//! listen = ["10.77.9.25:443", "127.0.0.1:443"]
//! default = { address = "127.0.0.1:4443", send_proxy_v2 = true }
//!
//! [[sni.route]]
//! name = "dcontroller.newlevel.media"
//! address = "127.0.0.1:2054"      # [tls] proxied
//! send_proxy_v2 = true
//! ```
//!
//! `install.sh` writes [`render`]'s text to `/etc/dcontroller/sni.cfg`
//! (`dcontroller --sni-config`), checks it with `haproxy -c` and (re)starts
//! the unit; without `[sni]` it touches nothing of the proxy. Every
//! routing decision is a line in the unit's journal as soon as the backend
//! answers the connection (`option logasap`): the name, the backend, the
//! client, the address it reached and the backend's (`state=--`; a backend
//! that does not answer is logged when the connection ends, `state=SC`).

use std::net::SocketAddr;

use serde::Deserialize;

/// The wait for a whole ClientHello before a connection goes to the
/// default backend without a name.
pub const INSPECT_DELAY: &str = "5s";
/// The backend of every other name and of a ClientHello without one.
pub const DEFAULT_BACKEND: &str = "default";

/// `[sni]`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The addresses the proxy binds (the box's LAN address and loopback,
    /// on :443): named, never every address of the box.
    pub listen: Vec<SocketAddr>,
    /// The name → backend table (`[[sni.route]]`).
    #[serde(default, rename = "route")]
    pub routes: Vec<Route>,
    /// Every other name, and a ClientHello without one.
    pub default: Backend,
}

/// One name's backend.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// The ClientHello's server name (matched without regard to case).
    pub name: String,
    pub address: SocketAddr,
    pub send_proxy_v2: bool,
}

/// Where a connection goes.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Backend {
    pub address: SocketAddr,
    /// Whether the PROXY protocol v2 header goes first.
    pub send_proxy_v2: bool,
}

impl Route {
    fn backend(&self) -> Backend {
        Backend {
            address: self.address,
            send_proxy_v2: self.send_proxy_v2,
        }
    }
}

/// The addresses of the rest of the box config `[sni]` is checked against.
#[derive(Debug, Clone, Copy)]
pub struct Others<'a> {
    /// The plain `bind`.
    pub bind: SocketAddr,
    /// `[tls] listen` (direct TLS listeners: they take no PROXY header).
    pub tls_listen: &'a [SocketAddr],
    /// `[tls] proxied` (they take only a PROXY v2 header first).
    pub tls_proxied: &'a [SocketAddr],
}

impl<'a> Others<'a> {
    /// The plain `bind` and `[tls]`'s addresses, if any.
    pub fn new(bind: SocketAddr, tls: Option<&'a crate::tls::Config>) -> Self {
        Self {
            bind,
            tls_listen: tls.map_or(&[], |t| &t.listen),
            tls_proxied: tls.map_or(&[], |t| &t.proxied),
        }
    }
}

/// Checks `[sni]` against the rest of the box config: why the server (and
/// so `install.sh`) refuses it.
pub fn check(cfg: &Config, others: Others<'_>) -> Result<(), String> {
    use crate::tls::clash;
    if cfg.listen.is_empty() {
        return Err("[sni] listen: at least one ip:port (the box's LAN address :443)".to_owned());
    }
    for (i, addr) in cfg.listen.iter().enumerate() {
        if addr.port() == 0 {
            return Err(format!("[sni] listen {addr}: port 0"));
        }
        // A wildcard would also listen on the Dante leg, as `[tls] listen`.
        if addr.ip().to_canonical().is_unspecified() {
            return Err(format!(
                "[sni] listen {addr}: name the box's LAN address (and 127.0.0.1), not every address"
            ));
        }
        if let Some(other) = cfg.listen[..i].iter().find(|o| clash(**o, *addr)) {
            return Err(format!("[sni] listen {addr} takes {other} again"));
        }
        let taken = std::iter::once(&others.bind)
            .chain(others.tls_listen)
            .chain(others.tls_proxied);
        if let Some(other) = taken.into_iter().find(|o| clash(**o, *addr)) {
            return Err(format!(
                "[sni] listen {addr} takes dcontroller's own {other}"
            ));
        }
    }
    if cfg.routes.is_empty() {
        return Err("[sni] route: at least one name (`[[sni.route]]`)".to_owned());
    }
    for (i, route) in cfg.routes.iter().enumerate() {
        if !wstack_https::is_public(&route.name) {
            return Err(format!(
                "[sni] route name {:?}: a DNS name like dcontroller.example.org",
                route.name
            ));
        }
        if cfg.routes[..i]
            .iter()
            .any(|r| r.name.eq_ignore_ascii_case(&route.name))
        {
            return Err(format!("[sni] route name {} twice", route.name));
        }
    }
    let backends = cfg
        .routes
        .iter()
        .map(|r| (r.name.as_str(), r.backend()))
        .chain(std::iter::once((DEFAULT_BACKEND, cfg.default)));
    for (name, backend) in backends {
        check_backend(cfg, others, name, backend)?;
    }
    Ok(())
}

fn check_backend(
    cfg: &Config,
    others: Others<'_>,
    name: &str,
    backend: Backend,
) -> Result<(), String> {
    use crate::tls::clash;
    let addr = backend.address;
    if addr.port() == 0 || addr.ip().to_canonical().is_unspecified() {
        return Err(format!(
            "[sni] {name}: address {addr}: a named address and a port"
        ));
    }
    if let Some(own) = cfg.listen.iter().find(|l| clash(**l, addr)) {
        return Err(format!(
            "[sni] {name}: address {addr} is the proxy's own {own}"
        ));
    }
    // Every connection from the proxy comes from loopback: dcontroller
    // would take every client for the box, unless the PROXY header names
    // it on a proxied listener.
    let own = std::iter::once(&others.bind).chain(others.tls_listen);
    if own.into_iter().any(|o| clash(*o, addr)) {
        return Err(format!(
            "[sni] {name}: address {addr} is dcontroller's own; through the proxy every \
             client would be the box: route to a [tls] proxied address"
        ));
    }
    if others.tls_proxied.iter().any(|p| clash(*p, addr)) && !backend.send_proxy_v2 {
        return Err(format!(
            "[sni] {name}: address {addr} is a [tls] proxied listener: it takes only a \
             PROXY v2 header first (send_proxy_v2 = true)"
        ));
    }
    Ok(())
}

/// An address as HAProxy writes it (`ip:port`, IPv6 in brackets).
fn haproxy_addr(addr: SocketAddr) -> String {
    match addr {
        SocketAddr::V4(a) => a.to_string(),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

fn server_line(name: &str, backend: Backend) -> String {
    let proxy = if backend.send_proxy_v2 {
        " send-proxy-v2"
    } else {
        ""
    };
    format!(
        "    server {name} {}{proxy}\n",
        haproxy_addr(backend.address)
    )
}

/// HAProxy's configuration of `[sni]` (a checked one): `sni.cfg`.
pub fn render(cfg: &Config) -> String {
    let mut out = String::from(
        "# dcontroller's SNI proxy on :443 (#247), run by dcontroller-sni.service.\n\
         # Written by dcontroller's install.sh from [sni] in /etc/dcontroller/config.toml\n\
         # (`dcontroller --sni-config`): edit [sni] there, the next install writes this again.\n\
         # TLS passes through: the proxy reads only the ClientHello's name.\n\
         \n\
         global\n    \
             log stdout format short daemon\n    \
             user haproxy\n    \
             group haproxy\n    \
             chroot /var/lib/haproxy\n    \
             maxconn 4096\n\
         \n\
         defaults\n    \
             mode tcp\n    \
             log global\n    \
             timeout connect 5s\n    \
             timeout client 1h\n    \
             timeout server 1h\n    \
             timeout client-fin 30s\n    \
             timeout server-fin 30s\n\
         \n\
         frontend sni\n",
    );
    for addr in &cfg.listen {
        out.push_str(&format!("    bind {}\n", haproxy_addr(*addr)));
    }
    out.push_str(&format!(
        "    tcp-request inspect-delay {INSPECT_DELAY}\n    \
         tcp-request content set-var(sess.sni) req.ssl_sni,lower if {{ req.ssl_hello_type 1 }}\n    \
         tcp-request content accept if {{ req.ssl_hello_type 1 }}\n    \
         option logasap\n    \
         log-format \"sni=%[var(sess.sni)] backend=%b client=%ci:%cp to=%fi:%fp server=%si:%sp state=%ts\"\n"
    ));
    for route in &cfg.routes {
        let name = route.name.to_ascii_lowercase();
        out.push_str(&format!(
            "    use_backend {name} if {{ var(sess.sni) -m str {name} }}\n"
        ));
    }
    out.push_str(&format!("    default_backend {DEFAULT_BACKEND}\n"));
    for route in &cfg.routes {
        let name = route.name.to_ascii_lowercase();
        out.push_str(&format!("\nbackend {name}\n"));
        out.push_str(&server_line(&name, route.backend()));
    }
    out.push_str(&format!("\nbackend {DEFAULT_BACKEND}\n"));
    out.push_str(&server_line(DEFAULT_BACKEND, cfg.default));
    out
}

#[cfg(test)]
mod tests;
