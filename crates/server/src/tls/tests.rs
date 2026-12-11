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
    use rustls::pki_types::pem::PemObject as _;
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap())
        .unwrap();
    let config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|e| e.to_string())?;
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
    let pem = checked(chain, key, NAME).unwrap();
    store.save(&pem).unwrap();
    assert_eq!(store.cert_path(), dir.path().join("tls").join("cert.pem"));
    assert_eq!(store.key_path(), dir.path().join("tls").join("key.pem"));
    let loaded = store.load(NAME).unwrap().unwrap().unwrap();
    assert_eq!(loaded, pem);
    // Saved again: replaced whole, no temporary file left.
    store.save(&pem).unwrap();
    let left: Vec<_> = std::fs::read_dir(store.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    // Another configured name: the stored one is refused, not served.
    assert!(store.load("new.example.org").unwrap().unwrap().is_err());
    // Only a chain, no key: nothing stored.
    std::fs::remove_file(store.key_path()).unwrap();
    assert!(store.load(NAME).unwrap().is_none());
    // An unreadable file is an error.
    std::fs::create_dir(store.key_path()).unwrap();
    assert!(store.load(NAME).is_err());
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
    assert_eq!(mode(&store.key_path()), 0o600);
    assert_eq!(mode(store.dir()), 0o700);
    // A temporary file a crashed write left does not block the next one.
    std::fs::write(store.key_path().with_extension("new"), b"stale").unwrap();
    replace(&store.key_path(), b"x", 0o600).unwrap();
    assert_eq!(std::fs::read(store.key_path()).unwrap(), b"x");
    assert!(!store.key_path().with_extension("new").exists());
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
        &|c| c.listen = vec!["0.0.0.0:8080".parse().unwrap()],
        "takes the bind",
    );
    refused(
        &|c| c.listen.push("127.0.0.1:8443".parse().unwrap()),
        "takes 127.0.0.1:8443 again",
    );
    refused(&|c| c.listen.push("0.0.0.0:8443".parse().unwrap()), "again");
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
