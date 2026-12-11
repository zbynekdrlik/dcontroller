//! Who a request comes from, once the server listens on the rig LAN
//! (#247). Before `[tls]` it listened on loopback only, so the Access
//! headers could come only from cloudflared on the box (`user`), and a
//! request without them only from the box itself (`reroute::from_box`).
//! On a TLS listener a peer that is not loopback is a LAN client: it has
//! no Access user and is not the box. Its request loses whatever Access
//! and cloudflared headers it sent (they would be forged) and carries
//! [`LAN`] with its address instead: the change log names it `lan:<ip>`,
//! and the far bridge's routes refuse it. A loopback peer (cloudflared's
//! origin `https://127.0.0.1:8443`, a process on the box) keeps its
//! headers. Every listener removes a [`LAN`] header a client sent, so only
//! this marking sets it.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

/// The header that names a LAN client's address.
pub const LAN: &str = "x-dcontroller-lan";

/// The headers only cloudflared (and Access) set.
pub const CLOUDFLARED: [&str; 3] = [
    "cf-access-authenticated-user-email",
    "cf-ray",
    "cf-connecting-ip",
];

/// Marks `headers` of a request that came from `tls_peer` on a TLS
/// listener, or on the plain `bind` (`None`).
pub fn mark(headers: &mut HeaderMap, tls_peer: Option<SocketAddr>) {
    headers.remove(LAN);
    let Some(peer) = tls_peer.filter(|p| !p.ip().to_canonical().is_loopback()) else {
        return;
    };
    for h in CLOUDFLARED {
        headers.remove(h);
    }
    let ip = peer.ip().to_canonical().to_string();
    if let Ok(value) = HeaderValue::from_str(&ip) {
        headers.insert(LAN, value);
    }
}

/// The LAN client's address a request was marked with, if any.
pub fn lan(headers: &HeaderMap) -> Option<&str> {
    headers.get(LAN).and_then(|v| v.to_str().ok())
}

/// The marking on a TLS listener (`listen::Https::serve`).
pub async fn tls(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    mark(req.headers_mut(), Some(peer));
    next.run(req).await
}

/// The marking on the plain `bind`: no request there is a LAN client's.
pub async fn plain(mut req: Request, next: Next) -> Response {
    mark(req.headers_mut(), None);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                v.parse().unwrap(),
            );
        }
        h
    }

    const SENT: [(&str, &str); 4] = [
        ("cf-access-authenticated-user-email", "someone@example.org"),
        ("cf-ray", "abc"),
        ("cf-connecting-ip", "198.51.100.7"),
        (LAN, "10.0.0.99"),
    ];

    #[test]
    fn a_lan_peer_loses_the_access_headers_and_is_named_by_its_address() {
        let mut h = headers(&SENT);
        mark(&mut h, Some("10.77.9.31:50000".parse().unwrap()));
        for c in CLOUDFLARED {
            assert!(!h.contains_key(c), "{c} stays");
        }
        assert_eq!(lan(&h), Some("10.77.9.31"));
        // An IPv4 address mapped into IPv6 is named as IPv4.
        let mut h = headers(&[]);
        mark(&mut h, Some("[::ffff:10.77.9.31]:1".parse().unwrap()));
        assert_eq!(lan(&h), Some("10.77.9.31"));
    }

    #[test]
    fn a_loopback_peer_keeps_cloudflareds_headers_and_no_lan_mark() {
        for peer in ["127.0.0.1:40000", "[::1]:40000", "[::ffff:127.0.0.1]:1"] {
            let mut h = headers(&SENT);
            mark(&mut h, Some(peer.parse().unwrap()));
            for c in CLOUDFLARED {
                assert!(h.contains_key(c), "{peer}: {c} removed");
            }
            assert_eq!(lan(&h), None, "{peer}");
        }
    }

    #[test]
    fn the_plain_bind_removes_a_lan_mark_a_client_sent() {
        let mut h = headers(&SENT);
        mark(&mut h, None);
        assert_eq!(lan(&h), None);
        assert_eq!(h.len(), 3, "cloudflared's headers stay: {h:?}");
    }
}
