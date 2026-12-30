//! A machine service's lists (#260, contract v2 §4) with stand-ins: a
//! mediabox's machine service listing its capture (answers, off) and its
//! vdisplay (nothing listens: down), and the venue's other machine
//! services.

use super::*;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Mutex as StdMutex;

/// An external network service's stand-in (a test double is allowed):
/// each path's answer, changed while it runs.
type Routes = Arc<StdMutex<BTreeMap<String, (u16, String)>>>;

fn stand_in(routes: &[(&str, u16, &str)]) -> (String, Routes) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let map: Routes = Arc::new(StdMutex::new(
        routes
            .iter()
            .map(|(p, c, b)| ((*p).to_owned(), (*c, (*b).to_owned())))
            .collect(),
    ));
    let state = Arc::clone(&map);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let (code, text) = state
                .lock()
                .unwrap()
                .get(&path)
                .cloned()
                .unwrap_or((404, r#"{"error":"not found"}"#.to_owned()));
            let head = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                text.len()
            );
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(text.as_bytes());
        }
    });
    (addr, map)
}

/// An address nothing listens on (a port bound, then let go).
fn nobody() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().to_string()
}

fn machine_status(name: &str, listed: &[(&str, &str)]) -> String {
    let services: Vec<Value> = listed
        .iter()
        .map(|(app, at)| {
            serde_json::json!({"id": app, "app": app, "status_url": format!("http://{at}/api/status")})
        })
        .collect();
    serde_json::json!({"app": "machine", "version": "0.1.0", "health": "ok", "contract": 2,
        "machine": {"name": name, "addresses": ["127.0.0.1"]}, "state": "on",
        "switchable": false, "services": services})
    .to_string()
}

fn by_id(s: &[svc::Service], id: &str) -> svc::Service {
    s.iter()
        .find(|x| x.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("{id} not in {s:?}"))
}

#[test]
fn a_listed_status_url_is_read_only_in_the_readers_own_shape() {
    assert_eq!(
        listed_id("http://10.77.9.67:8794/api/status"),
        Ok("10.77.9.67:8794".to_owned())
    );
    assert_eq!(
        listed_id("http://cam7/api/status"),
        Ok("cam7:80".to_owned())
    );
    for bad in [
        "https://10.77.9.67/api/status",
        "http://10.77.9.67:8794/api/config",
        "http://10.77.9.67:8794/status",
        "http://user@10.77.9.67/x/api/status",
        "http://user@10.77.9.67/api/status",
        "http://10.0.0.5?x:80/api/status",
        "http://10.0.0.5#x/api/status",
        "10.77.9.67:8794",
        "http:///api/status",
    ] {
        assert!(listed_id(bad).is_err(), "{bad}");
    }
    let (listed, bad) = services_listed(&serde_json::json!({"services": [
        {"id": "capture", "app": "capture", "status_url": "http://10.77.9.67:8794/api/status"},
        {"id": "again", "app": "capture", "status_url": "http://10.77.9.67:8794/api/status"},
        {"id": "x", "app": "x", "status_url": "file:///etc/passwd"},
        {"id": "y"}
    ]}));
    assert_eq!(
        listed,
        [("10.77.9.67:8794".to_owned(), Some("capture".to_owned()))]
    );
    assert_eq!(bad.len(), 2);
    assert_eq!(
        services_listed(&serde_json::json!({"app": "vdisplay"})).0,
        []
    );
    assert!(machines_listed(&serde_json::json!({"machines": []})).is_err());
}

#[test]
fn a_machine_service_brings_the_services_it_lists_also_one_that_is_off_or_down() {
    let (capture, _) = stand_in(&[(
        "/api/status",
        200,
        r#"{"app": "capture", "version": "1.8.21", "health": "ok", "contract": 2,
            "machine": {"name": "cam7", "addresses": ["127.0.0.1"]}, "state": "off",
            "switchable": true}"#,
    )]);
    let down = nobody();
    let (machine, routes) = stand_in(&[]);
    routes.lock().unwrap().insert(
        "/api/status".into(),
        (
            200,
            machine_status("cam7", &[("capture", &capture), ("vdisplay", &down)]),
        ),
    );
    let token = std::path::PathBuf::from("/etc/mcontrol/rig.token");
    let services = Services::new(std::slice::from_ref(&machine))
        .with_tokens(&[(machine.clone(), token.clone())]);
    services.read_all();
    services.read_all();
    let s = services.snapshot(Instant::now());
    assert_eq!(s.len(), 3, "{s:?}");
    // The capture answers (off); the vdisplay does not, and is shown all
    // the same, by the app its machine service lists, with that service
    // as its lister (its machine's word).
    let cap = by_id(&s, &capture);
    assert_eq!(
        (cap.state.as_deref(), cap.listed_by.as_deref()),
        (Some("off"), Some(machine.as_str()))
    );
    let vd = by_id(&s, &down);
    assert_eq!(vd.app.as_deref(), Some("vdisplay"));
    assert_eq!(vd.listed_by.as_deref(), Some(machine.as_str()));
    assert!(vd.unreachable(), "{vd:?}");
    // A service found sends the token of the entry it was found through.
    for id in [&capture, &down] {
        let slots = services.slots.read().unwrap();
        let slot = slots.iter().find(|x| &x.service.id == id).unwrap();
        assert_eq!(slot.token.as_ref(), Some(&token));
    }
    // Listed no more, at MISSES reads in a row: not read any more.
    routes.lock().unwrap().insert(
        "/api/status".into(),
        (200, machine_status("cam7", &[("capture", &capture)])),
    );
    for _ in 1..MISSES {
        services.read_all();
        assert_eq!(services.snapshot(Instant::now()).len(), 3);
    }
    services.read_all();
    let s = services.snapshot(Instant::now());
    assert_eq!(
        s.iter().map(|x| x.id.clone()).collect::<Vec<_>>(),
        [machine.clone(), capture.clone()]
    );
}

#[test]
fn a_configured_service_a_machine_service_lists_knows_its_lister_and_keeps_its_slot() {
    let (hub, _) = stand_in(&[(
        "/api/status",
        200,
        r#"{"app": "intercom-hub", "health": "ok"}"#,
    )]);
    let (machine, routes) = stand_in(&[]);
    routes.lock().unwrap().insert(
        "/api/status".into(),
        (200, machine_status("strih-snv", &[("intercom-hub", &hub)])),
    );
    let services = Services::new(&[hub.clone(), machine.clone()]);
    services.read_all();
    services.read_all();
    let s = services.snapshot(Instant::now());
    assert_eq!(s.len(), 2);
    assert_eq!(by_id(&s, &hub).listed_by.as_deref(), Some(machine.as_str()));
    // Listed no more (the list names the machine service alone): the
    // config still names it; its lister is gone.
    routes.lock().unwrap().insert(
        "/api/status".into(),
        (200, machine_status("strih-snv", &[("machine", &machine)])),
    );
    services.read_all();
    let s = services.snapshot(Instant::now());
    assert_eq!(s.len(), 2);
    assert_eq!(by_id(&s, &hub).listed_by, None);
}

#[test]
fn the_venues_other_machine_services_are_found_through_one_and_bounded() {
    // PP's mediabox: its machine service, and the one the box's config
    // names knows it (`GET /api/machines`).
    let (other_capture, _) = stand_in(&[(
        "/api/status",
        200,
        r#"{"app": "capture", "health": "ok", "state": "on"}"#,
    )]);
    let (other, other_routes) = stand_in(&[]);
    other_routes.lock().unwrap().insert(
        "/api/status".into(),
        (200, machine_status("cam3", &[("capture", &other_capture)])),
    );
    let (machine, routes) = stand_in(&[]);
    {
        let mut r = routes.lock().unwrap();
        r.insert("/api/status".into(), (200, machine_status("cam7", &[])));
        r.insert(
            "/api/machines".into(),
            (
                200,
                serde_json::json!([
                    {"name": "cam7", "status_url": format!("http://{machine}/api/status")},
                    {"name": "cam3", "status_url": format!("http://{other}/api/status")},
                    {"name": "bad", "status_url": "http://10.0.0.9:80/api/config"}
                ])
                .to_string(),
            ),
        );
    }
    let services = Services::new(std::slice::from_ref(&machine));
    // First round: the configured one answers, the machines list is read;
    // the next rounds read the one found and what it lists.
    for _ in 0..3 {
        services.read_all();
    }
    let s = services.snapshot(Instant::now());
    let ids: Vec<String> = s.iter().map(|x| x.id.clone()).collect();
    assert_eq!(ids, [machine.clone(), other.clone(), other_capture.clone()]);
    assert_eq!(by_id(&s, &other).machine.unwrap().name, "cam3");
    assert_eq!(
        by_id(&s, &other_capture).listed_by.as_deref(),
        Some(other.as_str())
    );
    // Bounded: a list longer than the bound takes MAX_FOUND.
    let many: Vec<(String, Option<String>)> = (0..MAX_FOUND + 10)
        .map(|k| (format!("10.1.{}.{}:80", k / 200, k % 200 + 1), None))
        .collect();
    let services = Services::new(std::slice::from_ref(&machine));
    services.take_list(&machine, List::Services, &many, &[]);
    assert_eq!(services.snapshot(Instant::now()).len(), 1 + MAX_FOUND);
}

#[test]
fn a_slot_one_list_drops_comes_back_through_another_that_still_names_it() {
    // Two machine services both list one service; the one that found it
    // lists it no more: dropped, then taken in again from the other's list
    // (every list is taken in again after a drop), its lister the other.
    let (a, b) = ("10.0.0.1:8893".to_owned(), "10.0.0.2:8893".to_owned());
    let services = Services::new(&[a.clone(), b.clone()]);
    let shared = vec![("10.0.0.3:80".to_owned(), Some("tally".to_owned()))];
    services.take_list(&a, List::Services, &shared, &[]);
    services.take_list(&b, List::Services, &shared, &[]);
    services.take_list(&a, List::Services, &[], &[]);
    // The other list again, unchanged: no longer skipped after the drop.
    services.take_list(&b, List::Services, &shared, &[]);
    let s = services.snapshot(Instant::now());
    assert_eq!(
        by_id(&s, "10.0.0.3:80").listed_by.as_deref(),
        Some(b.as_str())
    );
}

#[test]
fn a_listed_service_gets_the_token_only_at_its_machine_and_one_that_is_down_is_asked_less() {
    let token = std::path::PathBuf::from("/etc/mcontrol/rig.token");
    let machine = "10.77.9.67:8893".to_owned();
    let services = Services::new(std::slice::from_ref(&machine))
        .with_tokens(&[(machine.clone(), token.clone())]);
    // Its machine says its addresses (the stand-in's status, kept as read).
    let status = r#"{"app": "machine", "health": "ok", "contract": 2,
        "machine": {"name": "cam7", "addresses": ["10.77.9.67", "10.77.7.67"]}}"#;
    services.keep(&machine, Instant::now(), parse(&machine, status).unwrap());
    let listed = vec![
        ("10.77.9.67:8794".to_owned(), None),
        ("10.77.7.67:8795".to_owned(), None),
        ("10.9.9.9:80".to_owned(), None),
    ];
    services.take_list(&machine, List::Services, &listed, &[]);
    let token_of = |id: &str| {
        services
            .slots
            .read()
            .unwrap()
            .iter()
            .find(|s| s.service.id == id)
            .and_then(|s| s.token.clone())
    };
    // Its host, an address its machine says it has: the token; another
    // host: none.
    assert_eq!(token_of("10.77.9.67:8794"), Some(token.clone()));
    assert_eq!(token_of("10.77.7.67:8795"), Some(token));
    assert_eq!(token_of("10.9.9.9:80"), None);
    // A found service that stopped answering is asked only every
    // DOWN_EVERY; a configured one every round.
    let now = Instant::now();
    {
        let mut slots = services.slots.write().unwrap();
        for s in slots.iter_mut() {
            s.misses = MISSES;
            s.started = Some(now);
        }
    }
    assert_eq!(services.due(now), std::slice::from_ref(&machine));
    assert_eq!(services.due(now + DOWN_EVERY).len(), 4);
}

/// The machine services' answers at SNV on 20.12.2026 (#259).
const STRIH: &str =
    include_str!("../../../../../e2e/fixtures/rig-status-2026-12-20/strih-snv-machine.json");
const CAM2: &str =
    include_str!("../../../../../e2e/fixtures/rig-status-2026-12-20/cam2-machine.json");
const CAM3: &str =
    include_str!("../../../../../e2e/fixtures/rig-status-2026-12-20/cam3-machine.json");

/// `id` answers `body` now.
fn says(s: &Services, id: &str, body: &str) {
    s.keep(id, Instant::now(), parse(id, body).unwrap());
}

/// `id` does not answer.
fn refuses(s: &Services, id: &str) {
    s.take_in(id, Instant::now(), Err("Connection refused".into()));
}

/// `body` with `change` made to its list's entry `id`.
fn with_entry(body: &str, id: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut v: Value = serde_json::from_str(body).unwrap();
    let entry = v["services"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == id)
        .unwrap();
    change(entry);
    v.to_string()
}

/// Every service the page gets, by id, sorted.
fn ids(s: &Services) -> Vec<String> {
    let mut all: Vec<String> = s
        .snapshot(Instant::now())
        .into_iter()
        .map(|x| x.id)
        .collect();
    all.sort();
    all
}

const TALLY: &str = r#"{"app": "strih-tally", "version": "1.0", "health": "ok"}"#;

#[test]
fn a_listed_service_whose_app_the_config_names_on_that_machine_is_the_configs_one() {
    // SNV: the config names strih-tally at :9240, strih-snv's machine
    // service the same app at :9247 (it answers on both).
    let (tally, machine) = ("10.77.9.22:9240", "10.77.9.22:8893");
    let rest = ["10.77.9.22:8770", "10.77.9.22:8790"];
    let with = |more: &[&str]| -> Vec<String> {
        let mut all: Vec<String> = rest.iter().chain(more).map(|x| (*x).to_owned()).collect();
        all.push("10.77.9.22:8899".into());
        all.sort();
        all
    };
    let services = Services::new(&[tally.to_owned(), machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    // What runs at :9240 is not known before it answered once.
    assert_eq!(ids(&services), with(&[tally, machine, "10.77.9.22:9247"]));
    says(&services, tally, TALLY);
    for _ in 0..2 {
        services.find_listed();
        assert_eq!(ids(&services), with(&[tally, machine]));
    }
    // The machine service lists the config's one: its machine's word.
    let s = services.snapshot(Instant::now());
    assert_eq!(by_id(&s, tally).listed_by.as_deref(), Some(machine));
    // It stops answering: still the one row, in trouble.
    for _ in 0..MISSES {
        services.take_in(tally, Instant::now(), Err("refused".into()));
    }
    services.find_listed();
    assert_eq!(ids(&services), with(&[tally, machine]));
    let s = services.snapshot(Instant::now());
    assert!(by_id(&s, tally).unreachable());

    // Named twice on purpose: two, whichever the machine service lists.
    for second in ["10.77.9.22:9247", "10.77.9.22:9300"] {
        let services = Services::new(&[tally.to_owned(), second.to_owned(), machine.to_owned()]);
        for id in [tally, second] {
            says(&services, id, TALLY);
        }
        says(&services, machine, STRIH);
        services.find_listed();
        assert_eq!(ids(&services), with(&[tally, second, machine]));
    }

    // The config's one by the PC's other address, or by a name while its
    // status says the machine: that machine's. On another machine: not.
    let here = r#"{"app": "strih-tally", "health": "ok",
        "machine": {"name": "STRIH-SNV", "addresses": []}}"#;
    for (id, body, same) in [
        ("10.77.7.22:9240", TALLY, true),
        ("strih.lan:9240", here, true),
        ("strih.lan:9240", TALLY, false),
        ("10.77.9.204:9240", TALLY, false),
    ] {
        let services = Services::new(&[id.to_owned(), machine.to_owned()]);
        says(&services, id, body);
        says(&services, machine, STRIH);
        services.find_listed();
        let found = services
            .snapshot(Instant::now())
            .iter()
            .any(|x| x.id == "10.77.9.22:9247");
        assert_eq!(found, !same, "{id} {body}");
    }
}

#[test]
fn a_listed_service_its_machine_says_is_not_running_is_not_asked() {
    // cam2 at SNV: its intercom is switched off (the unit inactive, no
    // status read); cam3's runs.
    let (cam2, cam3) = ("10.77.9.62:8893", "10.77.9.63:8893");
    let services = Services::new(&[cam2.to_owned(), cam3.to_owned()]);
    says(&services, cam2, CAM2);
    says(&services, cam3, CAM3);
    services.find_listed();
    assert_eq!(ids(&services), [cam2, "10.77.9.63:8793", cam3]);
    assert!(
        !services
            .due(Instant::now())
            .contains(&"10.77.9.62:8793".to_owned())
    );
    // Started: asked from now; stopped: let go again.
    let started = CAM2.replace(
        r#""active":"inactive","state":null"#,
        r#""active":"active""#,
    );
    assert_ne!(started, CAM2);
    says(&services, cam2, &started);
    services.find_listed();
    assert_eq!(
        ids(&services),
        ["10.77.9.62:8793", cam2, "10.77.9.63:8793", cam3]
    );
    for _ in 0..MISSES {
        says(&services, cam2, CAM2);
        services.find_listed();
    }
    assert_eq!(ids(&services), [cam2, "10.77.9.63:8793", cam3]);

    // One that runs is asked, whatever else its machine says of it: being
    // started, its unit not read, no `active` in the list, its status not
    // read. So is one switched off that answers (its state read): its row
    // is where it is switched on again. One that does not run is left out
    // only when its machine's problems name it, or when it is switched off
    // on purpose: inactive, its unit disabled or masked, or one that starts
    // at boot and that its machine does not name (#353: held back by its own
    // start condition).
    let unit = |active: &str, enabled: &str| {
        serde_json::json!({"active": active, "state": null,
            "units": [{"name": "x.service", "enabled": enabled, "active": active},
                {"name": "x-mdns.service", "enabled": "enabled", "active": "active"}]})
    };
    let named = "x: x.service is failed although it starts at boot (enabled)";
    for (entry, problem, asked) in [
        (serde_json::json!({"active": "active"}), "", true),
        (serde_json::json!({"active": "activating"}), "", true),
        (serde_json::json!({"active": "reloading"}), "", true),
        (serde_json::json!({"active": "unknown"}), "", true),
        (serde_json::json!({}), "", true),
        (serde_json::json!({"active": null}), "", true),
        (
            unit("active", "enabled"),
            "x: its status http://10.77.9.67:8794/api/status is unreadable: timed out",
            true,
        ),
        (
            serde_json::json!({"active": "inactive", "state": "off",
                "units": [{"name": "x.service", "enabled": "disabled"}]}),
            named,
            true,
        ),
        // Named by its machine's problems.
        (unit("failed", "enabled"), named, false),
        (unit("inactive", "enabled"), named, false),
        (unit("deactivating", "enabled"), named, false),
        // Not named: another service's problem is not its own.
        (unit("failed", "enabled"), "", true),
        (
            unit("failed", "static"),
            "x-ray: x-ray.service is failed although it starts at boot (enabled)",
            true,
        ),
        // A unit that died and that mediabox-status never names.
        (unit("failed", "static"), "", true),
        (unit("failed", "disabled"), "", true),
        (unit("inactive", "static"), "", true),
        (unit("inactive", "unknown"), "", true),
        (unit("inactive", ""), "", true),
        (unit("deactivating", "disabled"), "", true),
        (serde_json::json!({"active": "inactive"}), "", true),
        // Switched off on purpose.
        (unit("inactive", "disabled"), "", false),
        (unit("inactive", "masked"), "", false),
        // Held back by its own start condition (#353).
        (unit("inactive", "enabled"), "", false),
        (unit("inactive", "enabled-runtime"), "", false),
        (
            unit("inactive", "enabled"),
            "x: x-mdns.service is inactive although it starts at boot (enabled)",
            false,
        ),
        // Its unit is named, only not under its id.
        (
            unit("inactive", "enabled"),
            "X: x.service is inactive although it starts at boot (enabled)",
            true,
        ),
        // In other words: it may be the service itself.
        (
            unit("inactive", "enabled"),
            "x: its mDNS name is taken",
            true,
        ),
    ] {
        let mut one = entry.clone();
        one["id"] = "x".into();
        one["app"] = "x".into();
        one["status_url"] = "http://10.77.9.67:8794/api/status".into();
        let problems: Vec<&str> = Some(problem)
            .filter(|p| !p.is_empty())
            .into_iter()
            .collect();
        let status = serde_json::json!({"app": "machine", "health": "ok",
            "problems": problems, "services": [one]});
        let by = "10.77.9.67:8893";
        let services = Services::new(&[by.to_owned()]);
        says(&services, by, &status.to_string());
        services.find_listed();
        assert_eq!(ids(&services).len() == 2, asked, "{entry} {problem:?}");
    }

    // One the config names is asked whatever its machine says.
    let intercom = "10.77.9.62:8793";
    let services = Services::new(&[intercom.to_owned(), cam2.to_owned()]);
    says(&services, cam2, CAM2);
    services.find_listed();
    assert_eq!(ids(&services), [intercom, cam2]);
    let s = services.snapshot(Instant::now());
    assert_eq!(by_id(&s, intercom).listed_by.as_deref(), Some(cam2));
}

#[test]
fn a_machine_service_the_config_names_is_not_found_again_at_the_machines_other_address() {
    let (other, _) = stand_in(&[("/api/status", 200, &machine_status("cam7", &[]))]);
    let (machine, routes) = stand_in(&[("/api/status", 200, &machine_status("cam7", &[]))]);
    routes.lock().unwrap().insert(
        "/api/machines".into(),
        (
            200,
            serde_json::json!([
                {"name": "CAM7", "status_url": format!("http://{other}/api/status")},
                {"name": "cam3", "status_url": "http://10.77.9.63:8893/api/status"}
            ])
            .to_string(),
        ),
    );
    let services = Services::new(std::slice::from_ref(&machine));
    services.read_all();
    assert_eq!(
        ids(&services),
        ["10.77.9.63:8893".to_owned(), machine.clone()]
    );
}

/// The config names cam7's machine service and its tally at an address cam7
/// had; a server started again knows them by their last word (#345). What
/// runs at the new address has its row: only a service that answered in this
/// run stands in for another.
#[test]
fn a_config_entry_out_of_date_hides_no_service_that_runs_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.db");
    let tally_status = r#"{"app": "tally", "version": "1.0.0", "health": "ok", "contract": 2,
        "machine": {"name": "cam7", "addresses": ["127.0.0.1"]}, "state": "on"}"#;
    let (old_cam7, its_old) = stand_in(&[("/api/status", 200, &machine_status("cam7", &[]))]);
    let (old_tally, its_old_tally) = stand_in(&[("/api/status", 200, tally_status)]);
    let (tally, _) = stand_in(&[("/api/status", 200, tally_status)]);
    let (cam7, _) = stand_in(&[(
        "/api/status",
        200,
        &machine_status("cam7", &[("tally", tally.as_str())]),
    )]);
    let (strih, its_strih) = stand_in(&[("/api/status", 200, &machine_status("strih-snv", &[]))]);
    let config = [strih, old_cam7, old_tally];
    let start = || Services::new(&config).kept_beside(&db);
    start().read_all();

    for moved in [&its_old, &its_old_tally] {
        moved.lock().unwrap().clear();
    }
    its_strih.lock().unwrap().insert(
        "/api/machines".into(),
        (
            200,
            serde_json::json!([
                {"name": "cam7", "status_url": format!("http://{cam7}/api/status")}
            ])
            .to_string(),
        ),
    );
    let again = start();
    for _ in 0..3 {
        again.read_all();
    }
    let s = again.snapshot(Instant::now());
    for id in [&cam7, &tally] {
        assert_eq!(by_id(&s, id).state().0, "ok");
    }
    // The config's own are known by their last word, and red.
    for (id, app) in [(&config[1], "machine"), (&config[2], "tally")] {
        let x = by_id(&s, id);
        assert_eq!((x.app.as_deref(), x.state().0), (Some(app), "bad"));
        assert_eq!(x.machine.map(|m| m.name).as_deref(), Some("cam7"));
    }
}

/// strih-snv's OBS at SNV on 20.12.2026.
const OBS: &str =
    include_str!("../../../../../e2e/fixtures/rig-status-2026-12-20/strih-snv-obs.json");

/// The entry of a service whose unit stopped and whose status nobody
/// answers, as mediabox-status gives it (camera-box `status.rs`).
fn died(active: &'static str) -> impl FnOnce(&mut Value) {
    move |e| {
        e["active"] = active.into();
        e["units"][0]["active"] = active.into();
        e["state"] = Value::Null;
        e["health"] = Value::Null;
        e["status_error"] = "connect 10.77.9.22:8899: Connection refused (os error 111)".into();
    }
}

#[test]
fn a_service_that_died_without_its_machine_naming_it_keeps_its_row() {
    // strih-snv: the OBS is the operator's user unit, whose `enabled`
    // mediabox-status cannot read; it names only a unit that starts at
    // boot. So the machine stays ok with no problem while its OBS is dead.
    // The same for a unit that failed and is `static`.
    let machine = "10.77.9.22:8893";
    let hub = r#"{"app": "intercom", "health": "ok"}"#;
    let static_failed = with_entry(STRIH, "intercom-hub", |e| {
        died("failed")(e);
        e["units"][0]["enabled"] = "static".into();
    });
    for (id, alive, dead) in [
        (
            "10.77.9.22:8899",
            OBS,
            with_entry(STRIH, "obs", died("inactive")),
        ),
        ("10.77.9.22:8790", hub, static_failed),
    ] {
        let services = Services::new(&[machine.to_owned()]);
        says(&services, machine, STRIH);
        services.find_listed();
        says(&services, id, alive);
        for _ in 0..2 * MISSES {
            refuses(&services, id);
            says(&services, machine, &dead);
            services.find_listed();
        }
        // Nobody but its own row says it.
        let s = services.snapshot(Instant::now());
        let m = by_id(&s, machine);
        assert_eq!((m.health.as_deref(), m.problems.len()), (Some("ok"), 0));
        assert!(by_id(&s, id).unreachable(), "{id}");

        // mcontrol started while it is dead: the same.
        let services = Services::new(&[machine.to_owned()]);
        says(&services, machine, &dead);
        services.find_listed();
        assert!(services.due(Instant::now()).contains(&id.to_owned()));
        refuses(&services, id);
        assert!(by_id(&services.snapshot(Instant::now()), id).unreachable());
    }
}

/// A tally service that takes numbers, its light A on a cambox.
const LIGHTS: &str = r#"{"app": "strih-tally", "health": "ok", "set_number": "SET-ID-OF",
    "links": [{"id": "a", "letter": "A", "to": "cam1", "driven_by": "cambox"}]}"#;

#[test]
fn a_row_goes_only_after_three_reads_in_a_row_say_so() {
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let restarting = {
        let body = with_entry(STRIH, "strih-tally", died("inactive"));
        let mut v: Value = serde_json::from_str(&body).unwrap();
        v["health"] = "warn".into();
        v["problems"] = serde_json::json!([
            "strih-tally: strih-tally.service is inactive although it starts at boot (enabled)"
        ]);
        v.to_string()
    };
    // Listed no more: the list names the machine's other services.
    let unlisted = {
        let mut v: Value = serde_json::from_str(STRIH).unwrap();
        v["services"]
            .as_array_mut()
            .unwrap()
            .retain(|e| e["id"] != "strih-tally");
        v.to_string()
    };
    for gone in [&restarting, &unlisted] {
        let services = Services::new(&[machine.to_owned()]);
        let drivers = || services.drivers_of(tally);
        says(&services, machine, STRIH);
        services.find_listed();
        says(&services, tally, LIGHTS);
        assert_eq!(drivers().len(), 1);
        // A read that lands on a restart, or on a list being written: the
        // same slot stays, with what it remembers. The same answer read
        // again (the machine missed a read) is no second word; a read
        // between them that says it is there starts the count anew.
        for _ in 0..3 {
            for _ in 1..MISSES {
                says(&services, machine, gone);
                for _ in 0..MISSES {
                    services.find_listed();
                }
            }
            assert!(ids(&services).contains(&tally.to_owned()));
            says(&services, machine, STRIH);
            services.find_listed();
        }
        // So does the machine's own silence.
        for _ in 1..MISSES {
            says(&services, machine, gone);
            services.find_listed();
        }
        for _ in 0..MISSES {
            refuses(&services, machine);
            services.find_listed();
        }
        assert_eq!(drivers().len(), 1);
        // MISSES in a row, while it does not answer itself either: it goes.
        for _ in 0..MISSES {
            refuses(&services, tally);
        }
        for _ in 0..MISSES {
            assert!(ids(&services).contains(&tally.to_owned()));
            says(&services, machine, gone);
            services.find_listed();
        }
        assert!(!ids(&services).contains(&tally.to_owned()));
    }
}

#[test]
fn a_machine_service_that_stopped_answering_leaves_none_of_its_services_out() {
    // cam2: its intercom does not run, and its machine's problem says so.
    let (machine, intercom) = ("10.77.9.62:8893", "10.77.9.62:8793");
    let asked = |s: &Services| s.due(Instant::now()).contains(&intercom.to_owned());
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, CAM2);
    services.find_listed();
    // It misses a read: its last answer still holds.
    for _ in 1..MISSES {
        refuses(&services, machine);
        services.find_listed();
        assert!(!asked(&services));
    }
    // It stopped answering: what it last said of the intercom counts for
    // nothing, so the intercom is asked and says itself that it is down.
    refuses(&services, machine);
    services.find_listed();
    assert!(asked(&services));
    refuses(&services, intercom);
    let s = services.snapshot(Instant::now());
    assert!(by_id(&s, machine).unreachable() && by_id(&s, intercom).unreachable());
    // Started meanwhile: it answers.
    says(
        &services,
        intercom,
        r#"{"app": "intercom", "health": "ok", "state": "on"}"#,
    );
    for _ in 0..2 * MISSES {
        refuses(&services, machine);
        services.find_listed();
    }
    let s = services.snapshot(Instant::now());
    assert_eq!(by_id(&s, intercom).state().0, "ok");
    // The machine service is back, its first answers older news (a service
    // it read before it started): the row stays.
    for _ in 1..MISSES {
        says(&services, machine, CAM2);
        services.find_listed();
    }
    says(
        &services,
        machine,
        &with_entry(CAM2, "intercom-cambox", |e| e["active"] = "active".into()),
    );
    services.find_listed();
    assert!(ids(&services).contains(&intercom.to_owned()));
}

#[test]
fn a_service_switched_off_on_purpose_is_never_red() {
    let (machine, intercom) = ("10.77.9.62:8893", "10.77.9.62:8793");
    let off = {
        let body = with_entry(CAM2, "intercom-cambox", |e| {
            e["units"][0]["enabled"] = "disabled".into();
        });
        let mut v: Value = serde_json::from_str(&body).unwrap();
        v["problems"].as_array_mut().unwrap().remove(0);
        v.to_string()
    };
    let running = with_entry(CAM2, "intercom-cambox", |e| e["active"] = "active".into());
    let on = r#"{"app": "intercom", "health": "ok", "state": "on"}"#;
    let row = |s: &Services| {
        s.snapshot(Instant::now())
            .into_iter()
            .find(|x| x.id == intercom)
            .map(|x| x.state().0)
    };
    // Switched off while its machine's word lags a read behind its own: it
    // misses its third read before its machine has said it three times.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, &running);
    services.find_listed();
    says(&services, intercom, on);
    for (read, body) in [&running, &off, &off, &off].into_iter().enumerate() {
        refuses(&services, intercom);
        says(&services, machine, body);
        services.find_listed();
        assert_ne!(row(&services), Some("bad"), "read {read}");
    }
    assert_eq!(row(&services), None);
    // Its machine service stops answering: it is asked, and nothing is
    // shown of it while it does not answer either (the machine's own row is
    // red).
    for _ in 0..2 * MISSES {
        refuses(&services, machine);
        services.find_listed();
        refuses(&services, intercom);
        assert_eq!(row(&services), None);
    }
    assert!(
        services
            .due(Instant::now() + DOWN_EVERY)
            .contains(&intercom.to_owned())
    );
    // Started meanwhile: it answers, and from then on it has its own voice.
    says(&services, intercom, on);
    assert_eq!(row(&services), Some("ok"));
    for _ in 0..MISSES {
        refuses(&services, intercom);
        refuses(&services, machine);
        services.find_listed();
    }
    assert_eq!(row(&services), Some("bad"));
}

#[test]
fn a_listed_service_on_another_machine_is_not_the_configs_one_here() {
    // strih-snv's list names an intercom at stream-snv's address: the
    // config's intercom of strih-snv is another one.
    let (hub, machine, other) = ("10.77.9.22:8790", "10.77.9.22:8893", "10.77.9.204:8790");
    let services = Services::new(&[hub.to_owned(), machine.to_owned()]);
    says(&services, hub, r#"{"app": "intercom", "health": "ok"}"#);
    for (at, found) in [(other, true), ("10.77.7.22:8790", false)] {
        let list = with_entry(STRIH, "intercom-hub", |e| {
            e["status_url"] = format!("http://{at}/api/status").into();
        });
        says(&services, machine, &list);
        services.find_listed();
        assert_eq!(ids(&services).contains(&at.to_owned()), found, "{at}");
    }
}

/// What `run` says in the log.
fn logged(run: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Kept(Arc<StdMutex<Vec<u8>>>);
    impl Write for Kept {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let kept = Kept::default();
    let into = kept.clone();
    let log = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || into.clone())
        .finish();
    // A second one beside it: with one alone, tracing asks a log line's
    // first user, another test's thread, whether anybody listens.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new());
    tracing::subscriber::with_default(log, run);
    let text = kept.0.lock().unwrap().clone();
    String::from_utf8(text).unwrap()
}

#[test]
fn why_a_listed_service_is_not_asked_is_said_once_per_change() {
    let (tally, machine) = ("10.77.9.22:9240", "10.77.9.22:8893");
    let services = Services::new(&[tally.to_owned(), machine.to_owned()]);
    let round = |body: &str| {
        says(&services, machine, body);
        services.find_listed();
    };
    let count = |log: &str, what: &str| log.matches(what).count();
    let twice = "10.77.9.22:9247: the config names it at 10.77.9.22:9240";
    let no_url = "names no status_url";
    let first = logged(|| {
        says(&services, tally, TALLY);
        round(STRIH);
        round(STRIH);
    });
    assert_eq!((count(&first, twice), count(&first, no_url)), (1, 1));
    // Another service goes: every list is taken in again, and only what is
    // new is said.
    let off = with_entry(STRIH, "bkshading-service", |e| {
        died("inactive")(e);
        e["units"][0]["enabled"] = "disabled".into();
    });
    let second = logged(|| (0..2 * MISSES).for_each(|_| round(&off)));
    assert_eq!(count(&second, "10.77.9.22:8770: switched off"), 1);
    assert_eq!((count(&second, twice), count(&second, no_url)), (0, 0));
    // On again, then off again: a change each time.
    let third = logged(|| {
        round(STRIH);
        (0..2 * MISSES).for_each(|_| round(&off));
    });
    assert_eq!(count(&third, "10.77.9.22:8770: switched off"), 1);
    assert_eq!((count(&third, twice), count(&third, no_url)), (0, 0));
}

/// What is true of a service and its machine service at one read.
#[derive(Debug, Clone, Copy)]
struct Now {
    /// Its unit, in systemd's words.
    active: &'static str,
    enabled: &'static str,
    /// The `state` its own status says; `None`: it does not answer.
    state: Option<&'static str>,
    /// Its machine service answers.
    machine: bool,
    /// Its own start condition holds it back (#353): it starts at boot and
    /// its machine says nothing of it.
    aside: bool,
}

/// What its row and its machine's must say at each read of a step.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Its own row is ok at the step's last read.
    Up,
    /// Its own row stays ok at every read.
    Kept,
    /// From this read of the step on, its own row or its machine's says what
    /// is wrong.
    Down(u32),
    /// Nothing is red of it and nobody names it, at every read.
    Off,
}

/// cam2's machine service and its intercom, read by read as `read_all` asks
/// them, on a clock of its own.
struct Life {
    services: Services,
    clock: Instant,
}

impl Life {
    const MACHINE: &str = "10.77.9.62:8893";
    const ID: &str = "10.77.9.62:8793";
    const NAME: &str = "intercom-cambox";

    /// The machine's status as mediabox-status gives it (camera-box
    /// `status.rs`): a stopped unit is its problem only when it starts at
    /// boot; `state` as the service's own status says it.
    fn status(now: Now) -> String {
        let body = with_entry(CAM2, Life::NAME, |e| {
            e["active"] = now.active.into();
            e["units"][0]["active"] = now.active.into();
            e["units"][0]["enabled"] = now.enabled.into();
            e["state"] = now.state.into();
        });
        let mut v: Value = serde_json::from_str(&body).unwrap();
        let named = now.enabled == "enabled" && now.active != "active" && !now.aside;
        v["health"] = if named { "warn" } else { "ok" }.into();
        v["problems"] = if named {
            let what = format!(
                "{0}: {0}.service is {1} although it starts at boot (enabled)",
                Life::NAME,
                now.active
            );
            serde_json::json!([what])
        } else {
            serde_json::json!([])
        };
        v.to_string()
    }

    /// One round of the reader.
    fn read(&mut self, now: Now) {
        self.clock += READ_EVERY;
        for id in self.services.due(self.clock) {
            let body = if id == Life::MACHINE {
                now.machine.then(|| Life::status(now))
            } else {
                assert_eq!(id, Life::ID);
                now.state.map(|state| {
                    serde_json::json!({"app": "intercom", "health": "ok", "state": state})
                        .to_string()
                })
            };
            let read = body
                .ok_or_else(|| "Connection refused".to_owned())
                .and_then(|b| parse(&id, &b));
            self.services.take_in(&id, self.clock, read);
        }
        self.services.find_listed();
    }

    /// `reads` rounds of `now`, `want` checked after each.
    fn step(&mut self, what: &str, now: Now, reads: u32, want: Want) {
        for k in 1..=reads {
            self.read(now);
            let all = self.services.snapshot(Instant::now());
            let own = all.iter().find(|s| s.id == Life::ID).map(|s| s.state().0);
            let machine = by_id(&all, Life::MACHINE);
            let silent = machine.unreachable();
            let named = !silent && machine.problems.iter().any(|p| p.starts_with(Life::NAME));
            let at = format!("{what}, read {k}: {now:?}, own {own:?}, named {named}");
            let heard = if now.machine {
                !silent
            } else {
                silent || k < MISSES
            };
            assert!(heard, "{at}");
            match want {
                Want::Up => assert!(k < reads || own == Some("ok") && !named, "{at}"),
                Want::Kept => assert_eq!(own, Some("ok"), "{at}"),
                Want::Down(from) => {
                    assert!(k < from || own == Some("bad") || named || silent, "{at}");
                    assert!(k < reads || own == Some("bad") || named, "{at}");
                }
                Want::Off => assert!(own != Some("bad") && !named, "{at}"),
            }
        }
    }
}

#[test]
fn a_service_has_a_voice_through_its_whole_life_and_is_never_red_when_switched_off() {
    // A unit that starts at boot (its machine names it when it is down),
    // a static one and one whose `enabled` its machine cannot read (OBS's:
    // neither is ever named). The last is switched off by its own state.
    for enabled in ["enabled", "static", "unknown"] {
        let mut life = Life {
            services: Services::new(&[Life::MACHINE.to_owned()]),
            clock: Instant::now(),
        };
        let runs = Now {
            active: "active",
            enabled,
            state: Some("on"),
            machine: true,
            aside: false,
        };
        let dead = Now {
            active: if enabled == "unknown" {
                "inactive"
            } else {
                "failed"
            },
            state: None,
            ..runs
        };
        let off = if enabled == "unknown" {
            Now {
                state: Some("off"),
                ..runs
            }
        } else {
            Now {
                active: "inactive",
                enabled: "disabled",
                state: None,
                ..runs
            }
        };
        let silent = |n: Now| Now {
            machine: false,
            ..n
        };
        // Rounds until one that stopped answering is asked again.
        let again = 2 + u32::try_from(DOWN_EVERY.as_secs() / READ_EVERY.as_secs()).unwrap();
        let long = 3 * MISSES;
        life.step("runs", runs, 3, Want::Up);
        life.step("dies", dead, long, Want::Down(MISSES));
        life.step("its machine dies too", silent(dead), long, Want::Down(1));
        life.step("the machine returns", dead, long, Want::Down(1));
        life.step("comes back", runs, again, Want::Up);
        for reads in 1..MISSES {
            let stopped = Now {
                active: "inactive",
                ..dead
            };
            life.step("restarts", stopped, reads, Want::Kept);
            life.step("is back", runs, 2, Want::Kept);
        }
        life.step("is switched off", off, long, Want::Off);
        life.step("its machine dies", silent(off), long, Want::Off);
        life.step("the machine returns", off, long, Want::Off);
        life.step("the machine dies again", silent(off), long, Want::Off);
        life.step("is started meanwhile", silent(runs), again, Want::Up);
        life.step(
            "dies, nobody else speaks",
            silent(dead),
            long,
            Want::Down(MISSES),
        );
        life.step("the machine returns", dead, long, Want::Down(1));
        life.step("comes back", runs, again, Want::Up);
        life.step("is switched off at once", off, 1, Want::Off);
        life.step("and on", runs, again, Want::Up);
        // cam2's intercom from EVENT to TEST and back (#353).
        if enabled == "enabled" {
            let aside = Now {
                active: "inactive",
                state: None,
                aside: true,
                ..runs
            };
            life.step("stands aside", aside, 4 * long, Want::Off);
            // The condition may lift while nobody speaks (TEST to EVENT):
            // its machine's last word excuses it no longer (#355).
            life.step("its machine dies", silent(aside), long, Want::Down(MISSES));
            life.step("the machine returns", aside, long, Want::Off);
            life.step("is started", runs, again, Want::Up);
            life.step("dies", dead, long, Want::Down(MISSES));
        }
    }
}

/// `body` as its machine service answers while its list cannot be read
/// (mediabox-status with `/etc/mediabox/services.json` unreadable): its
/// `services` as `list` (none: no field), the problem that says why.
fn unlisted(body: &str, list: Option<Value>) -> String {
    let mut v: Value = serde_json::from_str(body).unwrap();
    v["health"] = "bad".into();
    v["problems"] = serde_json::json!([
        "/etc/mediabox/services.json: Permission denied (os error 13); this machine's services cannot be listed"
    ]);
    match list {
        Some(l) => v["services"] = l,
        None => {
            v.as_object_mut().unwrap().remove("services");
        }
    }
    v.to_string()
}

#[test]
fn a_machine_status_that_lists_nothing_says_nothing_of_its_services() {
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let gone = {
        let mut v: Value = serde_json::from_str(STRIH).unwrap();
        v["services"]
            .as_array_mut()
            .unwrap()
            .retain(|e| e["id"] != "strih-tally");
        v.to_string()
    };
    for list in [Some(serde_json::json!([])), None] {
        let nothing = unlisted(STRIH, list.clone());
        let services = Services::new(&[machine.to_owned()]);
        says(&services, machine, STRIH);
        services.find_listed();
        says(&services, tally, LIGHTS);
        let all = ids(&services);
        assert_eq!(all.len(), 5, "{all:?}");
        // However often it says nothing: every row stays, dead or living.
        for _ in 0..3 * MISSES {
            refuses(&services, "10.77.9.22:8790");
            says(&services, machine, &nothing);
            services.find_listed();
            assert_eq!(ids(&services), all, "{list:?}");
        }
        // It is no answer in the count: one that leaves the tally out, then
        // nothing, then two more: the count starts anew after the nothing.
        says(&services, machine, &gone);
        services.find_listed();
        says(&services, machine, &nothing);
        services.find_listed();
        refuses(&services, tally);
        for _ in 1..MISSES {
            says(&services, machine, &gone);
            services.find_listed();
            refuses(&services, tally);
        }
        assert!(ids(&services).contains(&tally.to_owned()), "{list:?}");
        says(&services, machine, &gone);
        services.find_listed();
        assert!(!ids(&services).contains(&tally.to_owned()), "{list:?}");
    }

    // cam2: its intercom does not run and its machine's problem says so, so
    // it has no row. Its list unreadable, nobody says it any more: it is
    // asked, and says itself that it does not answer.
    let (cam2, intercom) = ("10.77.9.62:8893", "10.77.9.62:8793");
    let services = Services::new(&[cam2.to_owned()]);
    says(&services, cam2, CAM2);
    services.find_listed();
    assert!(!services.due(Instant::now()).contains(&intercom.to_owned()));
    says(
        &services,
        cam2,
        &unlisted(CAM2, Some(serde_json::json!([]))),
    );
    services.find_listed();
    assert!(services.due(Instant::now()).contains(&intercom.to_owned()));
    refuses(&services, intercom);
    assert!(by_id(&services.snapshot(Instant::now()), intercom).unreachable());

    // Switched off on purpose, then its list unreadable: asked, never red.
    let off = {
        let body = with_entry(CAM2, "intercom-cambox", |e| {
            e["units"][0]["enabled"] = "disabled".into();
        });
        let mut v: Value = serde_json::from_str(&body).unwrap();
        v["problems"].as_array_mut().unwrap().remove(0);
        v.to_string()
    };
    let services = Services::new(&[cam2.to_owned()]);
    says(&services, cam2, &off);
    services.find_listed();
    for _ in 0..2 * MISSES {
        says(&services, cam2, &unlisted(&off, None));
        services.find_listed();
        refuses(&services, intercom);
        let s = services.snapshot(Instant::now());
        assert!(!s.iter().any(|x| x.id == intercom && x.state().0 == "bad"));
    }
    // Still asked: every DOWN_EVERY, as a found one that does not answer.
    assert!(
        services
            .due(Instant::now() + DOWN_EVERY)
            .contains(&intercom.to_owned())
    );
}

#[test]
fn a_machine_the_venues_list_names_no_more_goes_only_after_three_answers() {
    // cam7's machine service, in the config, knows cam3's.
    let (other, _) = stand_in(&[("/api/status", 200, &machine_status("cam3", &[]))]);
    let (machine, routes) = stand_in(&[]);
    let venue = |names: &[(&str, &str)]| {
        let all: Vec<Value> = names
            .iter()
            .map(|(name, at)| {
                serde_json::json!({"name": name, "status_url": format!("http://{at}/api/status")})
            })
            .collect();
        (200, Value::from(all).to_string())
    };
    {
        let mut r = routes.lock().unwrap();
        r.insert(
            "/api/status".into(),
            (200, machine_status("cam7", &[("machine", &machine)])),
        );
        r.insert(
            "/api/machines".into(),
            venue(&[("cam7", &machine), ("cam3", &other)]),
        );
    }
    let services = Services::new(std::slice::from_ref(&machine));
    // Each round asks the venue's machines (they are asked every
    // MACHINES_EVERY).
    let round = || {
        *services.machines_at.lock().unwrap() = None;
        services.read_all();
    };
    let has = |id: &str| ids(&services).contains(&id.to_owned());
    round();
    assert!(has(&other));
    // Not named, not read, named again: the count starts anew each time.
    let without = venue(&[("cam7", &machine)]);
    for between in [
        venue(&[("cam7", &machine), ("cam3", &other)]),
        (503, "{}".into()),
    ] {
        for _ in 1..MISSES {
            routes
                .lock()
                .unwrap()
                .insert("/api/machines".into(), without.clone());
            round();
            assert!(has(&other));
        }
        routes
            .lock()
            .unwrap()
            .insert("/api/machines".into(), between);
        round();
        assert!(has(&other));
    }
    // MISSES answers in a row that do not name it: it goes.
    routes
        .lock()
        .unwrap()
        .insert("/api/machines".into(), without);
    for _ in 1..MISSES {
        round();
        assert!(has(&other));
    }
    round();
    assert!(!has(&other));
}

/// strih-snv's list with strih-tally's main unit `enabled` and `active` as
/// given, its status not read, and its side unit `strih-tally-mdns`
/// inactive although it starts at boot: its machine names the side unit.
fn tally_side_down(enabled: &str, active: &'static str) -> String {
    let body = with_entry(STRIH, "strih-tally", |e| {
        died(active)(e);
        e["units"][0]["enabled"] = enabled.into();
        e["units"][1]["active"] = "inactive".into();
    });
    let mut v: Value = serde_json::from_str(&body).unwrap();
    v["health"] = "warn".into();
    v["problems"] = serde_json::json!([
        "strih-tally: strih-tally-mdns.service is inactive although it starts at boot (enabled)"
    ]);
    v.to_string()
}

#[test]
fn a_service_is_switched_off_by_its_main_unit_whatever_its_side_units_say() {
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let red = |s: &Services| {
        s.snapshot(Instant::now())
            .iter()
            .any(|x| x.id == tally && x.state().0 == "bad")
    };
    // Switched off on purpose while its side unit is down: never red, not
    // while its machine service is silent either.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    says(&services, tally, LIGHTS);
    let off = tally_side_down("disabled", "inactive");
    for _ in 0..MISSES {
        refuses(&services, tally);
        says(&services, machine, &off);
        services.find_listed();
        assert!(!red(&services));
    }
    for _ in 0..2 * MISSES {
        refuses(&services, machine);
        services.find_listed();
        refuses(&services, tally);
        assert!(!red(&services));
    }
    // Dead with a main unit its machine never names (static): the problem
    // of its side unit does not say it, so its own row does.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    says(&services, tally, LIGHTS);
    let dead = tally_side_down("static", "failed");
    for _ in 0..2 * MISSES {
        refuses(&services, tally);
        says(&services, machine, &dead);
        services.find_listed();
    }
    assert!(by_id(&services.snapshot(Instant::now()), tally).unreachable());
    // Its main unit named too: its machine says it, the row may go.
    let both = {
        let mut v: Value = serde_json::from_str(&tally_side_down("enabled", "failed")).unwrap();
        v["problems"].as_array_mut().unwrap().push(
            "strih-tally: strih-tally.service is failed although it starts at boot (enabled)"
                .into(),
        );
        v.to_string()
    };
    for _ in 0..MISSES {
        says(&services, machine, &both);
        services.find_listed();
    }
    assert!(!ids(&services).contains(&tally.to_owned()));
}

#[test]
fn a_service_that_answers_keeps_its_row_whatever_its_unit_says() {
    // strih-tally runs outside its unit, which is switched off on purpose
    // (inactive, disabled); it says no state of its own.
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let outside = |health: Value| {
        with_entry(STRIH, "strih-tally", |e| {
            died("inactive")(e);
            e["units"][0]["enabled"] = "disabled".into();
            e["health"] = health;
        })
    };
    // Its machine read its health: it is asked, from the first word on.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, &outside("bad".into()));
    services.find_listed();
    assert!(services.due(Instant::now()).contains(&tally.to_owned()));
    // Its machine could not read it (no health): it keeps its row while it
    // answers itself.
    says(&services, tally, LIGHTS);
    for _ in 0..2 * MISSES {
        says(&services, tally, LIGHTS);
        says(&services, machine, &outside(Value::Null));
        services.find_listed();
        assert!(ids(&services).contains(&tally.to_owned()));
    }
    // It stops: never red, and it goes (switched off on purpose).
    for _ in 0..MISSES {
        refuses(&services, tally);
        says(&services, machine, &outside(Value::Null));
        services.find_listed();
        let s = services.snapshot(Instant::now());
        assert!(!s.iter().any(|x| x.id == tally && x.state().0 == "bad"));
    }
    assert!(!ids(&services).contains(&tally.to_owned()));
}

#[test]
fn only_a_problem_that_names_its_main_unit_names_a_service() {
    // Another machine service's own words.
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let with = |enabled: &str, problem: &str| {
        let body = with_entry(STRIH, "strih-tally", |e| {
            died("inactive")(e);
            e["units"][0]["enabled"] = enabled.into();
        });
        let mut v: Value = serde_json::from_str(&body).unwrap();
        v["health"] = "warn".into();
        v["problems"] = serde_json::json!([problem]);
        v.to_string()
    };
    let red = |s: &Services| {
        s.snapshot(Instant::now())
            .iter()
            .any(|x| x.id == tally && x.state().0 == "bad")
    };
    // Dead, and a problem of it that does not say so (no unit named): its
    // own row says it.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    says(&services, tally, LIGHTS);
    for _ in 0..2 * MISSES {
        refuses(&services, tally);
        says(
            &services,
            machine,
            &with("enabled", "strih-tally: its mDNS name is taken"),
        );
        services.find_listed();
    }
    assert!(red(&services));
    // Switched off on purpose while a problem names its main unit: off
    // first, never red, not while its machine service is silent either.
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    says(&services, tally, LIGHTS);
    let off = with(
        "disabled",
        "strih-tally: strih-tally.service is switched off",
    );
    for _ in 0..MISSES {
        refuses(&services, tally);
        says(&services, machine, &off);
        services.find_listed();
    }
    for _ in 0..2 * MISSES {
        refuses(&services, machine);
        services.find_listed();
        refuses(&services, tally);
        assert!(!red(&services));
    }
}

#[test]
fn a_service_its_machine_lists_no_more_goes_after_three_answers_answering_or_not() {
    // strih-snv's list leaves its tally out (uninstalled, or listed at
    // another port), while the tally still answers: its row goes as one
    // listed no more, whatever it says itself.
    let (machine, tally) = ("10.77.9.22:8893", "10.77.9.22:9247");
    let unlisted = {
        let mut v: Value = serde_json::from_str(STRIH).unwrap();
        v["services"]
            .as_array_mut()
            .unwrap()
            .retain(|e| e["id"] != "strih-tally");
        v.to_string()
    };
    let services = Services::new(&[machine.to_owned()]);
    says(&services, machine, STRIH);
    services.find_listed();
    for _ in 1..MISSES {
        says(&services, tally, LIGHTS);
        says(&services, machine, &unlisted);
        services.find_listed();
        assert!(ids(&services).contains(&tally.to_owned()));
    }
    says(&services, tally, LIGHTS);
    says(&services, machine, &unlisted);
    services.find_listed();
    assert!(!ids(&services).contains(&tally.to_owned()));
}

#[test]
fn a_machine_that_says_no_problems_at_all_lets_no_service_stand_aside() {
    // An answer without `problems`, or with one that is no list, says
    // nothing of a stopped service (#353): it is asked.
    let (machine, id) = ("10.77.9.62:8893", "10.77.9.62:8793");
    let aside = with_entry(CAM2, "intercom-cambox", |e| {
        e["active"] = "inactive".into();
        e["units"][0]["enabled"] = "enabled".into();
        e["state"] = Value::Null;
        e["health"] = Value::Null;
    });
    let mut v: Value = serde_json::from_str(&aside).unwrap();
    for (problems, asked) in [
        (Some(serde_json::json!([])), false),
        (Some(Value::Null), true),
        (Some("none".into()), true),
        (None, true),
    ] {
        match &problems {
            Some(p) => v["problems"] = p.clone(),
            None => {
                v.as_object_mut().unwrap().remove("problems");
            }
        }
        let services = Services::new(&[machine.to_owned()]);
        says(&services, machine, &v.to_string());
        services.find_listed();
        assert_eq!(
            ids(&services).contains(&id.to_owned()),
            asked,
            "{problems:?}"
        );
    }
}

/// stream-pp's machine service, 30.12.2026, 18:32 CET (#454): the units
/// of both programs are user units, whose `enabled` it cannot read.
const STREAM_PP: &str = r#"{"app": "machine", "version": "2.1.5", "health": "ok",
    "problems": [], "contract": 2, "state": "on",
    "machine": {"name": "stream-pp", "addresses": ["10.77.8.204"]}, "services": [
    {"id": "obs", "app": "obs", "status_url": "http://10.77.8.204:8899/api/status",
     "active": "active", "state": "on", "health": "warn",
     "units": [{"name": "strih-obs.service", "load": "unknown", "enabled": "unknown",
                "active": "active"}]},
    {"id": "streamer", "app": "streamer",
     "status_url": "http://10.77.8.204:8785/api/status",
     "active": "inactive", "state": null, "health": null,
     "units": [{"name": "streamer-engine.service", "load": "unknown", "enabled": "unknown",
                "active": "inactive"}]}]}"#;

#[test]
fn the_program_whose_place_obs_has_stands_aside_and_is_asked_when_obs_is_off() {
    let (machine, streamer) = ("10.77.8.204:8893", "10.77.8.204:8785");
    let shown = |body: &str| {
        let services = Services::new(&[machine.to_owned()]);
        for _ in 0..2 * MISSES {
            says(&services, machine, body);
            services.find_listed();
            if ids(&services).contains(&streamer.to_owned()) {
                refuses(&services, streamer);
            }
        }
        ids(&services).contains(&streamer.to_owned())
    };
    assert!(!shown(STREAM_PP));
    // Neither runs: nobody has the place, and that is a trouble.
    let off = with_entry(STREAM_PP, "obs", |e| e["state"] = "off".into());
    assert!(shown(&off));
    // It died, or its machine names it: it says so itself, or the machine.
    let died = with_entry(STREAM_PP, "streamer", |e| e["active"] = "failed".into());
    assert!(shown(&died));
    // Another service that stands still without a word is asked as before.
    let other = with_entry(STREAM_PP, "streamer", |e| e["app"] = "restreamer".into());
    assert!(shown(&other));
    // OBS's own status says `on` after a crash: its unit does not run.
    let crashed = with_entry(STREAM_PP, "obs", |e| e["active"] = "failed".into());
    assert!(shown(&crashed));
    // A machine that says no problems at all excuses nobody.
    let mute = STREAM_PP.replace(r#""problems": [],"#, "");
    assert!(shown(&mute));
}

#[test]
fn the_stream_pc_given_from_obs_to_streamer_and_back_has_no_row_in_trouble() {
    // The nights at SNV (#449): each has the PC for some hours.
    let (machine, streamer) = ("10.77.8.204:8893", "10.77.8.204:8785");
    let services = Services::new(&[machine.to_owned()]);
    let own = |s: &Services| {
        let all = s.snapshot(Instant::now());
        all.iter().find(|x| x.id == streamer).map(|x| x.state().0)
    };
    let step = |obs: &str, runs: bool, want: Option<&str>| {
        let body = with_entry(STREAM_PP, "obs", |e| e["state"] = obs.into());
        let body = with_entry(&body, "streamer", |e| {
            e["active"] = if runs { "active" } else { "inactive" }.into();
            e["state"] = if runs { "on".into() } else { Value::Null };
        });
        for _ in 0..2 * MISSES {
            says(&services, machine, &body);
            services.find_listed();
            if own(&services).is_some() && runs {
                let on = r#"{"app": "streamer", "health": "ok", "state": "on"}"#;
                says(&services, streamer, on);
            } else if own(&services).is_some() {
                refuses(&services, streamer);
            }
        }
        assert_eq!(own(&services), want, "obs {obs}, streamer runs: {runs}");
    };
    step("on", false, None);
    step("off", true, Some("ok"));
    step("on", false, None);
    // OBS went and streamer did not come: that is said.
    step("off", false, Some("bad"));
    step("off", true, Some("ok"));
}
