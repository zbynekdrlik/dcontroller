//! A camera switched off while no event is near (#454, owner 30.12.2026:
//! "stale mapa v takomto stave je jeden velky necitatelny bordel"): after a
//! service the crew switches the cameras off, and each one's capture calls
//! that a black picture and `bad`. While nothing is due that is how a hall
//! at rest looks: the camera says "camera off" in grey, and nothing of it is
//! in the head's list. During an event, or on a day of one, it stays red.
//! Pure, so it is tested on the host.

use mcontrol_api::VideoReport;
use mcontrol_api::service::Service;

use crate::map::Graph;

/// The camera's word.
pub const OFF: &str = "camera off";

/// `g` with each camera of `v` that gives a black picture at rest, unless an
/// event is `due`.
pub fn at_rest(_g: &mut Graph, _v: &VideoReport, _services: &[Service], _due: bool) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{self, State};
    use mcontrol_api::{Devices, VideoCapture, VideoConn, VideoNode};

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

    /// Poprad, 30.12.2026, 20:06 CET, half an hour after the service: cam1 and
    /// cam4 off, cam7 on.
    fn poprad(due: bool, cam4: &[&str]) -> Graph {
        const BLACK: &str = "the picture is black (luma p99 0)";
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
        const BLACK: &str = "the picture is black (luma p99 0)";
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
    fn during_an_event_it_is_red_and_another_trouble_of_it_always_is() {
        const BLACK: &str = "the picture is black (luma p99 0)";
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
