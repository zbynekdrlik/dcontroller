//! streamer as the program that makes the broadcast on a stream PC (#434),
//! as vswitcher cuts on a strih. The PC is one node of the video node list,
//! whose URL is a follower of OBS's log. While a service of the box's config
//! says `app: streamer` and `state: on` on that machine and no OBS there
//! gets the strih's program, the node is read from it.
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

/// The streamer that has the PC of `node`. With OBS on beside it, the one
/// the strih's program comes to (`obs_gets`, `gets`: whether the pictures of
/// it grow, `None` while not known); while it comes to neither, the strih
/// may be starting again, and the PC stays whose it was. An OBS that said
/// `on` and answers no more gives no PC away: streamer may only be tried
/// there, and OBS's silence would not be said.
pub fn on<'a>(
    node: &Listed,
    services: &'a [Service],
    held: bool,
    obs_gets: impl FnOnce() -> Option<bool>,
    gets: impl FnOnce(&Service) -> Option<bool>,
) -> Option<&'a Service> {
    let s = vswitcher::says_on(node, services, api::STREAMER)?;
    let obs = vswitcher::says_on(node, services, api::OBS);
    if !held && obs.is_some_and(|o| o.error.is_some()) {
        return None;
    }
    vswitcher::on_there(node, services, api::STREAMER, held, || match obs_gets()? {
        true => Some(true),
        false => gets(s).filter(|grew| *grew).map(|_| false),
    })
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

/// The read of `node` from what its streamer says arrives.
pub fn read(body: &str, node: &str) -> Result<NodeRead, String> {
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
        // Its engine starts again under the same `run_id`, and losses and
        // starts are told apart by the run.
        run_id: said.since_ms.to_string(),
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
        let on_with = |services: &[Service], held| {
            let none = || panic!("no OBS is on");
            on(&pc, services, held, none, |_| none()).is_some()
        };
        let s = |state| service("streamer", state, None);
        assert!(on_with(&[s("on")], false));
        assert!(!on_with(&[s("off")], true));
        assert!(!on_with(&[service("vswitcher", "on", None)], false));
        assert!(on_with(&[service("obs", "off", None), s("on")], false));
        // OBS said it is on and answers no more: it keeps what it had.
        let quiet = service("obs", "on", Some("timed out"));
        assert!(!on_with(&[quiet.clone(), s("on")], false));
        assert!(on_with(&[quiet, s("on")], true));
        // Its silence is said of a PC it had; it takes none by it.
        let silent = service("streamer", "on", Some("timed out"));
        assert!(on_with(std::slice::from_ref(&silent), true) && !on_with(&[silent], false));
        let of = |l: &Listed| on(l, &[s("on")], false, || None, |_| None).is_some();
        assert!(!of(&listed("strih-a", "obs")) && !of(&listed("stream-a", "cambox")));
    }

    #[test]
    fn with_both_on_the_stream_pc_is_the_ones_the_strihs_program_comes_to() {
        let both = [service("obs", "on", None), service("streamer", "on", None)];
        for held in [false, true] {
            let at = |obs: Option<bool>, own: Option<bool>| {
                on(&listed("stream-a", "obs"), &both, held, || obs, |_| own).is_some()
            };
            // Tried beside an OBS that works.
            assert!(!at(Some(true), Some(true)));
            // OBS crashed, and says `on` on.
            assert!(at(Some(false), Some(true)));
            // The strih starts again: its program comes to neither.
            assert_eq!(at(Some(false), Some(false)), held);
            assert_eq!(at(Some(false), None), held);
            assert_eq!(at(None, Some(true)), held);
        }
    }

    #[test]
    fn the_strihs_program_has_the_line_it_has_with_obs() {
        let body = include_str!("../../../../e2e/fixtures/streamer/inputs.json");
        let r = read(body, "stream-a").unwrap();
        assert_eq!(r.run_id, "1798555034394");
        let [l] = &r.connections[..] else {
            panic!("{:?}", r.connections)
        };
        assert_eq!(
            [&l.id, &l.source, &l.sink, &l.sink_input, &l.kind],
            [
                "jxs:stream-a:JXS PGM src",
                "strih-sim",
                "stream-a",
                "JXS PGM src",
                "jxs"
            ]
        );
        assert_eq!(l.frames_received, 7849);
        assert_eq!((l.frames_lost, l.slices_concealed), (346, 0));
        assert_eq!(l.latency_ms, Some(910.0));
        assert_eq!(l.resend_hold_ms, 893);
        assert_eq!(l.counters_since, "1798555034394");
        assert_eq!(l.quality_health, "ok");
    }

    #[test]
    fn what_nobody_counts_has_no_line_and_a_loss_not_said_is_no_clean_one() {
        let at = |body: &str| read(body, "stream-a");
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
