//! Who a request comes from, once the server listens on the rig LAN
//! (#247). Before `[tls]` it listened on loopback only, so the Access
//! headers could come only from cloudflared on the box (`user`), and a
//! request without them only from the box itself (`reroute::from_box`).
//! A peer that is not loopback is a LAN client: it has no Access user and
//! is not the box. Its request loses every header a proxy would set
//! ([`proxy_header`]: `cf-*`, `x-forwarded-*`, `forwarded`, `cdn-loop`; any
//! it sent would be forged) and carries [`LAN`] with its address instead:
//! the change log names it `lan:<ip>`, and the far bridge's routes refuse
//! it. A loopback peer (cloudflared's origin, a process on the box) keeps
//! its headers. Every listener, TLS or the plain `bind`, marks its requests
//! by their peer ([`by_peer`]), so only this marking sets [`LAN`], also on
//! a `bind` that is not loopback (`allow_remote`).

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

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
pub fn mark(headers: &mut HeaderMap, peer: SocketAddr) {
    headers.remove(LAN);
    let ip = peer.ip().to_canonical();
    if ip.is_loopback() {
        return;
    }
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

/// The marking on every listener (served with
/// `into_make_service_with_connect_info::<SocketAddr>`).
pub async fn by_peer(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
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

    #[test]
    fn a_lan_peer_loses_every_proxy_header_and_is_named_by_its_address() {
        let mut h = headers(&SENT);
        mark(&mut h, "10.77.9.31:50000".parse().unwrap());
        let left: Vec<&str> = h.keys().map(HeaderName::as_str).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert_eq!(lan(&h), Some("10.77.9.31"));
        assert_eq!(h["user-agent"], "e2e", "other headers stay");
        // An IPv4 address mapped into IPv6 is named as IPv4.
        let mut h = headers(&[]);
        mark(&mut h, "[::ffff:10.77.9.31]:1".parse().unwrap());
        assert_eq!(lan(&h), Some("10.77.9.31"));
    }

    #[test]
    fn a_loopback_peer_keeps_its_headers_and_loses_only_a_lan_mark_it_sent() {
        for peer in ["127.0.0.1:40000", "[::1]:40000", "[::ffff:127.0.0.1]:1"] {
            let mut h = headers(&SENT);
            mark(&mut h, peer.parse().unwrap());
            for c in CLOUDFLARED {
                assert!(h.contains_key(c), "{peer}: {c} removed");
            }
            assert_eq!(lan(&h), None, "{peer}");
            assert_eq!(h.len(), SENT.len() - 1, "{peer}");
        }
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
