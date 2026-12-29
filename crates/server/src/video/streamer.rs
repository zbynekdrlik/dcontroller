//! streamer as the program that makes the broadcast on a stream PC (#434),
//! as vswitcher cuts on a strih. The PC is one node of the video node list,
//! whose URL is a follower of OBS's log. While a service of the box's config
//! says `app: streamer` and `state: on` on that machine and no OBS there
//! says it is on, the node is read from it.
//!
//! `GET /api/v1/inputs` (zbynekdrlik/streamer#13) says in vswitcher's words
//! what arrives of the strih's program, and since when it counts: the
//! engine that counts can start again under the same `run_id`.

use mcontrol_api as api;
use mcontrol_api::service::Service;
use serde::Deserialize;

use super::{Listed, NodeRead, vswitcher};

const INPUTS: &str = "/api/v1/inputs";
/// The strih's program by the name it has on every stream PC.
const PROGRAM: &str = "PGM";

/// The streamer that has the PC of `node`; `held`: the node is read from it
/// now. Beside an OBS that says it is on it is only tried: the services go
/// through OBS. One that stopped answering keeps the PC it had, so its
/// silence is said, and never takes one.
pub fn on<'a>(node: &Listed, services: &'a [Service], held: bool) -> Option<&'a Service> {
    let s = vswitcher::says_on(node, services, api::STREAMER)?;
    let obs = vswitcher::says_on(node, services, api::OBS).is_some_and(|o| o.error.is_none());
    (!obs && (held || s.error.is_none())).then_some(s)
}

/// Where it says what arrives.
pub fn url(s: &Service) -> String {
    format!("http://{}{INPUTS}", s.id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Inputs {
    since_ms: u64,
    /// Left out while nobody counts.
    picture: Option<vswitcher::Camera>,
}

/// The read of `node` from what the streamer `s` says arrives.
pub fn read(body: &str, node: &str, s: &Service) -> Result<NodeRead, String> {
    let said: Inputs =
        serde_json::from_str(body).map_err(|e| format!("what arrives is not read: {e}"))?;
    let connections = said.picture.map(|p| {
        let from = p.from.as_str().unwrap_or_default().to_owned();
        let since = said.since_ms.to_string();
        super::ConnRead {
            source: from,
            ..vswitcher::line(PROGRAM.to_owned(), p, None, node, &since)
        }
    });
    Ok(NodeRead {
        run_id: s.run_id.clone().unwrap_or_default(),
        connections: connections.into_iter().collect(),
        ..NodeRead::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::service::ServiceMachine;

    fn listed(name: &str, kind: &str) -> Listed {
        Listed {
            name: name.into(),
            kind: kind.into(),
            url: "http://10.0.0.24:8899/video.json".into(),
        }
    }

    fn service(app: &str, state: &str, error: Option<&str>) -> Service {
        Service {
            id: format!("10.0.0.24:{}", if app == "obs" { 8899 } else { 8785 }),
            app: Some(app.into()),
            state: Some(state.into()),
            error: error.map(Into::into),
            run_id: Some("r1".into()),
            machine: Some(ServiceMachine {
                name: "stream-a".into(),
                addresses: vec![],
            }),
            ..Service::default()
        }
    }

    #[test]
    fn a_stream_pc_is_streamers_while_it_is_on_and_no_obs_there_is() {
        let pc = listed("stream-a", "obs");
        let on_with = |services: &[Service], held| on(&pc, services, held).is_some();
        let s = |state| service("streamer", state, None);
        assert!(on_with(&[s("on")], false));
        assert!(!on_with(&[s("off")], true));
        assert!(!on_with(&[service("vswitcher", "on", None)], false));
        for (obs, streamers) in [
            (service("obs", "off", None), true),
            // Tried beside OBS: the services go through that one.
            (service("obs", "on", None), false),
            // An OBS that does not answer says nothing.
            (service("obs", "on", Some("timed out")), true),
        ] {
            for held in [false, true] {
                assert_eq!(on_with(&[obs.clone(), s("on")], held), streamers, "{obs:?}");
            }
        }
        // Its silence is said of a PC it had; it takes none by it.
        let silent = service("streamer", "on", Some("timed out"));
        assert!(on_with(std::slice::from_ref(&silent), true) && !on_with(&[silent], false));
        let other = listed("strih-a", "obs");
        assert!(on(&other, &[s("on")], false).is_none());
        assert!(on(&listed("stream-a", "cambox"), &[s("on")], false).is_none());
    }

    #[test]
    fn the_strihs_program_has_the_line_it_has_with_obs() {
        let s = service("streamer", "on", None);
        let body = include_str!("../../../../e2e/fixtures/streamer/inputs.json");
        let r = read(body, "stream-a", &s).unwrap();
        assert_eq!(r.run_id, "r1");
        let [l] = &r.connections[..] else {
            panic!("{:?}", r.connections)
        };
        assert_eq!(
            [&l.id, &l.source, &l.sink, &l.sink_input, &l.kind],
            [
                "jxs:stream-a:JXS PGM src",
                "strih-snv",
                "stream-a",
                "JXS PGM src",
                "jxs"
            ]
        );
        assert_eq!(l.frames_received, 90_000);
        assert_eq!((l.frames_lost, l.slices_concealed), (0, 0));
        assert_eq!(l.latency_ms, Some(910.0));
        assert_eq!(l.resend_hold_ms, 893);
        // Its engine started again: the run is the same, the counts are not.
        assert_eq!(l.counters_since, "1798560000000");
        assert_eq!(l.quality_health, "ok");
    }

    #[test]
    fn what_nobody_counts_has_no_line_and_a_loss_not_said_is_no_clean_one() {
        let s = service("streamer", "on", None);
        let at = |body: &str| read(body, "stream-a", &s);
        assert_eq!(at(r#"{"sinceMs": 1}"#).unwrap().connections.len(), 0);
        let r = at(
            r#"{"sinceMs": 1, "picture": {"from": "strih-a", "way": "jpeg-xs",
            "signal": "ok", "received": 5}}"#,
        );
        let l = &r.unwrap().connections[0];
        assert!(l.quality_health.is_null(), "{:?}", l.quality_health);
        for not in ["", "[]", "{}", r#"{"sinceMs": "now"}"#] {
            assert!(at(not).is_err(), "{not}");
        }
    }
}
