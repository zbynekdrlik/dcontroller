//! vswitcher as the program that cuts on a strih (#329). A strih is one
//! node of the video node list, whose URL is a follower of OBS's log; the
//! PC may cut with vswitcher instead, never with both. While a service of
//! the box's config (`[[services]]`) says `app: vswitcher` and `state: on`
//! on the node's machine and no OBS service there says it is on, the
//! reader asks that service what comes from the
//! cameras and turns it here into the read it knows ([`NodeRead`]), with
//! the line ids OBS's follower gives: the history, the alarms, the event
//! rows and the Map go on by them. Nothing else in the server knows this
//! format.
//!
//! `GET /api/v1/cameras` (vswitcher's docs/API.md): for each camera its
//! `way`, its `signal` and counts since the start of vswitcher. From 1.2.0
//! on `GET /api/v1/performance` has the bits a pixel of each that comes over
//! JPEG XS; the program's own come with the read of the PC that takes it.

use std::collections::HashMap;

use mcontrol_api as api;
use mcontrol_api::service::Service;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ConnRead, Listed, NodeRead};

/// Its `app` in the contract, and the kind of a node read from it.
pub const APP: &str = api::VSWITCHER;
const CAMERAS: &str = "/api/v1/cameras";
const PERFORMANCE: &str = "/api/v1/performance";

/// The vswitcher that cuts on the machine of `node`: one the services
/// name there and that said `on` in its newest answer; `held`: the node is
/// read from it now. Beside an OBS there that says it is on too,
/// neither word can be trusted alone (OBS's status follows its log and says
/// `on` after a crash; a vswitcher may end without a word), so the one the
/// cameras come to has the strih. `obs_gets` says whether OBS's pictures
/// of them grow, `None` while that is not known: then it stays as it is.
///
/// A vswitcher that stopped answering keeps the strih it had, so its
/// silence is said, and never takes one: it may have ended long ago.
pub fn on<'a>(
    node: &Listed,
    services: &'a [Service],
    held: bool,
    obs_gets: impl FnOnce() -> Option<bool>,
) -> Option<&'a Service> {
    on_there(node, services, APP, held, obs_gets)
}

/// [`on`] for the `app` that takes OBS's place on a box: streamer goes by
/// the same rule (#434).
pub(super) fn on_there<'a>(
    node: &Listed,
    services: &'a [Service],
    app: &str,
    held: bool,
    obs_gets: impl FnOnce() -> Option<bool>,
) -> Option<&'a Service> {
    let s = says_on(node, services, app)?;
    let silent = s.error.is_some();
    let obs_on = says_on(node, services, api::OBS).is_some_and(|o| o.error.is_none());
    let cuts = if silent && !held {
        false
    } else if obs_on {
        obs_gets().map_or(held, |gets| !gets)
    } else {
        true
    };
    cuts.then_some(s)
}

/// The service of `app` on the machine of `node`, a box the node list
/// names as an OBS one, whose newest answer said `on`.
pub(super) fn says_on<'a>(
    node: &Listed,
    services: &'a [Service],
    app: &str,
) -> Option<&'a Service> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let there = |s: &&Service| {
        s.app.as_deref().is_some_and(|a| same(a, app))
            && s.state.as_deref() == Some("on")
            && s.machine
                .as_ref()
                .is_some_and(|m| same(&m.name, &node.name))
    };
    same(&node.kind, api::OBS)
        .then(|| services.iter().find(there))
        .flatten()
}

/// The pictures from the venue's cameras, or from what else is named in
/// `cameras`, that `read` counts, by line.
#[derive(Debug, PartialEq)]
pub struct Pictures(String, HashMap<String, u64>);

impl Pictures {
    /// Whether a line's grew since `was`, `None` when `was` is another
    /// run's. By line: one opened again counts anew.
    pub fn grew(&self, was: &Pictures) -> Option<bool> {
        let more = |(id, n): (&String, &u64)| was.1.get(id).is_some_and(|w| n > w);
        (self.0 == was.0).then(|| self.1.iter().any(more))
    }
}

pub fn pictures(read: &NodeRead, cameras: &[&str]) -> Pictures {
    let lines = read
        .connections
        .iter()
        .filter(|c| c.direction == "in")
        .filter(|c| cameras.iter().any(|x| x.eq_ignore_ascii_case(&c.source)))
        .filter_map(|c| Some((c.id.clone(), c.frames_received.as_u64()?)))
        .collect();
    Pictures(read.run_id.clone(), lines)
}

/// Where what comes from its cameras is read.
pub fn url(s: &Service) -> String {
    format!("http://{}{CAMERAS}", s.id)
}

/// Where the quality of what comes is read.
pub fn quality_url(s: &Service) -> String {
    format!("http://{}{PERFORMANCE}", s.id)
}

/// Each camera's bits a pixel, now and the lowest of the last hour, as
/// `/api/v1/performance` gives them; none from a version before 1.2.0.
fn qualities(body: &str) -> HashMap<String, (f64, Option<f64>)> {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let cameras = v.get("cameras").and_then(Value::as_array);
    cameras
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let q = c.get("quality")?;
            let bits = |k: &str| q.get(k).and_then(Value::as_f64);
            let name = c.get("camera")?.as_str()?.to_lowercase();
            Some((name, (bits("bitsPerPixel")?, bits("lowestInHour"))))
        })
        .collect()
}

/// One camera as `/api/v1/cameras` gives it. As read: a field that is not
/// there (NDI names no damaged or lost picture) or of another type never
/// refuses the read.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Camera {
    camera: Value,
    /// The computer that sends the strih's program, as streamer says it
    /// (#434); a camera is named by `camera`.
    pub(super) from: Value,
    way: Value,
    signal: Value,
    received: Value,
    damaged: Value,
    lost: Value,
    /// Those of `lost` that the camera's box did not send itself, and
    /// whether that box gets a picture from its camera (#452).
    left_out: Value,
    has_signal: Value,
    dropped: Value,
    /// Those of `dropped` whose slot has a newer one: the camera sends
    /// more than the program takes (zbynekdrlik/vswitcher#50).
    surplus: Value,
    repeated: Value,
    /// From the capture to the program (asked for in #329); a line without
    /// it is not measured.
    latency_ms: Value,
    resend_hold_ms: Value,
    asked: Value,
    asked_slices: Value,
    recovered: Value,
    too_late: Value,
}

/// The read of `node` from what the vswitcher `s` answered, `performance`
/// its answer about the quality (empty: none). Only cameras
/// of the venue (`cameras`, the node list's) are taken, as camera-box
/// reports a strih's inputs (#1569). `now`: unix seconds.
pub fn read(
    body: &str,
    performance: &str,
    node: &str,
    s: &Service,
    cameras: &[&str],
    now: i64,
) -> Result<NodeRead, String> {
    let found: Vec<Value> =
        serde_json::from_str(body).map_err(|e| format!("its cameras are not read: {e}"))?;
    let run_id = s.run_id.clone().unwrap_or_default();
    let began = s
        .status
        .get("uptimeS")
        .and_then(Value::as_i64)
        .map(|up| now - s.age_s.unwrap_or(0) - up)
        .and_then(|t| time::OffsetDateTime::from_unix_timestamp(t).ok())
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        });
    let qualities = qualities(performance);
    let connections = found
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Camera>(v).ok())
        .filter_map(|c| {
            let name = c.camera.as_str()?.to_owned();
            let ours = cameras.iter().any(|x| x.eq_ignore_ascii_case(&name));
            let quality = qualities.get(&name.to_lowercase()).copied();
            ours.then(|| line(name, c, quality, node, &run_id))
        })
        .collect();
    Ok(NodeRead {
        run_id,
        run_start: began.unwrap_or_default(),
        connections,
        ..NodeRead::default()
    })
}

pub(super) fn line(
    camera: String,
    c: Camera,
    quality: Option<(f64, Option<f64>)>,
    node: &str,
    run_id: &str,
) -> ConnRead {
    let ndi = c
        .way
        .as_str()
        .is_some_and(|w| w.eq_ignore_ascii_case("ndi"));
    let (kind, input) = if ndi {
        ("ndi", format!("NDI {camera}"))
    } else {
        ("jxs", format!("JXS {camera} src"))
    };
    let count = |v: &Value| v.as_u64().unwrap_or(0);
    // A line whose losses are not said (NDI's never are) must not read as
    // a clean one: it is not measured.
    let measured = c.lost.is_u64() && c.damaged.is_u64();
    let (health, problem) = match c.signal.as_str().unwrap_or("") {
        "ok" if measured => ("ok", None),
        "late" => ("warn", Some("pictures come late")),
        "lost" => ("bad", Some("no picture for over half a second")),
        "off" => ("bad", Some("no picture yet")),
        _ => ("", None),
    };
    let judged = !ndi && !health.is_empty();
    // Late is what missed its slot, never a faster camera's surplus. NDI
    // comes at the camera's own rate: without the surplus said, nobody
    // knows how many were late (#355).
    let late = match (c.dropped.as_u64(), c.surplus.as_u64()) {
        (Some(dropped), Some(surplus)) => json!(dropped.saturating_sub(surplus)),
        (_, None) if ndi => Value::Null,
        _ => c.dropped,
    };
    let quality = quality.filter(|_| !ndi);
    ConnRead {
        id: format!("{kind}:{node}:{input}"),
        source: camera,
        sink: node.to_owned(),
        sink_input: input,
        kind: kind.to_owned(),
        direction: "in".to_owned(),
        latency_ms: c.latency_ms.as_f64().filter(|_| measured),
        frames_lost: count(&c.lost).saturating_sub(count(&c.left_out)),
        jxs_frames_skipped: c.left_out,
        dark: c.has_signal == json!(false),
        slices_concealed: count(&c.damaged),
        frames_duplicated: count(&c.repeated),
        jxs_dropped_unread: late,
        frames_received: c.received,
        resend_hold_ms: c.resend_hold_ms,
        jxs_asked_datagrams: c.asked,
        jxs_asked_slices: c.asked_slices,
        jxs_recovered: c.recovered,
        jxs_too_late: c.too_late,
        counters_since: run_id.to_owned(),
        bpp: quality.map_or(Value::Null, |q| json!(q.0)),
        quality_detail: quality.map_or(Value::Null, |(now, lowest)| {
            json!(match lowest {
                Some(l) => format!("{now} bpp · lowest in the last hour {l} bpp"),
                None => format!("{now} bpp"),
            })
        }),
        quality_health: if judged { json!(health) } else { Value::Null },
        quality_problems: problem
            .filter(|_| judged)
            .map_or(Value::Null, |p| json!([p])),
        ..ConnRead::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Counters, Quality, delta, delta_pictures};
    use super::*;
    use mcontrol_api::service::ServiceMachine;

    fn strih() -> Listed {
        Listed {
            name: "strih-a".into(),
            kind: "obs".into(),
            url: "http://10.0.0.2:8899/video-connections.json".into(),
        }
    }

    fn vswitcher(state: &str) -> Service {
        Service {
            id: "10.0.0.2:8780".into(),
            app: Some("vswitcher".into()),
            run_id: Some("r1".into()),
            state: Some(state.into()),
            age_s: Some(5),
            status: json!({"uptimeS": 100}),
            machine: Some(ServiceMachine {
                name: "Strih-A".into(),
                addresses: Vec::new(),
            }),
            ..Service::default()
        }
    }

    #[test]
    fn a_strih_is_read_from_the_vswitcher_that_is_on_there() {
        let at = |s: Service, l: &Listed| on(l, &[s], true, || panic!("no OBS is on")).map(url);
        assert_eq!(
            at(vswitcher("on"), &strih()).as_deref(),
            Some("http://10.0.0.2:8780/api/v1/cameras")
        );
        // It stopped answering while on: still the one asked.
        let silent = Service {
            error: Some("refused".into()),
            ..vswitcher("on")
        };
        assert!(at(silent, &strih()).is_some());
        // Switched off, on another machine, on none it names, another app,
        // and a camera's node.
        assert_eq!(at(vswitcher("off"), &strih()), None);
        let mut other = vswitcher("on");
        other.machine.as_mut().unwrap().name = "strih-b".into();
        assert_eq!(at(other, &strih()), None);
        let nameless = Service {
            machine: None,
            ..vswitcher("on")
        };
        assert_eq!(at(nameless, &strih()), None);
        let tally = Service {
            app: Some("tally".into()),
            ..vswitcher("on")
        };
        assert_eq!(at(tally, &strih()), None);
        let camera = Listed {
            kind: "cambox".into(),
            ..strih()
        };
        assert_eq!(at(vswitcher("on"), &camera), None);
    }

    fn obs(state: &str, error: Option<&str>) -> Service {
        Service {
            id: "10.0.0.2:8899".into(),
            app: Some("OBS".into()),
            error: error.map(str::to_owned),
            ..vswitcher(state)
        }
    }

    /// One that said `on` and answers no more.
    fn gone() -> Service {
        Service {
            error: Some("refused".into()),
            ..vswitcher("on")
        }
    }

    #[test]
    fn a_strih_is_vswitchers_while_no_obs_there_says_it_is_on() {
        let at = |s: &[Service], held| on(&strih(), s, held, || panic!("asked")).is_some();
        let mut other = obs("on", None);
        other.machine.as_mut().unwrap().name = "strih-b".into();
        // Off, silent, of another PC.
        for o in [obs("off", None), obs("on", Some("refused")), other] {
            for held in [true, false] {
                assert!(at(&[vswitcher("on"), o.clone()], held));
            }
            // A silent vswitcher keeps a strih, so its silence is said, and
            // never takes one: it may have ended long ago.
            assert!(at(&[gone(), o.clone()], true));
            assert!(!at(&[gone(), o], false));
        }
    }

    #[test]
    fn with_both_on_the_strih_is_the_ones_whose_cameras_come() {
        let at = |v: Service, held, gets| {
            on(&strih(), &[v, obs("on", None)], held, move || gets).is_some()
        };
        for held in [true, false] {
            // OBS gets the cameras, whatever its health: a vswitcher tried
            // beside it, or one it took over from.
            assert!(!at(vswitcher("on"), held, Some(true)));
            assert!(!at(gone(), held, Some(true)));
            // OBS crashed (its status follows its log and says `on` still),
            // or runs without its cameras (live 23.12.2026 16:20 CET).
            assert!(at(vswitcher("on"), held, Some(false)));
            // Not known yet: as it is.
            assert_eq!(at(vswitcher("on"), held, None), held);
        }
        // Both dead: the one that cut last is said.
        assert!(at(gone(), true, Some(false)));
        // One that ended long ago is not asked after.
        assert!(!at(gone(), false, Some(false)));
    }

    #[test]
    fn the_pictures_obs_gets_are_those_of_the_venues_cameras() {
        let line = |source: &str, direction: &str, n: Value| ConnRead {
            id: format!("{source}/{direction}"),
            source: source.into(),
            direction: direction.into(),
            frames_received: n,
            ..ConnRead::default()
        };
        let read = |run: &str, two: Value, three: u64, graphics: u64| {
            let r = NodeRead {
                run_id: run.into(),
                connections: vec![
                    line("cam2", "in", two),
                    line("CAM3", "in", json!(three)),
                    line("cam3", "out", json!(graphics)),
                    // Graphics come to an OBS that has no camera.
                    line("", "in", json!(graphics)),
                ],
                ..NodeRead::default()
            };
            pictures(&r, &["cam2", "cam3"])
        };
        let was = read("r1", json!(900), 900, 900);
        let grew = |now: Pictures| now.grew(&was);
        assert_eq!(grew(read("r1", json!(900), 1050, 900)), Some(true));
        assert_eq!(grew(read("r1", json!(900), 900, 1050)), Some(false));
        assert_eq!(grew(read("r1", Value::Null, 900, 900)), Some(false));
        // An input opened again counts anew; the other goes on.
        assert_eq!(grew(read("r1", json!(5), 1050, 900)), Some(true));
        assert_eq!(grew(read("r2", json!(5), 5, 5)), None);
    }

    #[test]
    fn an_odd_field_never_refuses_the_read_and_what_is_not_said_is_not_measured() {
        let body = r#"[{"camera": "cam2", "way": "jpeg-xs", "signal": null, "received": 9,
            "damaged": 0, "lost": 0, "latencyMs": "70"}, 7, {"way": "ndi"},
            {"camera": "cam3", "way": "jpeg-xs", "signal": "ok", "received": 9,
             "damaged": 0, "latencyMs": 70},
            {"camera": "cam4", "way": "ndi", "signal": "ok", "received": 9, "latencyMs": 90},
            {"camera": "cam5", "way": "jpeg-xs", "signal": "ok", "received": 9,
             "damaged": 0, "lost": 0, "latencyMs": 70}]"#;
        let cams = ["cam2", "cam3", "cam4", "cam5"];
        let r = read(body, "", "strih-a", &vswitcher("on"), &cams, 0).unwrap();
        // A line whose losses are not said never reads as a clean one.
        let ms: Vec<_> = r.connections.iter().map(|c| c.latency_ms).collect();
        assert_eq!(ms, [None, None, None, Some(70.0)]);
        let ok = |i: usize| r.connections[i].quality_health == json!("ok");
        assert_eq!((ok(1), ok(3)), (false, true));
    }

    #[test]
    fn what_a_cameras_box_left_out_without_a_signal_is_no_loss() {
        // Each read: when, what was lost and left out, whether it has a
        // signal; what each adds: lost on the way, and never arrived.
        let added = |reads: &[(i64, u64, u64, Value)]| {
            let mut before: Option<Counters> = None;
            let mut added = Vec::new();
            for (s, lost, left_out, signal) in reads {
                let body = json!([{"camera": "cam4", "way": "jpeg-xs", "signal": "ok",
                    "received": 9, "damaged": 0, "lost": lost, "leftOut": left_out,
                    "hasSignal": signal}])
                .to_string();
                let r = read(&body, "", "strih-b", &vswitcher("on"), &["cam4"], 0).unwrap();
                let now = Counters::of(&r.run_id, &r.connections[0]);
                let now = now.in_run(before.as_ref(), Some(1), 10_000 + s);
                let b = before.as_ref();
                added.push((delta(b, &now).0, delta_pictures(b, &now).1.unwrap()));
                before = Some(now);
            }
            added.split_off(1)
        };
        let (dark, lit) = (|| json!(false), || json!(true));
        // PP, 30.12.2026, 17:43 CET: cam4 was switched on (#452). With a
        // signal they count, as never arrived and not as lost; what is lost
        // on the way counts in the dark too.
        let on = [
            (0, 0, 0, dark()),
            (100, 3, 3, dark()),
            (110, 5, 3, dark()),
            (120, 6, 4, lit()),
            (130, 6, 4, lit()),
            (300, 11, 7, lit()),
        ];
        assert_eq!(added(&on), [(0, 0), (2, 0), (0, 0), (0, 0), (2, 3)]);
        // 16:36: the box of a camera that is off was started anew, and did
        // not say for a moment whether it has a signal.
        let anew = [
            (0, 0, 0, dark()),
            (90, 0, 0, dark()),
            (100, 0, 0, Value::Null),
            (110, 7, 7, dark()),
        ];
        assert_eq!(added(&anew), [(0, 0), (0, 0), (0, 0)]);
        // A signal that fails for some seconds, again and again (#454).
        let flaps = [
            (0, 0, 0, lit()),
            (90, 4, 4, dark()),
            (100, 6, 6, lit()),
            (190, 9, 9, dark()),
            (200, 9, 9, lit()),
        ];
        assert_eq!(added(&flaps), [(0, 4), (0, 2), (0, 3), (0, 0)]);
    }

    #[test]
    fn what_a_box_leaves_out_just_after_its_camera_came_is_no_loss_either() {
        // PP's cam4, 30.12.2026 (#452): the signal was there for good from
        // 17:46:28 CET, its box left out pictures until 17:47:47.
        let reads = [
            (0, 8, false),
            (60, 8, false),
            (70, 10, true),
            (80, 15, true),
            (140, 18, true),
            (150, 18, true),
            (260, 21, true),
        ];
        let mut before: Option<Counters> = None;
        let mut counted = Vec::new();
        for (s, left_out, signal) in reads {
            let body = json!([{"camera": "cam4", "way": "jpeg-xs", "signal": "ok",
                "received": 9, "damaged": 0, "lost": left_out, "leftOut": left_out,
                "hasSignal": signal}])
            .to_string();
            let r = read(&body, "", "strih-b", &vswitcher("on"), &["cam4"], 0).unwrap();
            let now = Counters::of(&r.run_id, &r.connections[0]);
            let now = now.in_run(before.as_ref(), Some(1), 10_000 + s);
            counted.push(delta_pictures(before.as_ref(), &now).1);
            before = Some(now);
        }
        let none = Some(0);
        assert_eq!(counted, [none, none, none, none, none, none, Some(3)]);
    }

    /// The answer of vswitcher's docs/API.md.
    const CAMERAS: &str = r#"[
        {"camera": "cam2", "way": "jpeg-xs", "address": "0.0.0.0:7002", "signal": "ok",
         "received": 107893, "damaged": 4, "lost": 2, "shown": 107892, "repeated": 3,
         "dropped": 1, "offClock": 0},
        {"camera": "cam3", "way": "ndi", "address": "CAM3 (x)", "signal": "off",
         "received": 0, "shown": 0, "repeated": 0, "dropped": 0, "offClock": 0},
        {"camera": "cam6", "way": "jpeg-xs", "signal": "off", "received": 0}]"#;

    #[test]
    fn its_counts_are_the_strihs_lines_by_the_ids_they_had() {
        let r = read(
            CAMERAS,
            "",
            "strih-a",
            &vswitcher("on"),
            &["cam2", "cam3"],
            1_000,
        )
        .unwrap();
        // cam6 is no camera of the venue.
        let ids: Vec<&str> = r.connections.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["jxs:strih-a:JXS cam2 src", "ndi:strih-a:NDI cam3"]);
        assert_eq!(r.run_id, "r1");
        assert_eq!(super::super::run_start(&r), Some(895));
        let c = &r.connections[0];
        assert_eq!(
            (c.source.as_str(), c.sink.as_str(), c.direction.as_str()),
            ("cam2", "strih-a", "in")
        );
        // Not said by 0.10.0: not measured, never a 0.
        assert_eq!((c.latency_ms, c.resend()), (None, None));
        assert!(c.resend_hold_ms.is_null());
        let n = Counters::of(&r.run_id, c);
        assert_eq!((n.lost, n.concealed, n.duplicated), (2, 4, 3));
        assert_eq!((n.late, n.received), (Some(1), Some(107_893)));
        assert_eq!(Quality::of(c).0.health.as_deref(), Some("ok"));
        // NDI: no word on its quality, as OBS's lines have none.
        assert!(Quality::of(&r.connections[1]).0.is_none());
    }

    #[test]
    fn a_camera_over_jpeg_xs_has_its_bits_a_pixel_and_a_lower_one_is_no_trouble() {
        let cameras = r#"[
            {"camera": "cam2", "way": "jpeg-xs", "signal": "ok", "damaged": 0, "lost": 0},
            {"camera": "cam3", "way": "jpeg-xs", "signal": "ok", "damaged": 0, "lost": 0},
            {"camera": "cam5", "way": "jpeg-xs", "signal": "ok", "damaged": 0, "lost": 0},
            {"camera": "cam6", "way": "ndi", "signal": "ok"}]"#;
        // docs/API.md of vswitcher 1.2.0.
        let performance = r#"{"slotMs": 33.3, "cameras": [
            {"camera": "cam2", "reserveMs": 19, "quality": {"bitsPerPixel": 8, "lowestInHour": 8}},
            {"camera": "Cam3", "reserveMs": 18, "quality": {"bitsPerPixel": 6, "lowestInHour": 4}},
            {"camera": "cam5", "reserveMs": 21},
            {"camera": "cam6", "quality": {"bitsPerPixel": 8}}, 7],
            "stream": {"quality": {"bitsPerPixel": 8, "lowestInHour": 8}}}"#;
        let cams = ["cam2", "cam3", "cam5", "cam6"];
        let of = |performance: &str| -> Vec<(Option<f64>, Option<String>, Option<String>)> {
            read(cameras, performance, "strih-a", &vswitcher("on"), &cams, 0)
                .unwrap()
                .connections
                .iter()
                .map(|c| {
                    let (q, misfits) = Quality::of(c);
                    assert!(misfits.is_empty(), "{misfits:?}");
                    (q.bpp, q.detail, q.health)
                })
                .collect()
        };
        let ok = || Some("ok".to_owned());
        let said = |bpp, t: &str| (Some(bpp), Some(t.to_owned()), ok());
        assert_eq!(
            of(performance),
            [
                said(8.0, "8 bpp · lowest in the last hour 8 bpp"),
                said(6.0, "6 bpp · lowest in the last hour 4 bpp"),
                (None, None, ok()),
                // NDI has none.
                (None, None, None),
            ]
        );
        // Before 1.2.0, or not answered: the lines as they were.
        for older in ["", r#"{"cameras": [{"camera": "cam2", "reserveMs": 19}]}"#] {
            assert!(of(older).iter().all(|q| q.0.is_none() && q.1.is_none()));
        }
    }

    #[test]
    fn what_a_later_vswitcher_says_of_latency_and_resend_is_read() {
        let body = r#"[{"camera": "cam2", "way": "jpeg-xs", "signal": "lost", "received": 9,
            "damaged": 0, "lost": 0, "asked": 8, "latencyMs": 70.5, "resendHoldMs": 27,
            "askedSlices": 5, "recovered": 4, "tooLate": 1}]"#;
        let r = read(body, "", "strih-a", &vswitcher("on"), &["cam2"], 0).unwrap();
        let c = &r.connections[0];
        assert_eq!(c.latency_ms, Some(70.5));
        assert_eq!(c.resend_hold_ms.as_u64(), Some(27));
        let s = c.resend().unwrap();
        assert_eq!(
            (s.asked_packets, s.asked_slices, s.recovered, s.too_late),
            (8, 5, 4, 1)
        );
        let (q, misfits) = Quality::of(c);
        assert_eq!(q.health.as_deref(), Some("bad"));
        assert_eq!(q.problems, ["no picture for over half a second"]);
        assert!(misfits.is_empty(), "{misfits:?}");
        let then = Counters {
            lost: 3,
            ..Counters::of("r1", c)
        };
        assert_eq!(delta(Some(&Counters::of("r1", c)), &then).0, 3);
    }

    /// The pictures taken too late that `camera` counts.
    fn late(camera: &str) -> Option<u64> {
        let r = read(
            &format!(r#"[{{"camera": "cam2", "signal": "ok", {camera}}}]"#),
            "",
            "strih-a",
            &vswitcher("on"),
            &["cam2"],
            0,
        )
        .unwrap();
        Counters::of("r1", &r.connections[0]).late
    }

    #[test]
    fn a_faster_cameras_surplus_is_never_a_late_picture() {
        // strih-snv, 24.12.2026 21:27 CET, vswitcher 1.1.0: 60 pictures a
        // second into a program of 30, nothing late (#355).
        let live = r#""way": "ndi", "received": 191209, "shown": 95604,
            "repeated": 0, "dropped": 95604, "offClock": 0, "latencyMs": 80"#;
        assert_eq!(late(live), None);
        assert_eq!(late(&format!(r#"{live}, "surplus": 95604"#)), Some(0));
        assert_eq!(late(&format!(r#"{live}, "surplus": 95601"#)), Some(3));
        // JPEG XS comes at the program's own rate; said, it counts there too.
        let jxs = r#""way": "jpeg-xs", "damaged": 0, "lost": 0, "dropped": 7"#;
        assert_eq!(late(jxs), Some(7));
        assert_eq!(late(&format!(r#"{jxs}, "surplus": 5"#)), Some(2));
        // Never below none, and no count of another type.
        assert_eq!(late(&format!(r#"{jxs}, "surplus": 9"#)), Some(0));
        assert_eq!(late(r#""way": "ndi", "dropped": "x", "surplus": 1"#), None);
        assert_eq!(late(r#""way": "ndi", "dropped": 4, "surplus": null"#), None);
    }

    #[test]
    fn an_answer_that_is_no_list_of_cameras_is_a_node_not_read() {
        let e = read(
            r#"{"error": "off"}"#,
            "",
            "strih-a",
            &vswitcher("on"),
            &[],
            0,
        )
        .unwrap_err();
        assert!(e.starts_with("its cameras are not read"), "{e}");
        // The simulator's own answer (0.10.0, 23.12.2026).
        let sim = include_str!("../../../../e2e/fixtures/vswitcher-0.10.0/cameras.json");
        let r = read(sim, "", "strih-a", &vswitcher("on"), &["cam2", "cam5"], 0).unwrap();
        assert_eq!(r.connections.len(), 2);
    }
}
