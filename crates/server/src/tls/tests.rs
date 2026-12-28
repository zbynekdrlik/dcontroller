//! Tests of the TLS side (#247): which certificate is shown (#376: wstack
//! tests how it is got, stored and renewed), the listeners, `[tls]`'s check
//! and the status.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use super::cert::{SELF_SIGNED_SECS, asker, self_signed};
use super::listen::{Https, bind_and_serve_every};
use super::test_ca::TestCa;
use super::*;

pub(super) const NAME: &str = "dc.example.org";
pub(super) const DAY: i64 = 24 * 60 * 60;

#[allow(deprecated)] // as wstack: ring is what builds everywhere here
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// One certificate for every connection.
#[derive(Debug)]
struct Always(Arc<CertifiedKey>);

impl ResolvesServerCert for Always {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

/// What a listener shows `chain` and `key` with.
pub(super) fn showing(chain: &str, key: &str) -> rustls::ServerConfig {
    let chain = CertificateDer::pem_slice_iter(chain.as_bytes())
        .collect::<Result<_, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).unwrap();
    let key = CertifiedKey::from_der(chain, key, &provider()).unwrap();
    wstack_https::config(Arc::new(Always(Arc::new(key)))).unwrap()
}

/// The self-signed certificate alone.
pub(super) fn own() -> rustls::ServerConfig {
    wstack_https::config(Arc::new(Always(self_signed(&[NAME.into()]).unwrap().0))).unwrap()
}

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
pub(super) async fn connect_over(
    tcp: tokio::net::TcpStream,
    name: &str,
    ca_pem: &str,
    alpn: Vec<Vec<u8>>,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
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

/// The end of the certificate that `addr` shows for `name` to whoever trusts
/// only the CA `ca_pem`, or why the handshake failed.
async fn handshake(addr: SocketAddr, name: &str, ca_pem: &str) -> Result<i64, String> {
    let stream = connect(addr, name, ca_pem).await?;
    let leaf = stream.get_ref().1.peer_certificates().unwrap()[0].clone();
    let (_, read) = x509_parser::parse_x509_certificate(&leaf).unwrap();
    Ok(read.validity().not_after.timestamp())
}

/// One HTTP/1.1 GET over a TLS connection: the answer's text.
pub(super) async fn get_over(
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

pub(super) fn cfg() -> Config {
    Config {
        listen: vec![
            "10.77.9.25:8443".parse().unwrap(),
            "127.0.0.1:8443".parse().unwrap(),
        ],
        proxied: Vec::new(),
        name: "dcontroller.example.org".into(),
        also: Vec::new(),
        token_file: default_token_file(),
        store: default_store(),
    }
}

#[test]
fn the_self_signed_certificate_covers_the_name_for_a_year() {
    let now = now_secs();
    let (shown, until) = self_signed(&[NAME.into()]).unwrap();
    assert!((until - (now + SELF_SIGNED_SECS)).abs() < 60);
    let (_, read) = x509_parser::parse_x509_certificate(&shown.cert[0]).unwrap();
    assert_eq!(read.validity().not_after.timestamp(), until);
    let names = read.subject_alternative_name().unwrap().unwrap();
    assert_eq!(
        format!("{:?}", names.value.general_names),
        format!("[DNSName({NAME:?})]")
    );
    // Its key goes with it; two are never the same.
    shown.keys_match().unwrap();
    assert_ne!(self_signed(&[NAME.into()]).unwrap().0.cert, shown.cert);
}

#[test]
fn each_box_asks_under_a_word_of_its_own() {
    let words = ["companion-a\n", "companion-b\n", ""].map(asker);
    assert_eq!(asker("companion-a"), words[0]);
    assert!(words[0] != words[1] && words[1] != words[2], "{words:?}");
    for w in &words {
        let id = w.strip_prefix("dcontroller-").unwrap();
        assert_eq!(id.len(), 8, "{w}");
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "{w}");
    }
}

/// A free loopback address.
fn free() -> SocketAddr {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap()
}

/// [`start`] on two addresses with the store in `dir`, the token in
/// `no.token` there (none, unless the test writes one), and the source of the
/// certificate at the very moment both listen.
async fn started(dir: &std::path::Path) -> (Running, Arc<State>, Vec<SocketAddr>, Source) {
    let config = Config {
        listen: vec![free(), free()],
        name: NAME.into(),
        token_file: dir.join("no.token"),
        store: dir.join("tls"),
        ..cfg()
    };
    let state = Arc::new(State::new(&config));
    let running = start(&config, &state, axum::Router::new()).unwrap();
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        let s = state.snapshot(now_secs());
        if s.listen.iter().all(|l| l.bound) {
            return (running, state, config.listen, s.source);
        }
        // Never a pause: it would give the keeper the time that the
        // listeners have to wait for.
        tokio::task::yield_now().await;
    }
    panic!("not bound: {:?}", state.snapshot(now_secs()));
}

/// Until the keeper says why there is no certificate (it looks for a token
/// only when one is due).
async fn says_why(state: &State) -> Status {
    for _ in 0..1000 {
        let s = state.snapshot(now_secs());
        if s.error.is_some() {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no word: {:?}", state.snapshot(now_secs()));
}

#[tokio::test]
async fn a_stored_certificate_is_shown_from_the_first_connection_on() {
    let dir = tempfile::tempdir().unwrap();
    let ca = TestCa::new();
    let end = now_secs() + 90 * DAY;
    let (chain, key) = ca.leaf(&[NAME], now_secs() - DAY, end);
    let kept = wstack_https::Certificate::read(format!("{key}{chain}"), NAME).unwrap();
    let store = wstack_https::Store::new(&dir.path().join("tls"));
    store.keep_certificate(&kept).unwrap();
    // Several times, as the keeper reads it in a thread of its own.
    for _ in 0..5 {
        let (running, state, addrs, first) = started(dir.path()).await;
        assert_eq!(first, Source::Issued, "before the first connection");
        for addr in addrs {
            assert_eq!(handshake(addr, NAME, &ca.pem).await, Ok(end));
        }
        let s = state.snapshot(end - 30 * DAY);
        assert_eq!((s.source, s.not_after), (Source::Issued, end));
        assert_eq!((s.days_left, s.error), (30, None));
        running.https.stop(Duration::from_millis(10));
        assert!(running.https.stopped(Duration::from_secs(5)).await);
    }
}

#[tokio::test]
async fn each_name_shows_its_own_stored_certificate_from_the_first_connection_on() {
    const OLD: &str = "old.example.org";
    let dir = tempfile::tempdir().unwrap();
    let ca = TestCa::new();
    let store = wstack_https::Store::new(&dir.path().join("tls"));
    let ends = [now_secs() + 90 * DAY, now_secs() + 60 * DAY];
    for (name, end, store) in [
        (NAME, ends[0], store.clone()),
        (OLD, ends[1], store.also(OLD)),
    ] {
        let (chain, key) = ca.leaf(&[name], now_secs() - DAY, end);
        let kept = wstack_https::Certificate::read(format!("{key}{chain}"), name).unwrap();
        store.keep_certificate(&kept).unwrap();
    }
    let config = Config {
        listen: vec![free()],
        name: NAME.into(),
        also: vec![OLD.into()],
        token_file: dir.path().join("no.token"),
        store: dir.path().join("tls"),
        ..cfg()
    };
    let state = Arc::new(State::new(&config));
    let running = start(&config, &state, axum::Router::new()).unwrap();
    while !state.snapshot(now_secs()).listen[0].bound {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        handshake(config.listen[0], NAME, &ca.pem).await,
        Ok(ends[0])
    );
    assert_eq!(handshake(config.listen[0], OLD, &ca.pem).await, Ok(ends[1]));
    let s = state.snapshot(ends[1] - 30 * DAY);
    assert_eq!((s.name.as_str(), s.not_after), (NAME, ends[0]));
    let old = NameStatus {
        name: OLD.into(),
        source: Source::Issued,
        not_after: ends[1],
        days_left: 30,
        error: None,
    };
    assert_eq!(s.also, [old]);
    running.https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn the_token_is_read_from_its_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("no.token"), "not a token\n").unwrap();
    let (running, state, _, _) = started(dir.path()).await;
    let error = says_why(&state).await.error.unwrap();
    let file = dir.path().join("no.token").display().to_string();
    assert!(error.starts_with(&format!("{file}: ")), "{error}");
    assert!(!error.contains("not a token"), "{error}");
    running.https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn without_a_usable_certificate_the_self_signed_one_is_shown_and_why() {
    let ca = TestCa::new();
    let (other, key) = ca.leaf(
        &["other.example.org"],
        now_secs() - DAY,
        now_secs() + 90 * DAY,
    );
    let other = format!("{key}{other}");
    // Nothing stored; one that is for another name.
    for (file, text) in [(None, ""), (Some("certificate.sealed"), other.as_str())] {
        let dir = tempfile::tempdir().unwrap();
        let tls = dir.path().join("tls");
        std::fs::create_dir(&tls).unwrap();
        if let Some(file) = file {
            std::fs::write(tls.join(file), text).unwrap();
        }
        let (running, state, addrs, _) = started(dir.path()).await;
        let error = handshake(addrs[0], NAME, &ca.pem).await.unwrap_err();
        assert!(error.contains("certificate"), "{file:?}: {error}");
        let s = says_why(&state).await;
        assert_eq!(s.source, Source::SelfSigned, "{file:?}");
        assert!((364..=365).contains(&s.days_left), "{s:?}");
        let error = s.error.unwrap();
        assert!(
            error.starts_with("no Cloudflare API token: ")
                || error.contains("the certificate is not for dc.example.org"),
            "{file:?}: {error}"
        );
        running.https.stop(Duration::from_millis(10));
    }
}

/// Listeners with short bounds on a free loopback port, a CA, and the port.
pub(super) fn bounded(limits: super::listen::Limits) -> (Arc<Https>, TestCa, SocketAddr) {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Arc::new(Https::with_limits(showing(&chain, &key), limits));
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
        showing(&chain, &key),
        super::listen::Limits {
            max_connections: 1,
            handshake: super::listen::HANDSHAKE,
            header_read: Duration::from_secs(30),
            idle: Duration::from_millis(500),
        },
    );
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
        showing(&chain, &key),
        super::listen::Limits {
            max_connections: 1,
            handshake: super::listen::HANDSHAKE,
            header_read: Duration::from_secs(30),
            idle: Duration::from_secs(30),
        },
    );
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
async fn the_router_answers_over_tls_and_marks_its_peer() {
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&[NAME], now - 3600, now + DAY);
    let https = Https::new(showing(&chain, &key));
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

#[tokio::test]
async fn an_address_that_does_not_bind_is_shown_and_tried_again() {
    let https = Arc::new(Https::new(own()));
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
    assert_eq!(check(&parsed, bind), Ok(()));
    assert!(
        toml::from_str::<Config>("name = \"a.example.org\"\n").is_err(),
        "listen is needed"
    );
    // `directory`: a key of before, gone with the code that read it.
    for key in ["typo = 1", "directory = \"https://ca.example.org\""] {
        assert!(
            toml::from_str::<Config>(&format!("{text}{key}\n")).is_err(),
            "unknown keys are refused: {key}"
        );
    }
    let refused = |change: &dyn Fn(&mut Config), why: &str| {
        let mut c = cfg();
        change(&mut c);
        let error = check(&c, bind).unwrap_err();
        assert!(error.contains(why), "{error} (wanted {why})");
    };
    refused(&|c| c.name = "localhost".into(), "a DNS name");
    refused(&|c| c.name = "dc.example.org.".into(), "a DNS name");
    refused(&|c| c.name = "*.example.org".into(), "a DNS name");
    refused(&|c| c.also = vec!["old".into()], "also \"old\": a DNS name");
    let twice = |c: &mut Config| c.also = vec!["DController.example.org".into()];
    refused(&twice, "named twice");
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
    refused(&|c| c.token_file = std::path::PathBuf::new(), "paths");
    // Accepted: another port of an address.
    let mut ok = cfg();
    ok.listen.push("10.77.9.25:9443".parse().unwrap());
    assert_eq!(check(&ok, bind), Ok(()));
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
    assert_eq!(empty.error, None);
    state.own(now + 365 * DAY);
    state.set_listen("127.0.0.1:8443".parse().unwrap(), None);
    state.set_listen(
        "10.77.9.25:8443".parse().unwrap(),
        Some("binding 10.77.9.25:8443: Cannot assign requested address".into()),
    );
    let told = |until: Option<i64>, error: Option<&str>| wstack_https::Https {
        name: "dcontroller.example.org".into(),
        until: until.map(|u| u.try_into().unwrap()),
        error: error.map(str::to_owned),
    };
    state.told(told(None, Some("no token")));
    let s = state.snapshot(now);
    assert_eq!((s.not_after, s.days_left), (now + 365 * DAY, 365));
    assert_eq!(s.error.as_deref(), Some("no token"));
    assert!(s.listen[1].bound && !s.listen[0].bound);
    // The JSON /healthz carries: values, the source in kebab case.
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["source"], "self-signed");
    assert_eq!(json["listen"][0]["addr"], "10.77.9.25:8443");
    // The first certificate: its own end counts, whole days, negative once
    // it is over.
    state.told(told(Some(now + 90 * DAY), None));
    let s = state.snapshot(now + 1);
    assert_eq!(serde_json::to_value(s.source).unwrap(), "issued");
    assert_eq!((s.not_after, s.days_left), (now + 90 * DAY, 89));
    assert_eq!(s.error, None);
    assert_eq!(state.snapshot(now + 90 * DAY + 1).days_left, -1);
    // A renewal that fails leaves the old one shown.
    state.told(told(Some(now + 90 * DAY), Some("refused")));
    let s = state.snapshot(now);
    assert_eq!(s.source, Source::Issued);
    assert_eq!(s.error.as_deref(), Some("refused"));
    state.failed("TLS did not start: x".into());
    assert_eq!(
        state.snapshot(now).error.as_deref(),
        Some("TLS did not start: x")
    );
}
