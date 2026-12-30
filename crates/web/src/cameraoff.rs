//! A camera switched off while no event is near (#454, owner 30.12.2026:
//! "stale mapa v takomto stave je jeden velky necitatelny bordel"): after a
//! service the crew switches the cameras off, and each one's capture calls
//! that a black picture and `bad`. While nothing is due that is how a hall
//! at rest looks: the camera says "camera off" in grey, and nothing of it is
//! in the head's list. During an event, or on a day of one, it stays red.
//! So it is with the desk: dsg's bridge at Poprad has no sound card to run
//! on while LV1 is off, and calls that `bad` too (#456).
//! Pure, so it is tested on the host.

use mcontrol_api::service::Service;
use mcontrol_api::{VideoNode, VideoReport};

use crate::map::{self, Graph, State};

/// The camera's word.
pub const OFF: &str = "camera off";
/// The word of a PC whose sound card is the desk.
pub const DESK_OFF: &str = "desk off";

/// `g` with each camera of `v` that gives a black picture at rest, and each
/// bridge to a desk that is off, unless an event is `due`.
pub fn at_rest(g: &mut Graph, v: &VideoReport, services: &[Service], due: bool) {
    if due {
        return;
    }
    for s in services.iter().filter(|s| no_desk(s)) {
        rests(g, s, DESK_OFF);
    }
    // One whose box does not answer says nothing of now (#345).
    let now = |n: &&VideoNode| n.error.is_none() && n.black == Some(true);
    for camera in v.nodes.iter().filter(now) {
        if let Some(i) = map::video_node_of(g, &camera.name) {
            g.nodes[i].capture = Some((OFF.to_owned(), State::Unknown));
        }
        for s in services.iter().filter(|s| only_black(s, camera)) {
            rests(g, s, OFF);
        }
    }
}

fn rests(g: &mut Graph, s: &Service, word: &'static str) {
    if let Some(i) = map::service_node_of(g, &s.id) {
        g.nodes[i].health = Some(State::Unknown);
        g.nodes[i].rests = Some(word);
        g.nodes[i].lines[1] = word.to_owned();
    }
}

/// `s` is a bridge between Dante and a desk, and has no other trouble than
/// that the desk's driver gives no clock: one that is missing or cannot be
/// opened is a fault of the PC.
fn no_desk(s: &Service) -> bool {
    let driver = |p: &String| p.contains("ASIO driver") && p.contains("gives no clock");
    s.app.as_deref() == Some("dasio")
        && s.error.is_none()
        && !s.problems.is_empty()
        && s.problems.iter().all(driver)
}

/// `s` is the capture on `camera`'s box and has no other trouble than the
/// black picture. Its words are its own: ones that change are a trouble
/// again, never the other way round.
fn only_black(s: &Service, camera: &VideoNode) -> bool {
    s.app.as_deref() == Some("vcapture")
        && s.error.is_none()
        && camera
            .host
            .as_ref()
            .is_some_and(|h| s.host.eq_ignore_ascii_case(h))
        && !s.problems.is_empty()
        && s.problems.iter().all(|p| p.contains("picture is black"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::{Devices, VideoCapture, VideoConn};

    fn camera(name: &str, host: &str, black: Option<bool>) -> VideoNode {
        VideoNode {
            name: name.into(),
            kind: "cambox".into(),
            host: Some(host.into()),
            black,
            capture: Some(VideoCapture {
                lost_5m: 166,
                covered_s: [300, 3580, 10730, 21449],
                ..VideoCapture::default()
            }),
            ..VideoNode::default()
        }
    }

    fn capture(host: &str, health: &str, problems: &[&str]) -> Service {
        Service {
            id: format!("{host}:8896"),
            host: host.into(),
            app: Some("vcapture".into()),
            health: Some(health.into()),
            problems: problems.iter().map(|p| (*p).to_owned()).collect(),
            age_s: Some(1),
            ..Service::default()
        }
    }

    const BLACK: &str = "the picture is black (luma p99 0)";

    /// Poprad, 30.12.2026, 20:06 CET, half an hour after the service: cam1 and
    /// cam4 off, cam7 on.
    fn poprad(due: bool, cam4: &[&str]) -> Graph {
        let v = VideoReport {
            nodes: vec![
                camera("cam1", "10.0.0.61", Some(true)),
                camera("cam4", "10.0.0.64", Some(true)),
                camera("cam7", "10.0.0.67", Some(false)),
            ],
            connections: ["cam1", "cam4", "cam7"]
                .map(|c| VideoConn {
                    id: format!("jxs:{c}->strih"),
                    node: "strih".into(),
                    source: c.into(),
                    sink: "strih".into(),
                    kind: "jxs".into(),
                    direction: "in".into(),
                    ..VideoConn::default()
                })
                .to_vec(),
            ..VideoReport::default()
        };
        let services = [
            capture("10.0.0.61", "bad", &[BLACK]),
            capture("10.0.0.64", "bad", cam4),
            capture("10.0.0.67", "ok", &[]),
        ];
        let mut g = Graph::default();
        map::with_video(&mut g, &v, map::Span::M5);
        crate::services::with_services(&mut g, &services, &Devices::default(), Some(&v));
        at_rest(&mut g, &v, &services, due);
        g
    }

    /// What the head lists in red, by place.
    fn red(g: &Graph) -> Vec<(String, String)> {
        map::problems::problems(g)
            .into_iter()
            .filter(|p| p.state == State::Bad)
            .map(|p| (p.name, p.words))
            .collect()
    }

    #[test]
    fn after_the_service_a_camera_that_is_off_is_grey_and_says_so() {
        let g = poprad(false, &[BLACK]);
        let names: Vec<String> = red(&g).into_iter().map(|p| p.0).collect();
        // The one that is on and loses pictures is still said.
        assert_eq!(names, ["cam7"], "{:?}", red(&g));
        let cam1 = &g.nodes[map::video_node_of(&g, "cam1").unwrap()];
        assert_eq!(cam1.capture, Some((OFF.to_owned(), State::Unknown)));
        let its = &g.nodes[map::service_node_of(&g, "10.0.0.61:8896").unwrap()];
        assert_eq!(its.health, Some(State::Unknown));
        assert_eq!(its.lines[1], OFF);
    }

    #[test]
    fn a_bridge_whose_desk_is_off_is_at_rest_until_an_event_is_near() {
        // dsg, 30.12.2026, 21:06 CET, in its own words.
        const DRIVER: &str = "the ASIO driver Waves SoundGrid ASIO does not run: the driver \
            gives no clock (no callback since it opened)";
        let bridge = |problems: &[&str]| Service {
            id: "10.0.0.50:8795".into(),
            app: Some("dasio".into()),
            ..capture("10.0.0.50", "bad", problems)
        };
        let word = |s: Service, due: bool| {
            let mut g = Graph::default();
            let all = [s];
            crate::services::with_services(&mut g, &all, &Devices::default(), None);
            at_rest(&mut g, &VideoReport::default(), &all, due);
            let i = map::service_node_of(&g, "10.0.0.50:8795").unwrap();
            let (said, _) = map::machines::rows::row_word(&g, i);
            (g.nodes[i].health, said == DESK_OFF)
        };
        assert_eq!(word(bridge(&[DRIVER]), false), (Some(State::Unknown), true));
        assert_eq!(word(bridge(&[DRIVER]), true), (Some(State::Bad), false));
        let missing = "the ASIO driver Waves SoundGrid ASIO does not run: it is not installed";
        assert_eq!(word(bridge(&[missing]), false), (Some(State::Bad), false));
        let more = bridge(&[DRIVER, "the input 1 is cut"]);
        assert_eq!(word(more, false), (Some(State::Bad), false));
    }

    #[test]
    fn a_box_that_does_not_answer_is_not_called_a_camera_that_is_off() {
        let mut v = VideoReport {
            nodes: vec![camera("cam1", "10.0.0.61", Some(true))],
            ..VideoReport::default()
        };
        let word = |v: &VideoReport| {
            let mut g = Graph::default();
            g.nodes.push(map::Node::new(
                "cam1",
                map::NodeKind::Video,
                [String::new(), String::new()],
            ));
            at_rest(&mut g, v, &[], false);
            g.nodes[0].capture.take()
        };
        assert!(word(&v).is_some());
        v.nodes[0].error = Some("no route to host".into());
        assert_eq!(word(&v), None);
    }

    #[test]
    fn during_an_event_it_is_red_and_another_trouble_of_it_always_is() {
        let due = red(&poprad(true, &[BLACK]));
        assert_eq!(due.len(), 5, "{due:?}");
        let g = poprad(false, &[BLACK, "the encoder restarts again and again"]);
        assert!(
            red(&g)
                .iter()
                .any(|p| p.0.contains("10.0.0.64") || p.1.contains("black")),
            "{:?}",
            red(&g)
        );
    }
}
