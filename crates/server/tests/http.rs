use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::{Config, Health, VERSION, app};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn off() -> dcontroller::Shared {
    let log = tempfile::NamedTempFile::new()
        .unwrap()
        .into_temp_path()
        .to_path_buf();
    dcontroller::Shared {
        clocks: dcontroller::clocks::Latest::default(),
        dsync: dcontroller::dsync::Latest::default(),
        video: dcontroller::video::Latest::default(),
        dante: std::sync::Arc::new(std::sync::RwLock::new(dcontroller::dante::State::off(
            None, None,
        ))),
        changes: std::sync::Arc::new(dcontroller::change::Changes::new(log)),
        history: std::sync::Arc::new(dcontroller::history::Store::memory().unwrap()),
        meters: std::sync::Arc::default(),
        far: std::sync::Arc::default(),
        mdns: std::sync::Arc::default(),
        scenes: std::sync::Arc::default(),
        carry: std::sync::Arc::default(),
        reroute: std::sync::Arc::default(),
        elsewhere: std::sync::Arc::default(),
        services: std::sync::Arc::default(),
        switches: std::sync::Arc::default(),
        resend: std::sync::Arc::default(),
        resend_switch: std::sync::Arc::default(),
        netcfg: std::sync::Arc::default(),
        tls: None,
    }
}

fn web() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("index.html"), "<html>shell</html>").unwrap();
    std::fs::write(d.path().join("manifest.webmanifest"), "{\"name\":\"x\"}").unwrap();
    d
}

async fn get(dir: &std::path::Path, uri: &str) -> (StatusCode, String, Option<String>) {
    let res = app(dir, off())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let cache = res
        .headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap().to_owned());
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap(), cache)
}

#[test]
fn version_is_build_injected_semver() {
    let re = |s: &str| {
        let s = s.strip_prefix('v').expect("starts with v");
        let core = s.split([' ', '-']).next().unwrap();
        core.split('.').count() == 3 && core.split('.').all(|p| p.parse::<u32>().is_ok())
    };
    assert!(re(VERSION), "bad version {VERSION}");
    assert!(VERSION.starts_with(&format!("v{}", env!("CARGO_PKG_VERSION"))));
}

#[tokio::test]
async fn api_version_returns_build_version_uncached() {
    let d = web();
    let (s, body, cache) = get(d.path(), "/api/version").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, VERSION);
    assert_eq!(cache.as_deref(), Some("no-store"));
}

#[tokio::test]
async fn healthz_reports_ok_and_version() {
    let d = web();
    let (s, body, _) = get(d.path(), "/healthz").await;
    assert_eq!(s, StatusCode::OK);
    let h: Health = serde_json::from_str(&body).unwrap();
    assert_eq!(
        h,
        Health {
            status: "ok".into(),
            version: VERSION.into(),
            tls: None,
        }
    );
    // Without `[tls]` the body has no `tls` at all (#247).
    assert!(!body.contains("tls"), "{body}");
}

#[tokio::test]
async fn healthz_carries_the_certificate_state_with_tls() {
    let d = web();
    let c = Config::parse(
        "web_dir = \"d\"\n[tls]\nlisten = [\"10.0.0.5:8443\", \"127.0.0.1:8443\"]\nname = \"dc.example.org\"\n",
    )
    .unwrap();
    let state = std::sync::Arc::new(dcontroller::tls::State::new(c.tls.as_ref().unwrap()));
    state.serving(
        dcontroller::tls::Source::SelfSigned,
        dcontroller::tls::cert::CertInfo {
            names: vec!["dc.example.org".into()],
            not_after: 4_000_000_000,
        },
    );
    state.attempt(1_700_000_000);
    state.acme_failed("no Cloudflare API token: /etc/dcontroller/acme.token is missing".into());
    let shared = dcontroller::Shared {
        tls: Some(state),
        ..off()
    };
    let res = app(d.path(), shared)
        .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["status"], "ok");
    assert_eq!(v["version"], VERSION);
    let t = &v["tls"];
    assert_eq!(t["name"], "dc.example.org");
    assert_eq!(t["source"], "self-signed");
    assert_eq!(t["not_after"], 4_000_000_000_i64);
    assert_eq!(t["last_attempt"], 1_700_000_000_i64);
    assert_eq!(t["failures"], 1);
    assert_eq!(
        t["error"],
        "no Cloudflare API token: /etc/dcontroller/acme.token is missing"
    );
    assert_eq!(t["listen"][0]["addr"], "10.0.0.5:8443");
    assert_eq!(t["listen"][0]["bound"], false);
    // The typed body reads back whole.
    let h: Health = serde_json::from_slice(&body).unwrap();
    assert_eq!(h.tls.unwrap().failures, 1);
}

/// A `bind` on one of the box's addresses (`allow_remote`; the far
/// bridge's host asks it there, #217).
const BIND: &str = "100.64.0.9:8080";

/// One request to the app as a listener serves it (#247): marked by its
/// connection's ends `(peer, local)` (`tls::peer::by_peer`).
async fn as_peer(
    dir: &std::path::Path,
    shared: dcontroller::Shared,
    (remote, local): (&str, &str),
    req: Request<Body>,
) -> (StatusCode, String) {
    use axum::extract::connect_info::MockConnectInfo;
    let peer = dcontroller::tls::peer::Peer {
        remote: remote.parse().unwrap(),
        local: Some(local.parse().unwrap()),
    };
    let res = app(dir, shared)
        .layer(axum::middleware::from_fn(dcontroller::tls::peer::by_peer))
        .layer(MockConnectInfo(peer))
        .oneshot(req)
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_lan_peer_cannot_forge_the_access_user_or_pass_for_the_box() {
    let d = web();
    let shared = off();
    let forged = |uri: &str, body: &str| {
        Request::post(uri)
            .header("content-type", "application/json")
            .header("cf-access-authenticated-user-email", "boss@example.org")
            .body(Body::from(body.to_owned()))
            .unwrap()
    };
    // A write from a LAN peer (a non-loopback `bind` or a TLS listener) is
    // logged under its address, never the Access user it sent.
    let (s, _) = as_peer(
        d.path(),
        shared.clone(),
        ("10.0.0.5:40000", BIND),
        forged("/api/forget", "{\"device\":\"e2e-nobody\"}"),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, log) = as_peer(
        d.path(),
        shared.clone(),
        ("127.0.0.1:40000", BIND),
        Request::get("/api/changes").body(Body::empty()).unwrap(),
    )
    .await;
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_str(&log).unwrap();
    let entry = log
        .iter()
        .find(|e| e.rx_device == "e2e-nobody")
        .expect("logged");
    assert_eq!(entry.user, "lan:10.0.0.5");
    // The same from loopback (cloudflared on the box) keeps its Access user.
    as_peer(
        d.path(),
        shared.clone(),
        ("127.0.0.1:40000", BIND),
        forged("/api/forget", "{\"device\":\"e2e-nobody-2\"}"),
    )
    .await;
    let (_, log) = as_peer(
        d.path(),
        shared.clone(),
        ("127.0.0.1:40000", BIND),
        Request::get("/api/changes").body(Body::empty()).unwrap(),
    )
    .await;
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_str(&log).unwrap();
    let entry = log.iter().find(|e| e.rx_device == "e2e-nobody-2").unwrap();
    assert_eq!(entry.user, "boss@example.org");
    // The far bridge's host route refuses a LAN peer even without any
    // cloudflared header; from loopback it goes on to its own checks.
    let plan = || {
        Request::post("/api/far/plan")
            .header("content-type", "application/json")
            .body(Body::from(
                "{\"sender\":\"nb\",\"old\":\"nb-bridge\",\"new\":\"x\"}".to_owned(),
            ))
            .unwrap()
    };
    let (_, lan) = as_peer(d.path(), shared.clone(), ("10.0.0.5:40000", BIND), plan()).await;
    assert!(
        lan.contains("only a far bridge on this box asks this"),
        "{lan}"
    );
    let (_, local) = as_peer(d.path(), shared.clone(), ("127.0.0.1:40000", BIND), plan()).await;
    assert!(
        local.contains("nb is not a configured far sender"),
        "{local}"
    );
    // The far bridge's host on the box asks a `bind` on the box's own
    // address from that address: it is the box, not a LAN client.
    let (_, own) = as_peer(d.path(), shared, ("100.64.0.9:51000", BIND), plan()).await;
    assert!(own.contains("nb is not a configured far sender"), "{own}");
}

#[test]
fn a_tls_section_is_checked_with_the_config() {
    let c = Config::parse(
        "web_dir = \"d\"\n[tls]\nlisten = [\"10.0.0.5:8443\"]\nname = \"dc.example.org\"\ntoken_file = \"/run/t\"\nstore = \"/srv/tls\"\n",
    )
    .unwrap();
    let t = c.tls.unwrap();
    assert_eq!(t.token_file, std::path::Path::new("/run/t"));
    assert_eq!(t.store, std::path::Path::new("/srv/tls"));
    assert!(Config::parse("web_dir = \"d\"").unwrap().tls.is_none());
    for (bad, why) in [
        (
            "web_dir = \"d\"\nbind = \"127.0.0.1:8443\"\n[tls]\nlisten = [\"127.0.0.1:8443\"]\nname = \"dc.example.org\"\n",
            "takes the bind",
        ),
        (
            "web_dir = \"d\"\n[tls]\nlisten = []\nname = \"dc.example.org\"\n",
            "at least one",
        ),
        (
            "web_dir = \"d\"\n[tls]\nlisten = [\"10.0.0.5:8443\"]\nname = \"dc\"\n",
            "a DNS name",
        ),
        (
            "web_dir = \"d\"\n[tls]\nlisten = [\"10.0.0.5:8443\"]\nname = \"dc.example.org\"\ndirectory = \"http://ca.example.org/dir\"\n",
            "[tls] directory",
        ),
        (
            "web_dir = \"d\"\n[tls]\nlisten = [\"10.0.0.5:8443\"]\nname = \"dc.example.org\"\ntoken = \"x\"\n",
            "unknown field",
        ),
    ] {
        let e = Config::parse(bad).unwrap_err().to_string();
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[tokio::test]
async fn serves_static_files_and_spa_fallback() {
    let d = web();
    let (s, body, _) = get(d.path(), "/manifest.webmanifest").await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "{\"name\":\"x\"}"));
    let (s, body, cache) = get(d.path(), "/").await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "<html>shell</html>"));
    assert_eq!(cache.as_deref(), Some("no-store"));
    let (s, body, _) = get(d.path(), "/devices/some-route").await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "<html>shell</html>"));
}

#[test]
fn config_defaults_and_rejects_unknown_keys() {
    let c = Config::parse("web_dir = \"/srv/web\"").unwrap();
    assert_eq!(c.bind.to_string(), "127.0.0.1:8080");
    assert_eq!(c.dante_interface, None);
    let c = Config::parse("web_dir = \"d\"\nbind = \"127.0.0.1:9000\"\ndante_interface = \"eth1\"")
        .unwrap();
    assert_eq!(c.bind.to_string(), "127.0.0.1:9000");
    assert_eq!(c.dante_interface.as_deref(), Some("eth1"));
    assert!(Config::parse("web_dir = \"d\"\ntypo = 1").is_err());
    assert!(Config::parse("bind = \"127.0.0.1:1\"").is_err());
}

#[tokio::test]
async fn unknown_api_path_is_404_not_the_shell() {
    let d = web();
    let (s, body, _) = get(d.path(), "/api/nope").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(!body.contains("shell"));
    for uri in ["/api/a/b", "/api", "/api/"] {
        let (s, body, _) = get(d.path(), uri).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{uri}");
        assert!(!body.contains("shell"), "{uri}");
    }
}

#[test]
fn public_bind_needs_allow_remote() {
    let e = Config::parse("web_dir = \"d\"\nbind = \"0.0.0.0:9000\"").unwrap_err();
    assert!(e.to_string().contains("not loopback"), "{e}");
    let c = Config::parse("web_dir = \"d\"\nbind = \"0.0.0.0:9000\"\nallow_remote = true").unwrap();
    assert!(c.allow_remote);
    assert!(Config::parse("web_dir = \"d\"\nbind = \"[::1]:9000\"").is_ok());
}

#[test]
fn validate_requires_built_web_dir() {
    let empty = tempfile::tempdir().unwrap();
    let c = Config::parse(&format!("web_dir = {:?}", empty.path())).unwrap();
    let e = c.validate().unwrap_err();
    assert!(e.to_string().contains("no index.html"), "{e}");
    let d = web();
    let c = Config::parse(&format!("web_dir = {:?}", d.path())).unwrap();
    c.validate().unwrap();
}

#[tokio::test]
async fn api_devices_without_a_dante_interface_is_an_empty_off_list() {
    let dir = web();
    let (status, body, cache) = get(dir.path(), "/api/devices").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("no-store"));
    let d: dcontroller_api::Devices = serde_json::from_str(&body).unwrap();
    assert!(!d.enabled);
    assert!(d.devices.is_empty());
    assert_eq!(d.interface, None);
}

#[tokio::test]
async fn api_levels_answers_one_report_per_listed_device() {
    let dir = web();
    let (status, body, _) = get(dir.path(), "/api/levels?devices=a,b,,A").await;
    assert_eq!(status, StatusCode::OK);
    let r: Vec<dcontroller_api::MeterReport> = serde_json::from_str(&body).unwrap();
    let names: Vec<&str> = r.iter().map(|m| m.device.as_str()).collect();
    assert_eq!(names, vec!["a", "b"]);
    // Discovery is off: nothing is listed, so each says why it has no levels.
    assert!(r.iter().all(|m| m.tx.is_empty() && m.error.is_some()));
    let (status, body, _) = get(dir.path(), "/api/levels").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "[]");
}

async fn post(dir: &std::path::Path, uri: &str, ctype: &str, body: &str) -> (StatusCode, String) {
    let res = app(dir, off())
        .oneshot(
            Request::post(uri)
                .header("content-type", ctype)
                .header("cf-access-authenticated-user-email", "op@example.com")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_subscription_change_needs_json_and_a_listed_device() {
    let dir = web();
    let body =
        r#"{"rx_device":"stage","rx_channel":1,"source":{"channel":"Mix L","device":"desk"}}"#;
    // A form post (what a foreign page could send without CORS) is refused.
    let (status, _) = post(dir.path(), "/api/subscription", "text/plain", body).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, text) = post(dir.path(), "/api/subscription", "application/json", body).await;
    assert_eq!(status, StatusCode::OK);
    let r: dcontroller_api::ChangeResult = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(r.message.contains("not listed"), "{}", r.message);
}

#[tokio::test]
async fn a_device_rename_carries_along_or_is_refused_in_words() {
    let dir = web();
    let json = "application/json";
    // A bare device rename is refused: it would leave its receivers unresolved (#164).
    let body = r#"{"device":"mics","target":"device","name":"wireless-mics"}"#;
    let (status, text) = post(dir.path(), "/api/rename", json, body).await;
    assert_eq!(status, StatusCode::OK);
    let r: dcontroller_api::ChangeResult = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(
        r.message.contains("/api/rename/device/plan"),
        "{}",
        r.message
    );
    // The plan and the run answer a refusal as 200 + ok: false (no browser error).
    let body = r#"{"device":"mics","name":"wireless-mics"}"#;
    let (status, _) = post(dir.path(), "/api/rename/device/plan", "text/plain", body).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, text) = post(dir.path(), "/api/rename/device/plan", json, body).await;
    assert_eq!(status, StatusCode::OK);
    let r: dcontroller_api::RenameReply<dcontroller_api::RenamePlan> =
        serde_json::from_str(&text).unwrap();
    assert!(!r.ok && r.value.is_none());
    assert_eq!(
        r.message,
        "mics is not listed (discovery off or device gone)"
    );
    let plan = r#"{"device":"mics","name":"wireless-mics","subscriptions":[]}"#;
    let (status, text) = post(dir.path(), "/api/rename/device", json, plan).await;
    assert_eq!(status, StatusCode::OK);
    let r: dcontroller_api::RenameReply<dcontroller_api::RenameResult> =
        serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(r.message.contains("not listed"), "{}", r.message);
}

#[tokio::test]
async fn api_changes_is_a_json_list() {
    let dir = web();
    let (status, body, cache) = get(dir.path(), "/api/changes").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("no-store"));
    let list: Vec<dcontroller_api::ChangeEntry> = serde_json::from_str(&body).unwrap();
    assert!(list.is_empty());
}

#[tokio::test]
async fn an_extreme_history_range_answers_small_and_does_not_hang() {
    let d = web();
    for q in [
        "from=-9223372036854775808&to=0",
        "from=0&to=9223372036854775807",
    ] {
        let (s, body, _) = get(d.path(), &format!("/api/history/desk?{q}")).await;
        assert_eq!(s, StatusCode::OK, "{q}");
        let h: dcontroller_api::History = serde_json::from_str(&body).unwrap();
        assert!(
            h.t.len() as i64 <= dcontroller_api::HISTORY_POINTS + 1,
            "{q}: {}",
            h.t.len()
        );
    }
}

#[tokio::test]
async fn scenes_list_empty_and_refuse_unknown_or_unlisted() {
    let dir = web();
    let (status, body, _) = get(dir.path(), "/api/scenes").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "[]");
    let (status, body, _) = get(dir.path(), "/api/scenes/last").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "null");
    let json = "application/json";
    // A form post is refused like every other change.
    let (status, _) = post(
        dir.path(),
        "/api/scenes/apply",
        "text/plain",
        r#"{"name":"x"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, text) = post(
        dir.path(),
        "/api/scenes/apply",
        json,
        r#"{"name":"nowhere"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(
        text.contains(r#""ok":false"#) && text.contains("no scene named"),
        "{text}"
    );
    for uri in ["/api/scenes/preview", "/api/scenes/delete"] {
        let (status, text) = post(dir.path(), uri, json, r#"{"name":"nowhere"}"#).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {text}");
        assert!(text.contains("no scene named"), "{uri}: {text}");
    }
    // Nothing is saved from a device that is not listed.
    let (status, text) = post(
        dir.path(),
        "/api/scenes/draft",
        json,
        r#"{"name":"snv","devices":["stage"]}"#,
    )
    .await;
    // A refusal is an answer the page shows, not an HTTP error.
    assert_eq!(status, StatusCode::OK);
    let r: dcontroller_api::SceneReply<dcontroller_api::Scene> =
        serde_json::from_str(&text).unwrap();
    assert!(!r.ok && r.value.is_none());
    assert!(r.message.contains("stage"), "{}", r.message);
    let (status, _) = post(
        dir.path(),
        "/api/scenes/save",
        json,
        r#"{"name":" ","devices":["stage"],"rows":[]}"#,
    )
    .await;
    // A request that is not valid is a bad request, not a conflict.
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn services_answer_an_empty_list_and_refuse_an_unknown_one_in_words() {
    // #197: no `[[services]]` configured (the boxes today): `[]`.
    let d = web();
    let (s, body, _) = get(d.path(), "/api/services").await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "[]"));
    // An unknown service is a 200 with `ok: false` (the browser would log
    // a 4xx as a console error).
    let (s, body, _) = get(d.path(), "/api/services/cam%3A8790/config").await;
    assert_eq!(s, StatusCode::OK);
    let f: dcontroller_api::service::ServiceForm = serde_json::from_str(&body).unwrap();
    assert!(
        !f.ok && f.message == "cam:8790 is not a configured service",
        "{}",
        f.message
    );
}

#[test]
fn config_takes_services_as_host_and_port_and_refuses_a_bad_one() {
    let base = "web_dir = \"/w\"\n";
    let c = Config::parse(&format!(
        "{base}[[services]]\naddress = \"cam2:8790\"\n[[services]]\naddress = \"cam3\"\n"
    ))
    .unwrap();
    assert_eq!(c.services.len(), 2);
    assert_eq!(
        dcontroller::services::check(&c.services).unwrap(),
        vec!["cam2:8790", "cam3:80"]
    );
    for bad in [
        "address = \"http://cam2\"",
        "address = \"cam2:8790\"\nport = 1",
    ] {
        assert!(
            Config::parse(&format!("{base}[[services]]\n{bad}\n")).is_err(),
            "{bad}"
        );
    }
    assert!(
        Config::parse(&format!(
            "{base}[[services]]\naddress = \"a:1\"\n[[services]]\naddress = \"A:1\"\n"
        ))
        .is_err()
    );
}

#[tokio::test]
async fn switches_without_the_section_are_off_and_list_nothing() {
    // #215: no `[switches]` in the config (PP today): nothing is read.
    let d = web();
    let (s, body, _) = get(d.path(), "/api/switches?secs=300").await;
    assert_eq!(s, StatusCode::OK);
    let r: dcontroller_api::switch::Switches = serde_json::from_str(&body).unwrap();
    assert!(!r.enabled && r.switches.is_empty());
    assert_eq!(r.secs, 300);
    let (s, body, _) = get(d.path(), "/api/switches/devices").await;
    assert_eq!(s, StatusCode::OK);
    let n: dcontroller_api::switch::NetDevices = serde_json::from_str(&body).unwrap();
    assert!(n.devices.is_empty());
    assert_eq!(n.secs, 3600);
    // A port never read: empty buckets, no error.
    let (s, body, _) = get(
        d.path(),
        "/api/switches/port?switch=sw&port=ether1&from=1800000000&to=1800000600",
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let h: dcontroller_api::switch::PortHistory = serde_json::from_str(&body).unwrap();
    assert_eq!((h.switch.as_str(), h.port.as_str()), ("sw", "ether1"));
    assert!(h.in_bps.iter().all(Option::is_none));
}

#[test]
fn config_takes_a_switches_community_and_refuses_the_dante_leg() {
    let base = "web_dir = \"/w\"\ndante_interface = \"enp2s0.70\"\n";
    let c = Config::parse(&format!(
        "{base}[switches]\ncommunity = \"public\"\nexclude = [\"poe-switch\"]\n"
    ))
    .unwrap();
    let sw = c.switches.unwrap();
    assert_eq!(
        (sw.community.as_str(), sw.exclude.as_slice()),
        ("public", ["poe-switch".to_owned()].as_slice())
    );
    assert!(Config::parse(&format!("{base}[switches]\ncommunity = \"\"\n")).is_err());
    assert!(
        Config::parse(&format!(
            "{base}[switches]\ncommunity = \"public\"\ninterface = \"enp2s0.70\"\n"
        ))
        .is_err()
    );
    assert!(
        Config::parse(&format!(
            "{base}[switches]\ncommunity = \"public\"\nport = 161\n"
        ))
        .is_err()
    );
    assert!(Config::parse(base).unwrap().switches.is_none());
}

/// A POST as a process on the box sends it: no Access user.
async fn post_local(shared: dcontroller::Shared, uri: &str, body: &str) -> String {
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(
            Request::post(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

#[tokio::test]
async fn a_far_bridges_host_asks_only_from_the_box_and_for_a_configured_sender() {
    type Reply = dcontroller_api::RenameReply<Vec<String>>;
    let dir = web();
    let json = "application/json";
    let plan = r#"{"sender":"nb","old":"nb-bridge","new":"nb-studio"}"#;
    // Through Access (a web user): refused, only the bridge on the box asks.
    for uri in ["/api/far/plan", "/api/far/reroute"] {
        let (status, text) = post(dir.path(), uri, json, plan).await;
        assert_eq!(status, StatusCode::OK);
        let r: Reply = serde_json::from_str(&text).unwrap();
        assert!(!r.ok && r.value.is_none());
        assert_eq!(r.message, "only a far bridge on this box asks this");
    }
    // From the box, for no configured sender: refused in words.
    let r: Reply = serde_json::from_str(&post_local(off(), "/api/far/plan", plan).await).unwrap();
    assert_eq!(r.message, "nb is not a configured far sender");
    // A configured sender with discovery off: the server cannot tell.
    let mut shared = off();
    shared.far = std::sync::Arc::new(dcontroller::FarSetup {
        bridges: vec![dcontroller::far::BridgeConfig {
            sender: "nb".into(),
            sender_ip: "192.0.2.50".parse().unwrap(),
            stream: "100.64.0.1:4790".parse().unwrap(),
            ports: None,
            process_id: None,
            clock: None,
            dante_rate: None,
        }],
        ..dcontroller::FarSetup::default()
    });
    let r: Reply = serde_json::from_str(&post_local(shared, "/api/far/plan", plan).await).unwrap();
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "Dante discovery is off: the receivers cannot be read"
    );
}

#[tokio::test]
async fn a_reroute_of_a_rename_the_server_does_not_see_is_refused_and_logged() {
    let dir = web();
    let shared = off();
    let body = r#"{"old":"nb-bridge","new":"nb-studio","receivers":["mixer 1 · In 1"]}"#;
    let res = app(dir.path(), shared.clone())
        .oneshot(
            Request::post("/api/reroute")
                .header("content-type", "application/json")
                .header("cf-access-authenticated-user-email", "op@example.com")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let r: dcontroller_api::RenameReply<Vec<String>> = serde_json::from_slice(&text).unwrap();
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "nb-bridge is not seen renamed to nb-studio now: nothing re-routed"
    );
    // The refusal is in the changes log, by the operator.
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let e = log
        .iter()
        .find(|e| e.kind == "rename" && e.what == "reroute")
        .expect("the refused re-route is logged");
    assert_eq!(
        (e.user.as_str(), e.ok, e.rx_device.as_str()),
        ("op@example.com", false, "nb-studio")
    );
    assert_eq!(e.name_before.as_deref(), Some("nb-bridge"));
    assert!(e.message.starts_with("refused: "), "{}", e.message);
}

/// A JSON POST by the operator through Access on `shared`: status, body.
async fn post_as_op(shared: dcontroller::Shared, uri: &str, body: &str) -> (StatusCode, String) {
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(
            Request::post(uri)
                .header("content-type", "application/json")
                .header("cf-access-authenticated-user-email", "op@example.com")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_devices_map_setting_is_stored_answered_with_the_places_and_logged() {
    let shared = off();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/map-show",
        r#"{"device":"dsg","show":"when-on"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert_eq!(p.show_of("dsg"), dcontroller_api::MapShow::WhenOn);
    // The places' read carries it too: the page gets it with the places.
    let dir = web();
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/places").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let p: dcontroller_api::Places = serde_json::from_slice(&text).unwrap();
    assert_eq!(p.show_of("DSG"), dcontroller_api::MapShow::WhenOn);
    // Back to always.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/map-show",
        r#"{"device":"dsg","show":"always"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert!(p.shows.is_empty());
    // A name no device can have, or a word no setting has: refused.
    let (status, _) = post_as_op(
        shared.clone(),
        "/api/map-show",
        r#"{"device":"","show":"when-on"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_as_op(
        shared.clone(),
        "/api/map-show",
        r#"{"device":"dsg","show":"sometimes"}"#,
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    // No setting named: refused, never taken as "always".
    let (status, _) = post_as_op(shared.clone(), "/api/map-show", r#"{"device":"dsg"}"#).await;
    assert!(status.is_client_error(), "{status}");
    // Both changes are in the log, by the operator, with both words.
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let shows: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "show")
        .map(|e| {
            (
                e.user.as_str(),
                e.rx_device.as_str(),
                e.name_before.as_deref(),
                e.name_after.as_deref(),
                e.ok,
            )
        })
        .collect();
    assert_eq!(shows.len(), 2, "{log:?}");
    assert!(shows.contains(&(
        "op@example.com",
        "dsg",
        Some("always"),
        Some("only when on"),
        true
    )));
    assert!(shows.contains(&(
        "op@example.com",
        "dsg",
        Some("only when on"),
        Some("always"),
        true
    )));
}

#[tokio::test]
async fn a_far_request_cloudflared_forwarded_is_refused_even_without_a_user() {
    let dir = web();
    let res = app(dir.path(), off())
        .oneshot(
            Request::post("/api/far/plan")
                .header("content-type", "application/json")
                .header("cf-ray", "8f00000000000000-VIE")
                .body(Body::from(
                    r#"{"sender":"nb","old":"nb-bridge","new":"nb-studio"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let r: dcontroller_api::RenameReply<Vec<String>> = serde_json::from_slice(&text).unwrap();
    assert_eq!(r.message, "only a far bridge on this box asks this");
}

#[tokio::test]
async fn a_resend_switch_of_a_device_not_listed_is_refused_in_words_and_logged() {
    let dir = web();
    let shared = off();
    let body = r#"{"receiver":"stream-obs","source":"mbc-snv","on":true}"#;
    let res = app(dir.path(), shared.clone())
        .oneshot(
            Request::post("/api/resend")
                .header("content-type", "application/json")
                .header("cf-access-authenticated-user-email", "op@example.com")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    // A refusal is an answer (the browser logs no error), never a 4xx.
    assert_eq!(res.status(), StatusCode::OK);
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let r: dcontroller_api::resend::ResendReply = serde_json::from_slice(&text).unwrap();
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "refused: stream-obs is not listed (or discovery does not run)"
    );
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let e = log
        .iter()
        .find(|e| e.kind == "resend")
        .expect("the refused switch is logged");
    assert_eq!(
        (
            e.user.as_str(),
            e.ok,
            e.rx_device.as_str(),
            e.rx_label.as_str(),
            e.name_asked.as_deref()
        ),
        ("op@example.com", false, "stream-obs", "mbc-snv", Some("on"))
    );
    // A name Dante would not take is refused before anything is asked.
    let (status, text) = post(
        dir.path(),
        "/api/resend",
        "application/json",
        r#"{"receiver":"stream-obs","source":"","on":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        text.contains(r#""ok":false"#) && text.contains("not a Dante device name"),
        "{text}"
    );
    // The links and the history carry the resend parts (empty here).
    let (status, text, _) = get(dir.path(), "/api/links").await;
    assert_eq!(status, StatusCode::OK);
    let l: dcontroller_api::Links = serde_json::from_str(&text).unwrap();
    assert!(l.resend.is_empty() && l.resend_devices.is_empty());
    let (status, text, _) = get(dir.path(), "/api/history/stream-obs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains(r#""resend":[]"#), "{text}");
}

#[tokio::test]
async fn an_automated_browsers_uses_are_not_recorded() {
    // #223: a page in a browser with `navigator.webdriver` marks what it
    // sends; the server keeps none of it, and answers as for any use.
    let shared = off();
    let dir = web();
    let send = |uri: &str, body: String| {
        let req = Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let svc = app(dir.path(), shared.clone());
        async move { svc.oneshot(req).await.unwrap().status() }
    };
    let ev = r#"{"view":"map","control":"map-range","value":"1 h","kind":"click"}"#;
    let used = |s: &dcontroller::Shared| {
        s.history
            .usage(dcontroller::history::unix_now(), None)
            .unwrap()
    };
    assert_eq!(
        send(
            "/api/usage/controls",
            format!(r#"{{"events":[{ev}],"automated":true}}"#)
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(
            "/api/usage",
            r#"{"view":"devices","automated":true}"#.into()
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let u = used(&shared);
    assert!(u.controls.is_empty() && u.per_control.is_empty() && u.rows.is_empty());
    // The same use from a person's browser is kept.
    assert_eq!(
        send("/api/usage/controls", format!(r#"{{"events":[{ev}]}}"#)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send("/api/usage", r#"{"view":"devices"}"#.into()).await,
        StatusCode::NO_CONTENT
    );
    let u = used(&shared);
    assert_eq!(u.per_control.len(), 1);
    assert_eq!(u.per_control[0].control, "map-range");
    assert_eq!(u.rows.len(), 1);
}

#[tokio::test]
async fn an_addressing_set_or_a_reboot_of_a_device_not_listed_is_refused_in_words_and_logged() {
    // #224: a 200 with ok false (the browser logs nothing), nothing sent.
    let shared = off();
    let set = post_local(
        shared.clone(),
        "/api/addressing",
        r#"{"device":"amp","port":0,"addressing":{"mode":"static","ip":"10.77.7.10","netmask":"255.255.255.0","gateway":"10.77.7.1","dns":"10.77.7.1"}}"#,
    )
    .await;
    let set: dcontroller_api::netcfg::NetReply = serde_json::from_str(&set).unwrap();
    assert!(!set.ok);
    assert!(
        set.message
            .starts_with("refused: the device does not answer its network info"),
        "{}",
        set.message
    );
    assert!(set.message.ends_with("nothing sent"), "{}", set.message);
    let bad = post_local(
        shared.clone(),
        "/api/addressing",
        r#"{"device":"amp","port":0,"addressing":{"mode":"static","ip":"10.77.7","netmask":"255.255.255.0"}}"#,
    )
    .await;
    assert!(bad.contains("the address is not an IPv4 address"), "{bad}");
    let reboot = post_local(shared.clone(), "/api/reboot", r#"{"device":"amp"}"#).await;
    let reboot: dcontroller_api::netcfg::NetReply = serde_json::from_str(&reboot).unwrap();
    assert!(!reboot.ok);
    assert!(
        reboot.message.ends_with("no reboot sent"),
        "{}",
        reboot.message
    );
    // Each is in Changes, as asked.
    let log = shared.changes.list().unwrap();
    let kinds: Vec<(&str, &str, bool)> = log
        .iter()
        .map(|e| (e.kind.as_str(), e.what.as_str(), e.ok))
        .collect();
    assert_eq!(
        kinds,
        [
            ("addressing", "reboot", false),
            ("addressing", "set", false),
            ("addressing", "set", false)
        ]
    );
    // What was asked, also when refused before the device was read.
    assert_eq!(log[2].rx_label, "primary");
    assert_eq!(
        log[2].name_asked.as_deref(),
        Some("primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1")
    );
}

#[tokio::test]
async fn a_machine_join_is_stored_answered_with_the_places_and_logged_per_part() {
    let shared = off();
    // SNV: the Dante side of a PC joined to its control side's name.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["strih-snv-obs","strih-snv-intercom"],"machine":"strih-snv"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert_eq!(p.machine_of("strih-snv-obs"), Some("strih-snv"));
    assert_eq!(p.machine_of("strih-snv-intercom"), Some("strih-snv"));
    // The places' read carries the joins: the page gets them with the places.
    let dir = web();
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/places").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let p: dcontroller_api::Places = serde_json::from_slice(&text).unwrap();
    assert_eq!(p.machines.len(), 2);
    assert_eq!(p.machine_of("STRIH-SNV-OBS"), Some("strih-snv"));
    // One part taken out.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["strih-snv-intercom"],"machine":""}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert_eq!(p.machine_of("strih-snv-intercom"), None);
    assert_eq!(p.machine_of("strih-snv-obs"), Some("strih-snv"));
    // No part, a name no box can have, a name with a space at its end, no
    // machine named: refused in words, nothing stored.
    for body in [
        r#"{"parts":[],"machine":"pc"}"#,
        r#"{"parts":[""],"machine":"pc"}"#,
        r#"{"parts":["dsg"],"machine":"pc "}"#,
        r#"{"parts":["dsg"]}"#,
    ] {
        let (status, why) = post_as_op(shared.clone(), "/api/machine", body).await;
        assert!(status.is_client_error(), "{body}: {status}");
        assert!(!why.is_empty(), "{body}");
    }
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/places").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let p: dcontroller_api::Places = serde_json::from_slice(&text).unwrap();
    assert_eq!(p.machines.len(), 1, "{p:?}");
    // Every part's change is in the log, by the operator, with the machine
    // before and after.
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let joins: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "machine")
        .map(|e| {
            (
                e.user.as_str(),
                e.rx_device.as_str(),
                e.name_before.as_deref(),
                e.name_after.as_deref(),
                e.ok,
            )
        })
        .collect();
    assert_eq!(joins.len(), 3, "{log:?}");
    for part in ["strih-snv-obs", "strih-snv-intercom"] {
        assert!(joins.contains(&("op@example.com", part, None, Some("strih-snv"), true)));
    }
    assert!(joins.contains(&(
        "op@example.com",
        "strih-snv-intercom",
        Some("strih-snv"),
        None,
        true
    )));
}

#[tokio::test]
async fn a_machine_named_anew_keeps_its_place_and_the_move_is_logged() {
    let shared = off();
    // The machine stands in a place under the name it has (its address).
    let (status, _) = post_as_op(
        shared.clone(),
        "/api/place",
        r#"{"device":"10.77.7.30","place":"FOH1"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["ableton-dlisten","ableton-dsend"],"machine":"fohabl","was":"10.77.7.30"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    let placed: Vec<(&str, &str)> = p
        .places
        .iter()
        .map(|x| (x.device.as_str(), x.place.as_str()))
        .collect();
    assert_eq!(placed, [("fohabl", "FOH1")]);
    assert_eq!(p.machine_of("ableton-dsend"), Some("fohabl"));
    // A name before that no box could have is refused.
    let (status, why) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["dsg"],"machine":"pc","was":"a\nb"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let moved: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "place" && e.rx_device == "fohabl")
        .collect();
    assert_eq!(moved.len(), 1, "{log:?}");
    assert_eq!(moved[0].user, "op@example.com");
    assert_eq!(moved[0].name_after.as_deref(), Some("FOH1"));
}
