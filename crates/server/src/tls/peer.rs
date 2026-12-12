//! Who a request comes from, once the server listens on the rig LAN
//! (#247). Before `[tls]` it listened on loopback only, so the Access
//! headers could come only from cloudflared on the box (`user`), and a
//! request without them only from the box itself (`reroute::from_box`).
//! A peer that is not loopback is a LAN client: it has no Access user and
//! is not the box. Its request loses every header a proxy would set
//! ([`proxy_header`]: `cf-*`, `x-forwarded-*`, `forwarded`, `cdn-loop`; any
//! it sent would be forged) and carries [`LAN`] with its address instead:
//! the change log names it `lan:<ip>`, and the far bridge's routes refuse
//! it. The box itself keeps its headers: a loopback peer (cloudflared's
//! origin, a process on the box), and a peer whose address is the
//! connection's own local address (a process on the box asking a `bind`
//! on one of the box's addresses, as the far bridge's host asks a
//! non-loopback `bind`). Every listener, TLS or the plain `bind`, marks its
//! requests by their peer ([`by_peer`]), so only this marking sets [`LAN`],
//! also on a `bind` that is not loopback (`allow_remote`).

use std::net::SocketAddr;

use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use axum::serve::IncomingStream;

/// A connection's two ends: the peer's address and, when known, the local
/// address it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub remote: SocketAddr,
    pub local: Option<SocketAddr>,
}

impl Peer {
    /// Whether the peer is the box itself: a loopback address, or the
    /// connection's own local address.
    pub fn is_box(&self) -> bool {
        let ip = self.remote.ip().to_canonical();
        ip.is_loopback() || self.local.is_some_and(|l| l.ip().to_canonical() == ip)
    }
}

/// The plain `bind`'s connections (`axum::serve`): both ends.
impl Connected<IncomingStream<'_, tokio::net::TcpListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, tokio::net::TcpListener>) -> Self {
        Self {
            remote: *stream.remote_addr(),
            local: stream.io().local_addr().ok(),
        }
    }
}

/// The header that names a LAN client's address.
pub const LAN: &str = "x-dcontroller-lan";

/// The headers only cloudflared (and Access) set, which tell the tunnel's
/// requests from the box's own.
pub const CLOUDFLARED: [&str; 3] = [
    "cf-access-authenticated-user-email",
    "cf-ray",
    "cf-connecting-ip",
];

/// Whether `name` is a header a proxy sets: never trusted from a LAN
/// client.
pub fn proxy_header(name: &HeaderName) -> bool {
    let n = name.as_str();
    n.starts_with("cf-") || n.starts_with("x-forwarded-") || n == "forwarded" || n == "cdn-loop"
}

/// Marks `headers` of a request from `peer` (see the module doc).
pub fn mark(headers: &mut HeaderMap, peer: Peer) {
    headers.remove(LAN);
    if peer.is_box() {
        return;
    }
    let ip = peer.remote.ip().to_canonical();
    let forged: Vec<HeaderName> = headers
        .keys()
        .filter(|n| proxy_header(n))
        .cloned()
        .collect();
    for name in forged {
        headers.remove(name);
    }
    if let Ok(value) = HeaderValue::from_str(&ip.to_string()) {
        headers.insert(LAN, value);
    }
}

/// The LAN client's address a request was marked with, if any.
pub fn lan(headers: &HeaderMap) -> Option<&str> {
    headers.get(LAN).and_then(|v| v.to_str().ok())
}

/// The marking on every listener (each request carries `ConnectInfo<Peer>`:
/// the plain `bind` through `into_make_service_with_connect_info::<Peer>`,
/// a TLS listener through `listen::Https::serve`).
pub async fn by_peer(
    ConnectInfo(peer): ConnectInfo<Peer>,
    mut req: Request,
    next: Next,
) -> Response {
    mark(req.headers_mut(), peer);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                v.parse().unwrap(),
            );
        }
        h
    }

    const SENT: [(&str, &str); 10] = [
        ("cf-access-authenticated-user-email", "someone@example.org"),
        ("cf-ray", "abc"),
        ("cf-connecting-ip", "198.51.100.7"),
        ("cf-access-jwt-assertion", "x.y.z"),
        ("x-forwarded-for", "198.51.100.7"),
        ("x-forwarded-proto", "https"),
        ("forwarded", "for=198.51.100.7"),
        ("cdn-loop", "cloudflare"),
        (LAN, "10.0.0.99"),
        ("user-agent", "e2e"),
    ];

    /// A peer at `remote` that reached `local`.
    fn peer(remote: &str, local: Option<&str>) -> Peer {
        Peer {
            remote: remote.parse().unwrap(),
            local: local.map(|l| l.parse().unwrap()),
        }
    }

    #[test]
    fn a_lan_peer_loses_every_proxy_header_and_is_named_by_its_address() {
        for local in [None, Some("10.77.9.25:8443"), Some("0.0.0.0:8080")] {
            let mut h = headers(&SENT);
            mark(&mut h, peer("10.77.9.31:50000", local));
            let left: Vec<&str> = h.keys().map(HeaderName::as_str).collect();
            assert_eq!(left.len(), 2, "{local:?}: {left:?}");
            assert_eq!(lan(&h), Some("10.77.9.31"));
            assert_eq!(h["user-agent"], "e2e", "other headers stay");
        }
        // An IPv4 address mapped into IPv6 is named as IPv4.
        let mut h = headers(&[]);
        mark(&mut h, peer("[::ffff:10.77.9.31]:1", None));
        assert_eq!(lan(&h), Some("10.77.9.31"));
    }

    #[test]
    fn the_box_keeps_its_headers_and_loses_only_a_lan_mark_it_sent() {
        for (remote, local) in [
            ("127.0.0.1:40000", None),
            ("[::1]:40000", None),
            ("[::ffff:127.0.0.1]:1", None),
            // A process on the box asking a `bind` on the box's own
            // address (the far bridge's host, `allow_remote`).
            ("100.64.0.9:51000", Some("100.64.0.9:8080")),
            ("[::ffff:100.64.0.9]:51000", Some("100.64.0.9:8080")),
        ] {
            let p = peer(remote, local);
            assert!(p.is_box(), "{p:?}");
            let mut h = headers(&SENT);
            mark(&mut h, p);
            for c in CLOUDFLARED {
                assert!(h.contains_key(c), "{p:?}: {c} removed");
            }
            assert_eq!(lan(&h), None, "{p:?}");
            assert_eq!(h.len(), SENT.len() - 1, "{p:?}");
        }
        assert!(!peer("100.64.0.10:51000", Some("100.64.0.9:8080")).is_box());
    }

    #[tokio::test]
    async fn the_plain_bind_hands_both_ends_of_a_connection() {
        use axum::routing::get;
        let app = axum::Router::new().route(
            "/",
            get(|ConnectInfo(p): ConnectInfo<Peer>| async move {
                format!("{} {}", p.remote, p.local.unwrap())
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<Peer>())
                .await
                .unwrap()
        });
        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mine = tcp.local_addr().unwrap();
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        tcp.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut answer = String::new();
        tcp.read_to_string(&mut answer).await.unwrap();
        assert!(answer.ends_with(&format!("{mine} {addr}")), "{answer}");
    }

    #[test]
    fn proxy_headers_are_told_from_the_others() {
        for n in [
            "cf-ray",
            "cf-visitor",
            "x-forwarded-host",
            "forwarded",
            "cdn-loop",
        ] {
            assert!(proxy_header(&HeaderName::from_static(n)), "{n}");
        }
        for n in ["user-agent", "x-forward", "cookie", "x-dcontroller-lan"] {
            assert!(!proxy_header(&HeaderName::from_static(n)), "{n}");
        }
    }
}
