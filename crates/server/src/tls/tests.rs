//! Tests of the TLS side (#247): the certificates and their store
//! (fohmixer's `tls.rs` tests), the listeners, `[tls]`'s check and the
//! status.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use super::cert::*;
use super::doubles::test_ca::TestCa;
use super::listen::{Https, bind_and_serve_every};
use super::*;

const NAME: &str = "dc.example.org";
const DAY: i64 = 24 * 60 * 60;

/// A TLS connection to `addr` for `name` (SNI) that trusts only the CA
/// `ca_pem`, once its handshake is done.
pub(crate) async fn connect(
    addr: SocketAddr,
    name: &str,
    ca_pem: &str,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    connect_alpn(addr, name, ca_pem, Vec::new()).await
}

/// [`connect`] offering the ALPN protocols `alpn`.
async fn connect_alpn(
    addr: SocketAddr,
    name: &str,
    ca_pem: &str,
    alpn: Vec<Vec<u8>>,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let tcp = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|e| e.to_string())?;
    connect_over(tcp, name, ca_pem, alpn).await
}

/// [`connect`] over a socket with a small receive buffer: a client that
/// takes its answers slowly (or never).
async fn connect_small(
    addr: SocketAddr,
    name: &str,
    ca_pem: &str,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let socket = tokio::net::TcpSocket::new_v4().map_err(|e| e.to_string())?;
    socket
        .set_recv_buffer_size(2048)
        .map_err(|e| e.to_string())?;
    let tcp = socket.connect(addr).await.map_err(|e| e.to_string())?;
    connect_over(tcp, name, ca_pem, Vec::new()).await
}

/// A TLS handshake over `tcp` for `name` that trusts only `ca_pem`.
async fn connect_over(
    tcp: tokio::net::TcpStream,
    name: &str,
    ca_pem: &str,
    alpn: Vec<Vec<u8>>,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    use rustls::pki_types::pem::PemObject as _;
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap())
        .unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn;
    let server = rustls::pki_types::ServerName::try_from(name.to_owned()).unwrap();
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(server, tcp)
        .await
        .map_err(|e| e.to_string())
}

/// A TLS handshake with `addr` for `name` that trusts only the CA
/// `ca_pem`: what the certificate the server presents covers and until
/// when, or why the handshake failed.
pub(crate) async fn handshake(
    addr: SocketAddr,
    name: &str,
    ca_pem: &str,
) -> Result<CertInfo, String> {
    let stream = connect(addr, name, ca_pem).await?;
    let leaf = stream.get_ref().1.peer_certificates().unwrap()[0].clone();
    let pem = format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &leaf)
    );
    cert_info(&pem)
}

/// One HTTP/1.1 GET over a TLS connection: the answer's text.
async fn get_over(
    mut stream: tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    path: &str,
    headers: &str,
) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {NAME}\r\n{headers}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap_or_default();
    String::from_utf8_lossy(&answer).into_owned()
}

fn cfg() -> Config {
    Config {
        listen: vec![
            "10.77.9.25:8443".parse().unwrap(),
            "127.0.0.1:8443".parse().unwrap(),
        ],
        proxied: Vec::new(),
        name: "dcontroller.example.org".into(),
        token_file: default_token_file(),
        store: default_store(),
        directory: default_directory(),
        email: None,
        propagation_s: default_propagation_s(),
        cloudflare_api: default_cloudflare_api(),
    }
}

#[test]
fn the_info_names_the_certificate_and_its_end() {
    let ca = TestCa::new();
    let end = now_secs() + 90 * DAY;
    let (chain, _) = ca.leaf(&[NAME, "other.example.org"], now_secs() - DAY, end);
    let info = cert_info(&chain).unwrap();
    assert_eq!(
        info.names,
        vec![NAME.to_owned(), "other.example.org".to_owned()]
    );
    assert_eq!(info.not_after, end);
    assert!(info.covers(NAME));
    assert!(info.covers("DC.example.ORG"));
    assert!(!info.covers("example.org"));
    assert!(!info.covers("x.dc.example.org"));
    // The chain's first certificate counts (a leaf, then the CA).
    let with_ca = format!("{chain}{}", ca.pem);
    assert_eq!(cert_info(&with_ca).unwrap(), info);
    let ca_info = cert_info(&ca.pem).unwrap();
    assert!(ca_info.names.is_empty(), "no names: {ca_info:?}");
}

#[test]
fn bad_chains_are_errors() {
    assert_eq!(cert_info("").unwrap_err(), "the chain holds no certificate");
    let error =
        cert_info("-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----\n").unwrap_err();
    assert!(error.starts_with("the chain does not parse"), "{error}");
    let garbage = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    assert!(
        cert_info(garbage)
            .unwrap_err()
            .starts_with("the certificate does not parse")
    );
}

#[test]
fn renewal_is_due_under_thirty_days() {
    let info = |left: i64| CertInfo {
        names: vec![],
        not_after: 1_000_000_000 + left,
    };
    let at = 1_000_000_000;
    assert!(!info(30 * DAY).renewal_due(at));
    assert!(info(30 * DAY - 1).renewal_due(at));
    assert!(info(-DAY).renewal_due(at));
    assert_eq!(RENEW_BEFORE_SECS, 2_592_000);
    assert_eq!(info(30 * DAY).days_left(at), 30);
    assert_eq!(info(30 * DAY - 1).days_left(at), 29);
    assert_eq!(info(0).days_left(at), 0);
    assert_eq!(info(-1).days_left(at), -1);
    assert_eq!(info(DAY + 1).days_left(at + 1), 1);
}

#[test]
fn a_matching_pair_makes_a_config_and_a_foreign_key_does_not() {
    let ca = TestCa::new();
    let (chain, key) = ca.leaf(&[NAME], now_secs() - DAY, now_secs() + 90 * DAY);
    let config = server_config(certified_key(&chain, &key).unwrap()).unwrap();
    assert_eq!(config.alpn_protocols, vec![b"http/1.1".to_vec()]);
    let (_, other_key) = ca.leaf(&[NAME], now_secs() - DAY, now_secs() + 90 * DAY);
    let error = certified_key(&chain, &other_key).unwrap_err();
    assert!(
        error.starts_with("the certificate and the key do not go together"),
        "{error}"
    );
    assert!(
        certified_key(&chain, "not a key")
            .unwrap_err()
            .starts_with("the private key does not parse")
    );
    assert!(certified_key("", &key).is_err());
    let pem = checked(chain.clone(), key.clone(), NAME).unwrap();
    assert_eq!(pem.info.names, vec![NAME.to_owned()]);
    assert_eq!(
        checked(chain, key, "other.example.org").unwrap_err(),
        "the certificate names [\"dc.example.org\"], not other.example.org"
    );
    let shown = format!("{pem:?}");
    assert!(!shown.contains("PRIVATE KEY"), "Debug never shows the key");
    assert!(
        shown.starts_with("Pem { info: CertInfo { names: [\"dc.example.org\"]"),
        "Debug shows what the certificate covers: {shown}"
    );
}

#[test]
fn the_self_signed_certificate_covers_the_name_for_a_year() {
    let now = now_secs();
    let pem = self_signed(NAME).unwrap();
    assert_eq!(pem.info.names, vec![NAME.to_owned()]);
    assert!((pem.info.not_after - (now + SELF_SIGNED_SECS)).abs() < 60);
    assert!(!pem.info.renewal_due(now));
    // Its key goes with it; two are never the same.
    certified_key(&pem.chain, &pem.key).unwrap();
    assert_ne!(self_signed(NAME).unwrap().key, pem.key);
}

#[test]
fn the_store_saves_and_loads_a_checked_pair() {
    let dir = tempfile::tempdir().unwrap();
    let store = CertStore::new(&dir.path().join("tls"));
    assert!(store.load(NAME).unwrap().is_none());
    let ca = TestCa::new();
    let (chain, key) = ca.leaf(&[NAME], now_secs() - DAY, now_secs() + 90 * DAY);
    // The chain with the CA after the leaf, as a CA sends it.
    let chain = format!("{chain}{}", ca.pem);
    let pem = checked(chain, key, NAME).unwrap();
    store.save(&pem).unwrap();
    assert_eq!(store.path(), dir.path().join("tls").join("tls.pem"));
    let loaded = store.load(NAME).unwrap().unwrap().unwrap();
    assert_eq!(loaded.info, pem.info);
    assert_eq!(loaded.chain.matches("BEGIN CERTIFICATE").count(), 2);
    assert_eq!(loaded.key.matches("PRIVATE KEY-----").count(), 2);
    assert!(
        !loaded.chain.contains("PRIVATE KEY"),
        "the key is never in the chain"
    );
    // Both in one file: no other file, no temporary left.
    store.save(&pem).unwrap();
    let left: Vec<_> = std::fs::read_dir(store.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, vec!["tls.pem".to_owned()]);
    // Another configured name: the stored one is refused, not served.
    assert!(store.load("new.example.org").unwrap().unwrap().is_err());
    // A file with a key that is not the chain's is refused (never served).
    let (_, other_key) = ca.leaf(&[NAME], now_secs() - DAY, now_secs() + 90 * DAY);
    std::fs::write(store.path(), format!("{other_key}{}", pem.chain)).unwrap();
    let error = store.load(NAME).unwrap().unwrap().unwrap_err();
    assert!(error.contains("do not go together"), "{error}");
    // Only a chain, no key: refused too.
    std::fs::write(store.path(), &pem.chain).unwrap();
    assert!(store.load(NAME).unwrap().unwrap().is_err());
    // An unreadable file is an error.
    std::fs::remove_file(store.path()).unwrap();
    assert!(store.load(NAME).unwrap().is_none());
    std::fs::create_dir(store.path()).unwrap();
    assert!(store.load(NAME).is_err());
}

#[test]
fn the_store_tells_whether_it_can_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = CertStore::new(&dir.path().join("a").join("tls"));
    assert_eq!(store.writable(), Ok(()));
    assert!(store.dir().is_dir());
    assert_eq!(
        std::fs::read_dir(store.dir()).unwrap().count(),
        0,
        "the probe goes"
    );
    // A folder under a file cannot be made.
    std::fs::write(dir.path().join("file"), b"x").unwrap();
    let blocked = CertStore::new(&dir.path().join("file").join("tls"));
    let error = blocked.writable().unwrap_err();
    assert!(
        error.starts_with("the store ") && error.contains("cannot be written"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn the_stored_key_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let ca = TestCa::new();
    let (chain, key) = ca.leaf(&[NAME], now_secs() - DAY, now_secs() + 90 * DAY);
    let store = CertStore::new(&dir.path().join("tls"));
    store.save(&checked(chain, key, NAME).unwrap()).unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&store.path()), 0o600);
    assert_eq!(mode(store.dir()), 0o700);
    // A temporary file a crashed write left does not block the next one.
    std::fs::write(store.path().with_extension("new"), b"stale").unwrap();
    replace(&store.path(), b"x", 0o600).unwrap();
    assert_eq!(std::fs::read(store.path()).unwrap(), b"x");
    assert!(!store.path().with_extension("new").exists());
}

/// Listeners with short bounds on a free loopback port, a CA, and the port.
fn bounded(limits: super::listen::Limits) -> (Arc<Https>, TestCa, SocketAddr) {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Arc::new(Https::with_limits(&checked(chain, key, NAME).unwrap(), limits).unwrap());
    let router = axum::Router::new().route("/", axum::routing::get(|| async { "ok" }));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    https.serve(l, router).unwrap();
    (https, ca, addr)
}

/// How long until the server closes `stream` (a read sees the end or an
/// error), at most `bound`; `None` when it stays open.
async fn closed_within(
    stream: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    bound: Duration,
) -> Option<Duration> {
    use tokio::io::AsyncReadExt as _;
    let start = std::time::Instant::now();
    let mut buf = [0u8; 256];
    tokio::time::timeout(bound, async {
        loop {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    })
    .await
    .ok()
    .map(|()| start.elapsed())
}

#[tokio::test]
async fn a_client_that_dribbles_its_request_head_is_cut() {
    use tokio::io::AsyncWriteExt as _;
    let (https, ca, addr) = bounded(super::listen::Limits {
        max_connections: 8,
        handshake: super::listen::HANDSHAKE,
        header_read: Duration::from_millis(400),
        idle: Duration::from_secs(30),
    });
    // A whole request is answered.
    let page = get_over(connect(addr, NAME, &ca.pem).await.unwrap(), "/", "").await;
    assert!(
        page.starts_with("HTTP/1.1 200") && page.ends_with("ok"),
        "{page}"
    );
    // A head sent a byte every 100 ms (each byte keeps the connection busy)
    // is cut at the head's bound, long before it ends.
    let stream = connect(addr, NAME, &ca.pem).await.unwrap();
    let (mut reader, mut writer) = tokio::io::split(stream);
    let dribble = tokio::spawn(async move {
        let head = format!(
            "GET / HTTP/1.1\r\nHost: {NAME}\r\nX-Slow: {}\r\n\r\n",
            "a".repeat(60)
        );
        let start = std::time::Instant::now();
        for byte in head.bytes() {
            if writer.write_all(&[byte]).await.is_err() || writer.flush().await.is_err() {
                return Some(start.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        None
    });
    let start = std::time::Instant::now();
    let mut buf = Vec::new();
    let read = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf),
    )
    .await;
    let took = start.elapsed();
    assert!(read.is_ok(), "the connection stayed open for 5 s");
    assert!(
        took >= Duration::from_millis(300) && took < Duration::from_secs(2),
        "{took:?}"
    );
    assert!(
        !String::from_utf8_lossy(&buf).contains("200 OK"),
        "never answered: {buf:?}"
    );
    dribble.abort();
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_connection_that_moves_nothing_is_closed_at_the_idle_bound() {
    let (https, ca, addr) = bounded(super::listen::Limits {
        max_connections: 8,
        handshake: super::listen::HANDSHAKE,
        header_read: Duration::from_secs(30),
        idle: Duration::from_millis(400),
    });
    let mut silent = connect(addr, NAME, &ca.pem).await.unwrap();
    let took = closed_within(&mut silent, Duration::from_secs(5)).await;
    let took = took.expect("the idle connection stayed open");
    assert!(took < Duration::from_secs(2), "{took:?}");
    https.stop(Duration::from_millis(10));
}

/// Waits up to `bound` for a connection to `addr` to get through its
/// handshake (a place under the cap): how long it took.
async fn a_place_within(addr: SocketAddr, ca: &str, bound: Duration) -> Option<Duration> {
    let start = std::time::Instant::now();
    while start.elapsed() < bound {
        if let Ok(Ok(_)) =
            tokio::time::timeout(Duration::from_secs(1), connect(addr, NAME, ca)).await
        {
            return Some(start.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

#[tokio::test]
async fn a_client_that_never_reads_its_answers_is_cut_at_the_idle_bound() {
    use tokio::io::AsyncWriteExt as _;
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Https::with_limits(
        &checked(chain, key, NAME).unwrap(),
        super::listen::Limits {
            max_connections: 1,
            handshake: super::listen::HANDSHAKE,
            header_read: Duration::from_secs(30),
            idle: Duration::from_millis(500),
        },
    )
    .unwrap();
    let big = vec![b'a'; 8 * 1024 * 1024];
    let router = axum::Router::new().route(
        "/big",
        axum::routing::get(move || {
            let body = big.clone();
            async move { body }
        }),
    );
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    https.serve(l, router).unwrap();
    // Two pipelined requests of a large answer, and never a read: the
    // server's writes wait for good.
    let mut stalled = connect_small(addr, NAME, &ca.pem).await.unwrap();
    let pipelined = format!("GET /big HTTP/1.1\r\nHost: {NAME}\r\n\r\n").repeat(2);
    stalled.write_all(pipelined.as_bytes()).await.unwrap();
    stalled.flush().await.unwrap();
    // The only place comes free once nothing moved for the idle bound.
    let freed = a_place_within(addr, &ca.pem, Duration::from_secs(10)).await;
    let freed = freed.expect("the stalled connection kept its place");
    assert!(freed < Duration::from_secs(5), "{freed:?}");
    drop(stalled);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn each_listener_has_its_own_cap() {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Https::with_limits(
        &checked(chain, key, NAME).unwrap(),
        super::listen::Limits {
            max_connections: 1,
            handshake: super::listen::HANDSHAKE,
            header_read: Duration::from_secs(30),
            idle: Duration::from_secs(30),
        },
    )
    .unwrap();
    let mut addrs = Vec::new();
    for _ in 0..2 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        addrs.push(l.local_addr().unwrap());
        https.serve(l, axum::Router::new()).unwrap();
    }
    let (lan, tunnel) = (addrs[0], addrs[1]);
    // The LAN listener is full...
    let _held = connect(lan, NAME, &ca.pem).await.unwrap();
    assert!(connect(lan, NAME, &ca.pem).await.is_err());
    // ...the loopback one (the tunnel's origin) still takes a connection.
    let page = get_over(connect(tunnel, NAME, &ca.pem).await.unwrap(), "/", "").await;
    assert!(page.starts_with("HTTP/1.1 404"), "{page}");
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn connections_over_the_cap_are_closed_until_one_ends() {
    let (https, ca, addr) = bounded(super::listen::Limits {
        max_connections: 2,
        handshake: super::listen::HANDSHAKE,
        header_read: Duration::from_secs(30),
        idle: Duration::from_secs(30),
    });
    let first = connect(addr, NAME, &ca.pem).await.unwrap();
    let _second = connect(addr, NAME, &ca.pem).await.unwrap();
    // The third is closed before its handshake.
    assert!(connect(addr, NAME, &ca.pem).await.is_err());
    // One ends: its place is free again.
    drop(first);
    let mut third = None;
    for _ in 0..100 {
        if let Ok(s) = connect(addr, NAME, &ca.pem).await {
            third = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let page = get_over(third.expect("a place came free"), "/", "").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn the_listeners_speak_http1_only_and_stop_when_asked() {
    let (https, ca, addr) = bounded(super::listen::Limits::default());
    // A client that offers HTTP/2 first gets HTTP/1.1.
    let stream = connect_alpn(
        addr,
        NAME,
        &ca.pem,
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    )
    .await
    .unwrap();
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
    // An HTTP/2 preface is no request.
    let page = {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut s = stream;
        s.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
            .await
            .unwrap();
        let mut answer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), s.read_to_end(&mut answer)).await;
        String::from_utf8_lossy(&answer).into_owned()
    };
    assert!(!page.contains("200 OK"), "{page}");
    https.stop(Duration::from_millis(10));
    assert!(https.stopped(Duration::from_secs(5)).await);
    assert!(connect(addr, NAME, &ca.pem).await.is_err(), "stopped");
}

#[tokio::test]
async fn every_listener_serves_and_a_new_certificate_is_swapped_in_for_all() {
    let first = TestCa::new();
    let now = now_secs();
    let (chain, key) = first.leaf(&[NAME], now - 3600, now + DAY);
    let https = Arc::new(Https::new(&checked(chain, key, NAME).unwrap()).unwrap());
    let mut addrs = Vec::new();
    for _ in 0..2 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        addrs.push(l.local_addr().unwrap());
        https.serve(l, axum::Router::new()).unwrap();
    }
    for addr in &addrs {
        let served = handshake(*addr, NAME, &first.pem).await.unwrap();
        assert_eq!(served.not_after, now + DAY);
    }
    // A second certificate, of another CA, replaces the first one for the
    // next connection on every listener.
    let second = TestCa::new();
    let (chain, key) = second.leaf(&[NAME], now - 3600, now + 2 * DAY);
    https.set_cert(&checked(chain, key, NAME).unwrap()).unwrap();
    for addr in &addrs {
        assert_eq!(
            handshake(*addr, NAME, &second.pem).await.unwrap().not_after,
            now + 2 * DAY
        );
        assert!(handshake(*addr, NAME, &first.pem).await.is_err());
    }
    // A pair that does not go together is refused and changes nothing.
    let (chain, _) = second.leaf(&[NAME], now - 3600, now + 3 * DAY);
    let (_, other_key) = second.leaf(&[NAME], now - 3600, now + 3 * DAY);
    let bad = Pem {
        info: cert_info(&chain).unwrap(),
        chain,
        key: other_key,
    };
    assert!(https.set_cert(&bad).is_err());
    assert_eq!(
        handshake(addrs[0], NAME, &second.pem)
            .await
            .unwrap()
            .not_after,
        now + 2 * DAY
    );
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn the_router_answers_over_tls_and_marks_its_peer() {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Https::new(&checked(chain, key, NAME).unwrap()).unwrap();
    let router = axum::Router::new().route(
        "/who",
        axum::routing::get(|headers: axum::http::HeaderMap| async move {
            format!(
                "lan={:?} user={:?}",
                super::peer::lan(&headers),
                headers.get("cf-access-authenticated-user-email")
            )
        }),
    );
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    https.serve(l, router).unwrap();
    // A loopback peer (cloudflared on the box) keeps its Access header and
    // is no LAN client, whatever it sends.
    let page = get_over(
        connect(addr, NAME, &ca.pem).await.unwrap(),
        "/who",
        "cf-access-authenticated-user-email: op@example.org\r\nx-dcontroller-lan: 1.2.3.4\r\n",
    )
    .await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(
        page.contains("lan=None user=Some(\"op@example.org\")"),
        "{page}"
    );
    https.stop(Duration::from_millis(10));
}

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
    // step: a header that takes 700 ms of a 1 s bound leaves 300 ms for
    // the ClientHello (per step it would be closed at 1.7 s).
    let (https, _ca, addr) = proxied(
        "127.0.0.1",
        super::listen::Limits {
            handshake: Duration::from_secs(1),
            ..limits
        },
    );
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let start = std::time::Instant::now();
    tcp.write_all(&header[..10]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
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
        took >= Duration::from_millis(900) && took < Duration::from_millis(1400),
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

#[tokio::test]
async fn an_address_that_does_not_bind_is_shown_and_tried_again() {
    let pem = self_signed(NAME).unwrap();
    let https = Arc::new(Https::new(&pem).unwrap());
    // The port is taken until the holder goes.
    let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = holder.local_addr().unwrap();
    let mut config = cfg();
    config.listen = vec![addr];
    let state = Arc::new(State::new(&config));
    bind_and_serve_every(
        addr,
        super::listen::Kind::Direct,
        Arc::clone(&https),
        axum::Router::new(),
        Arc::clone(&state),
        Duration::from_millis(50),
    );
    let listen = || state.snapshot(now_secs()).listen[0].clone();
    for _ in 0..100 {
        if listen().error.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let l = listen();
    assert_eq!(l.addr, addr.to_string());
    assert!(!l.bound);
    assert!(
        l.error
            .as_deref()
            .unwrap()
            .starts_with(&format!("binding {addr}: ")),
        "{l:?}"
    );
    drop(holder);
    for _ in 0..200 {
        if listen().bound {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(listen().error, None);
    assert!(listen().bound);
    // It serves the self-signed certificate (a client that skips the
    // check sees it; one that trusts only a CA does not).
    let ca = TestCa::new();
    assert!(handshake(addr, NAME, &ca.pem).await.is_err());
    https.stop(Duration::from_millis(10));
}

#[test]
fn tls_config_defaults_and_its_check() {
    let bind: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    let text =
        "listen = [\"10.77.9.25:8443\", \"127.0.0.1:8443\"]\nname = \"dcontroller.example.org\"\n";
    let parsed: Config = toml::from_str(text).unwrap();
    assert_eq!(parsed, cfg());
    assert_eq!(
        parsed.token_file,
        std::path::Path::new("/etc/dcontroller/acme.token")
    );
    assert_eq!(
        parsed.store,
        std::path::Path::new("/var/lib/dcontroller/tls")
    );
    assert_eq!(parsed.directory, LETS_ENCRYPT);
    assert_eq!(
        parsed.cloudflare_api,
        "https://api.cloudflare.com/client/v4"
    );
    assert_eq!(parsed.propagation_s, 20);
    assert_eq!(check(&parsed, bind), Ok(()));
    assert!(
        toml::from_str::<Config>("name = \"a.example.org\"\n").is_err(),
        "listen is needed"
    );
    assert!(
        toml::from_str::<Config>(&format!("{text}typo = 1\n")).is_err(),
        "unknown keys are refused"
    );
    let refused = |change: &dyn Fn(&mut Config), why: &str| {
        let mut c = cfg();
        change(&mut c);
        let error = check(&c, bind).unwrap_err();
        assert!(error.contains(why), "{error} (wanted {why})");
    };
    refused(&|c| c.name = "localhost".into(), "a DNS name");
    refused(&|c| c.name = "dc.example.org.".into(), "a DNS name");
    refused(&|c| c.name = "*.example.org".into(), "a DNS name");
    refused(&|c| c.listen.clear(), "at least one ip:port");
    refused(
        &|c| c.listen = vec!["127.0.0.1:0".parse().unwrap()],
        "port 0",
    );
    refused(&|c| c.listen = vec![bind], "takes the bind 127.0.0.1:8080");
    refused(
        &|c| c.listen.push("127.0.0.1:8443".parse().unwrap()),
        "takes 127.0.0.1:8443 again",
    );
    // Every address of the box (the Dante leg too) is never a listen
    // address: the LAN address is named.
    for every in [
        "0.0.0.0:8443",
        "[::]:8443",
        "0.0.0.0:9443",
        "[::ffff:0.0.0.0]:8443",
    ] {
        refused(
            &|c| c.listen = vec![every.parse().unwrap()],
            "name the box's LAN address",
        );
    }
    // An IPv4 address mapped into IPv6 is the IPv4 one: it clashes.
    refused(
        &|c| c.listen.push("[::ffff:127.0.0.1]:8443".parse().unwrap()),
        "takes 127.0.0.1:8443 again",
    );
    refused(
        &|c| c.listen = vec!["[::ffff:127.0.0.1]:8080".parse().unwrap()],
        "takes the bind 127.0.0.1:8080",
    );
    // A listen address on the bind's port of an every-address bind
    // (`allow_remote`, also written mapped) takes it.
    for every in ["0.0.0.0:8080", "[::ffff:0.0.0.0]:8080"] {
        let mut c = cfg();
        c.listen = vec!["10.77.9.25:8080".parse().unwrap()];
        assert!(
            check(&c, every.parse().unwrap())
                .unwrap_err()
                .contains("takes the bind"),
            "{every}"
        );
    }
    refused(
        &|c| c.directory = "http://acme.example.org/directory".into(),
        "[tls] directory",
    );
    refused(&|c| c.directory = "ftp://x".into(), "[tls] directory");
    refused(
        &|c| c.cloudflare_api = "http://10.0.0.1/client/v4".into(),
        "[tls] cloudflare_api",
    );
    refused(&|c| c.email = Some("not mail".into()), "[tls] email");
    refused(&|c| c.propagation_s = 601, "above 600");
    refused(&|c| c.token_file = std::path::PathBuf::new(), "paths");
    // Accepted: a loopback double, a contact, the longest wait, another port.
    let mut ok = cfg();
    ok.directory = "http://127.0.0.1:18720/directory".into();
    ok.cloudflare_api = "http://localhost:18721/client/v4".into();
    ok.email = Some("owner@example.org".into());
    ok.propagation_s = 600;
    ok.listen.push("10.77.9.25:9443".parse().unwrap());
    assert_eq!(check(&ok, bind), Ok(()));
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

#[test]
fn the_status_reports_the_certificate_and_what_happened() {
    let state = State::new(&cfg());
    let now = 1_000_000_000;
    let empty = state.snapshot(now);
    assert_eq!(empty.name, "dcontroller.example.org");
    assert_eq!(empty.source, Source::SelfSigned);
    assert_eq!(
        empty.listen,
        vec![
            ListenStatus {
                addr: "10.77.9.25:8443".into(),
                bound: false,
                error: None
            },
            ListenStatus {
                addr: "127.0.0.1:8443".into(),
                bound: false,
                error: None
            },
        ]
    );
    assert_eq!(
        (
            empty.last_attempt,
            empty.last_issued,
            empty.error,
            empty.failures
        ),
        (None, None, None, 0)
    );
    state.serving(
        Source::SelfSigned,
        CertInfo {
            names: vec!["dcontroller.example.org".into()],
            not_after: now + 365 * DAY,
        },
    );
    state.set_cert_error("the chain holds no certificate".into());
    state.set_listen("127.0.0.1:8443".parse().unwrap(), None);
    state.set_listen(
        "10.77.9.25:8443".parse().unwrap(),
        Some("binding 10.77.9.25:8443: Cannot assign requested address".into()),
    );
    state.attempt(now);
    assert_eq!(state.acme_failed("first".into()), (1, false));
    assert_eq!(state.acme_failed("second".into()), (2, false));
    assert_eq!(state.acme_failed("second".into()), (3, true));
    state.set_next_attempt(Some(now + 240));
    let s = state.snapshot(now);
    assert_eq!((s.not_after, s.days_left), (now + 365 * DAY, 365));
    assert_eq!(
        s.cert_error.as_deref(),
        Some("the chain holds no certificate")
    );
    assert!(s.listen[1].bound && !s.listen[0].bound);
    assert_eq!(
        (
            s.last_attempt,
            s.error.as_deref(),
            s.failures,
            s.next_attempt
        ),
        (Some(now), Some("second"), 3, Some(now + 240))
    );
    // The JSON /healthz carries: values, the source in kebab case.
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["source"], "self-signed");
    assert_eq!(json["listen"][0]["addr"], "10.77.9.25:8443");
    assert_eq!(json["store_error"], serde_json::Value::Null);
    // A served certificate the store refused, then stored.
    state.set_store_error(Some("storing the certificate x: denied".into()));
    assert_eq!(
        state.snapshot(now).store_error.as_deref(),
        Some("storing the certificate x: denied")
    );
    state.set_store_error(None);
    assert_eq!(state.snapshot(now).store_error, None);
    assert_eq!(state.served().0, Source::SelfSigned);
    // An issued certificate clears the store's error; a success the
    // attempt's error and count.
    state.serving(
        Source::Issued,
        CertInfo {
            names: vec!["dcontroller.example.org".into()],
            not_after: now + 90 * DAY,
        },
    );
    state.acme_ok(now + 5);
    state.set_next_attempt(None);
    let s = state.snapshot(now);
    assert_eq!(serde_json::to_value(s.source).unwrap(), "issued");
    assert_eq!(
        (
            s.cert_error,
            s.error,
            s.failures,
            s.last_issued,
            s.next_attempt,
            s.days_left
        ),
        (None, None, 0, Some(now + 5), None, 90)
    );
}

#[test]
fn urls_names_and_addresses() {
    assert!(url_allowed(
        "https://acme-v02.api.letsencrypt.org/directory"
    ));
    assert!(url_allowed("http://127.0.0.1:1/x"));
    assert!(url_allowed("http://[::1]:1/x"));
    assert!(url_allowed("http://localhost/x"));
    assert!(!url_allowed("http://10.0.0.1/x"));
    assert!(!url_allowed("http://example.org/x"));
    assert!(!url_allowed("https://"));
    assert!(!url_allowed("not a url"));
    assert!(is_dns_name("dcontroller.newlevel.media"));
    assert!(!is_dns_name("dcontroller"));
    assert!(!is_dns_name("-x.example.org"));
    assert!(!is_dns_name("x.123"));
    assert!(is_email("owner@example.org"));
    assert!(!is_email("@example.org"));
    assert!(!is_email("a b@example.org"));
    assert!(!is_email("owner@localhost"));
}
