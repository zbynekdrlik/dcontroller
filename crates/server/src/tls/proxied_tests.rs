//! Tests of the proxied TLS listener (#247, `[tls] proxied`): the client
//! named by the PROXY v2 header, the connections it closes, the one
//! handshake bound, its status and its config check. The helpers are the
//! TLS tests' (`tls/tests.rs`).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use super::cert::*;
use super::doubles::test_ca::TestCa;
use super::listen::{Https, bind_and_serve_every};
use super::tests::{DAY, NAME, bounded, cfg, connect, connect_over, get_over};
use super::*;

/// A PROXY protocol v2 header naming `from` reaching `to` over TCP (what
/// HAProxy's `send-proxy-v2` sends).
fn proxy_v2(from: &str, to: &str) -> Vec<u8> {
    use ppp::v2::{Builder, Command, Protocol, Version};
    let addresses: (SocketAddr, SocketAddr) = (from.parse().unwrap(), to.parse().unwrap());
    Builder::with_addresses(Version::Two | Command::Proxy, Protocol::Stream, addresses)
        .build()
        .unwrap()
}

/// A TLS connection to `addr` for `name` that trusts only `ca_pem`, with
/// `first` sent before the ClientHello (the SNI proxy's header).
async fn connect_proxied(
    addr: SocketAddr,
    first: &[u8],
    name: &str,
    ca_pem: &str,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    use tokio::io::AsyncWriteExt as _;
    let mut tcp = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|e| e.to_string())?;
    tcp.write_all(first).await.map_err(|e| e.to_string())?;
    connect_over(tcp, name, ca_pem, Vec::new()).await
}

/// A router whose `/who` tells how a request was marked.
fn who_router() -> axum::Router {
    axum::Router::new().route(
        "/who",
        axum::routing::get(|headers: axum::http::HeaderMap| async move {
            format!(
                "lan={:?} user={:?} xff={:?}",
                super::peer::lan(&headers),
                headers.get("cf-access-authenticated-user-email"),
                headers.get("x-forwarded-for"),
            )
        }),
    )
}

/// A proxied listener with `limits` on a free port of `ip`, serving
/// [`who_router`], a CA, and the port.
fn proxied(ip: &str, limits: super::listen::Limits) -> (Arc<Https>, TestCa, SocketAddr) {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Arc::new(Https::with_limits(&checked(chain, key, NAME).unwrap(), limits).unwrap());
    let l = std::net::TcpListener::bind((ip.parse::<std::net::IpAddr>().unwrap(), 0)).unwrap();
    let addr = l.local_addr().unwrap();
    https
        .serve_as(l, who_router(), super::listen::Kind::Proxied)
        .unwrap();
    (https, ca, addr)
}

const FORGED: &str = "cf-access-authenticated-user-email: someone@example.org\r\nx-forwarded-for: 198.51.100.7\r\nx-dcontroller-lan: 1.2.3.4\r\n";

#[tokio::test]
async fn a_proxied_listener_marks_the_client_its_header_names() {
    let (https, ca, addr) = proxied("127.0.0.1", super::listen::Limits::default());
    // A LAN client behind the SNI proxy (every TCP peer is loopback) is
    // the LAN client its header names, as on a direct listener: its forged
    // Access user and proxy headers go.
    let header = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    let stream = connect_proxied(addr, &header, NAME, &ca.pem).await.unwrap();
    let page = get_over(stream, "/who", FORGED).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(
        page.ends_with("lan=Some(\"10.77.9.31\") user=None xff=None"),
        "{page}"
    );
    // An IPv6 client is named too.
    let header = proxy_v2("[2001:db8::31]:50000", "[2001:db8::25]:443");
    let page = get_over(
        connect_proxied(addr, &header, NAME, &ca.pem).await.unwrap(),
        "/who",
        FORGED,
    )
    .await;
    assert!(
        page.ends_with("lan=Some(\"2001:db8::31\") user=None xff=None"),
        "{page}"
    );
    // The box itself through the proxy (loopback, or the box's own LAN
    // address it reached) keeps its headers and loses only a LAN mark.
    for (from, to) in [
        ("127.0.0.1:40000", "127.0.0.1:443"),
        ("10.77.9.25:40000", "10.77.9.25:443"),
    ] {
        let header = proxy_v2(from, to);
        let page = get_over(
            connect_proxied(addr, &header, NAME, &ca.pem).await.unwrap(),
            "/who",
            FORGED,
        )
        .await;
        assert!(
            page.ends_with(
                "lan=None user=Some(\"someone@example.org\") xff=Some(\"198.51.100.7\")"
            ),
            "{from}: {page}"
        );
    }
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_proxied_listener_closes_a_connection_without_a_v2_header() {
    let (https, ca, addr) = proxied("127.0.0.1", super::listen::Limits::default());
    // A TLS client straight to the port (no header): its ClientHello is no
    // header, the connection is closed before any handshake.
    assert!(connect(addr, NAME, &ca.pem).await.is_err());
    // A v1 header, a header that does not parse, and other bytes.
    let mut bad_version = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    bad_version[12] = 0x31;
    let local = {
        use ppp::v2::{Addresses, Builder, Command, Protocol, Version};
        Builder::with_addresses(
            Version::Two | Command::Local,
            Protocol::Unspecified,
            Addresses::Unspecified,
        )
        .build()
        .unwrap()
    };
    for first in [
        b"PROXY TCP4 10.77.9.31 10.77.9.25 50000 443\r\n".to_vec(),
        bad_version,
        local,
        b"GET /who HTTP/1.1\r\nHost: x\r\n\r\n".to_vec(),
        vec![0u8; 64],
    ] {
        let tried = connect_proxied(addr, &first, NAME, &ca.pem).await;
        assert!(tried.is_err(), "{first:?}: handshake done");
    }
    // A good header still gets through afterwards.
    let header = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    let page = get_over(
        connect_proxied(addr, &header, NAME, &ca.pem).await.unwrap(),
        "/who",
        "",
    )
    .await;
    assert!(page.contains("lan=Some(\"10.77.9.31\")"), "{page}");
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_proxied_listener_closes_a_peer_that_is_not_loopback() {
    // A proxied listener reached on one of the host's own addresses that is
    // not loopback (its peer is that address): only the proxy on the box,
    // on loopback, may name a client. (The config allows only loopback
    // addresses; this is the listener's own guard.)
    let ip = if_addrs::get_if_addrs()
        .unwrap()
        .into_iter()
        .find_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) if !v4.ip.is_loopback() => Some(v4.ip),
            _ => None,
        })
        .expect("a test host with an IPv4 address that is not loopback");
    let (https, ca, addr) = proxied(&ip.to_string(), super::listen::Limits::default());
    let header = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    assert!(connect_proxied(addr, &header, NAME, &ca.pem).await.is_err());
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn the_header_and_the_handshake_share_the_handshake_bound() {
    use tokio::io::AsyncWriteExt as _;
    let limits = super::listen::Limits {
        max_connections: 8,
        handshake: Duration::from_millis(400),
        header_read: Duration::from_secs(30),
        idle: Duration::from_secs(30),
    };
    let (https, _ca, addr) = proxied("127.0.0.1", limits);
    let header = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    // Nothing sent; half a header; a whole header and no ClientHello: each
    // is closed at the bound.
    for sent in [&[][..], &header[..10], &header[..]] {
        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let start = std::time::Instant::now();
        tcp.write_all(sent).await.unwrap();
        let mut buf = [0u8; 16];
        let read = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::io::AsyncReadExt::read(&mut tcp, &mut buf),
        )
        .await;
        let took = start.elapsed();
        assert!(
            matches!(read, Ok(Ok(0) | Err(_))),
            "{} bytes sent: {read:?}",
            sent.len()
        );
        assert!(
            took >= Duration::from_millis(300) && took < Duration::from_millis(1500),
            "{} bytes sent: {took:?}",
            sent.len()
        );
    }
    https.stop(Duration::from_millis(10));
    // One bound for the header and the handshake together, not one per
    // step: a header that takes 1.5 s of a 2 s bound leaves 0.5 s for the
    // ClientHello (per step it would be closed at 3.5 s).
    let (https, _ca, addr) = proxied(
        "127.0.0.1",
        super::listen::Limits {
            handshake: Duration::from_secs(2),
            ..limits
        },
    );
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let start = std::time::Instant::now();
    tcp.write_all(&header[..10]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    tcp.write_all(&header[10..]).await.unwrap();
    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::io::AsyncReadExt::read(&mut tcp, &mut buf),
    )
    .await;
    let took = start.elapsed();
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    assert!(
        took >= Duration::from_millis(1800) && took < Duration::from_millis(3000),
        "{took:?}"
    );
    // A direct listener's silent client is closed at the handshake bound.
    let (direct, _ca, addr) = bounded(limits);
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let start = std::time::Instant::now();
    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::io::AsyncReadExt::read(&mut tcp, &mut buf),
    )
    .await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(300) && took < Duration::from_millis(1500),
        "{took:?}"
    );
    https.stop(Duration::from_millis(10));
    direct.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_proxied_address_is_bound_and_shown_with_the_others() {
    let pem = self_signed(NAME).unwrap();
    let https = Arc::new(Https::new(&pem).unwrap());
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = free.local_addr().unwrap();
    drop(free);
    let mut config = cfg();
    config.proxied = vec![addr];
    let state = Arc::new(State::new(&config));
    let proxied = || state.snapshot(now_secs()).proxied[0].clone();
    assert_eq!(proxied().addr, addr.to_string());
    assert!(!proxied().bound);
    bind_and_serve_every(
        addr,
        super::listen::Kind::Proxied,
        Arc::clone(&https),
        who_router(),
        Arc::clone(&state),
        Duration::from_millis(50),
    );
    for _ in 0..200 {
        if proxied().bound {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(proxied().bound, "{:?}", proxied());
    assert!(state.snapshot(now_secs()).listen.iter().all(|l| !l.bound));
    // It takes the header (the self-signed certificate is not trusted by
    // the test CA: the TLS step fails, after the header was read)...
    let ca = TestCa::new();
    let header = proxy_v2("10.77.9.31:50000", "10.77.9.25:443");
    let error = connect_proxied(addr, &header, NAME, &ca.pem)
        .await
        .unwrap_err();
    assert!(
        error.contains("certificate") || error.contains("issuer"),
        "{error}"
    );
    // ...and closes a client without one before any certificate.
    let error = connect(addr, NAME, &ca.pem).await.unwrap_err();
    assert!(!error.contains("certificate"), "{error}");
    https.stop(Duration::from_millis(10));
}

#[test]
fn proxied_addresses_are_loopback_and_take_no_port_twice() {
    let bind: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    let text = "listen = [\"10.77.9.25:2053\", \"127.0.0.1:2053\"]\nproxied = [\"127.0.0.1:2054\"]\nname = \"dcontroller.example.org\"\n";
    let parsed: Config = toml::from_str(text).unwrap();
    assert_eq!(parsed.proxied, vec!["127.0.0.1:2054".parse().unwrap()]);
    assert_eq!(check(&parsed, bind), Ok(()));
    // Without the key: none.
    assert!(cfg().proxied.is_empty());
    let refused = |proxied: &[&str], why: &str| {
        let mut c = cfg();
        c.proxied = proxied.iter().map(|a| a.parse().unwrap()).collect();
        let error = check(&c, bind).unwrap_err();
        assert!(error.contains(why), "{proxied:?}: {error} (wanted {why})");
    };
    // A LAN client must never reach a listener that believes its header.
    for lan in [
        "10.77.9.25:2054",
        "0.0.0.0:2054",
        "[::]:2054",
        "[::ffff:10.0.0.1]:2054",
    ] {
        refused(&[lan], "a loopback address");
    }
    refused(&["127.0.0.1:0"], "port 0");
    refused(&["127.0.0.1:8080"], "takes the bind 127.0.0.1:8080");
    refused(&["127.0.0.1:8443"], "takes 127.0.0.1:8443 again");
    refused(&["[::ffff:127.0.0.1]:8443"], "takes 127.0.0.1:8443 again");
    refused(
        &["127.0.0.1:2054", "127.0.0.1:2054"],
        "takes 127.0.0.1:2054 again",
    );
    // Accepted: IPv6 loopback, two of them.
    let mut ok = cfg();
    ok.proxied = vec![
        "127.0.0.1:2054".parse().unwrap(),
        "[::1]:2055".parse().unwrap(),
    ];
    assert_eq!(check(&ok, bind), Ok(()));
    // /healthz shows them apart from `listen`, bound or not.
    let state = State::new(&ok);
    state.set_listen("[::1]:2055".parse().unwrap(), None);
    state.set_listen(
        "127.0.0.1:2054".parse().unwrap(),
        Some("binding 127.0.0.1:2054: Address already in use".into()),
    );
    let s = state.snapshot(0);
    assert!(s.listen.iter().all(|l| !l.bound && l.error.is_none()));
    assert_eq!(
        s.proxied,
        vec![
            ListenStatus {
                addr: "127.0.0.1:2054".into(),
                bound: false,
                error: Some("binding 127.0.0.1:2054: Address already in use".into()),
            },
            ListenStatus {
                addr: "[::1]:2055".into(),
                bound: true,
                error: None,
            },
        ]
    );
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["proxied"][1]["addr"], "[::1]:2055");
    assert_eq!(json["proxied"][1]["bound"], true);
}
