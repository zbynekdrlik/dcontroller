//! "no place set" in sub-columns by its own lines (#213, main session's
//! live read of v0.1.145, 8.12.2026).

#[cfg(test)]
mod tests {
    use super::super::testkit::{dev, rig};
    use super::super::*;
    use dcontroller_api::service::Service;
    use dcontroller_api::{Devices, VideoConn, VideoNode, VideoReport};

    fn at(g: &Graph, name: &str) -> usize {
        g.nodes
            .iter()
            .position(|n| n.name == name)
            .unwrap_or_else(|| panic!("no box {name}"))
    }

    fn x(g: &Graph, p: &Placed, name: &str) -> f64 {
        p.nodes[at(g, name)].x
    }

    /// Where a line's path starts and ends on the x axis.
    fn ends(d: &str) -> (f64, f64) {
        let nums: Vec<f64> = d
            .split(|c: char| c.is_ascii_alphabetic() || c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap())
            .collect();
        (nums[0], nums[nums.len() - 2])
    }

    /// No line between two boxes of "no place set" starts and ends at the
    /// same x (a curl off a column's edge back into it), and no two boxes
    /// overlap.
    fn runs_left_to_right(g: &Graph, p: &Placed) {
        let none = p.titles.iter().position(|t| t.1 == NO_PLACE);
        for (e, geo) in g.edges.iter().zip(&p.edges) {
            if e.from == e.to
                || matches!(e.sel, Sel::Bridge { .. })
                || Some(p.cols[e.from]) != none
                || Some(p.cols[e.to]) != none
            {
                continue;
            }
            let (a, z) = ends(&geo.d);
            assert!(
                (a - z).abs() > 1.0,
                "{} → {} curls: {}",
                g.nodes[e.from].name,
                g.nodes[e.to].name,
                geo.d
            );
        }
        for (i, a) in p.nodes.iter().enumerate() {
            for (k, b) in p.nodes.iter().enumerate().skip(i + 1) {
                assert!(
                    !a.hits(b),
                    "{} and {} overlap",
                    g.nodes[i].name,
                    g.nodes[k].name
                );
            }
        }
    }

    /// Every box inside its place's area.
    fn inside_areas(g: &Graph, p: &Placed) {
        for (i, r) in p.nodes.iter().enumerate() {
            let a = p.areas[p.cols[i]];
            assert!(
                r.x >= a.x && r.x + r.w <= a.x + a.w && r.y >= a.y && r.y + r.h <= a.y + a.h,
                "{} inside its place",
                g.nodes[i].name
            );
        }
    }

    fn video(nodes: &[&str], conns: &[(&str, &str)]) -> VideoReport {
        VideoReport {
            nodes: nodes
                .iter()
                .map(|n| VideoNode {
                    name: (*n).into(),
                    kind: "obs".into(),
                    ..VideoNode::default()
                })
                .collect(),
            connections: conns
                .iter()
                .enumerate()
                .map(|(k, (from, to))| VideoConn {
                    id: format!("v{k}"),
                    node: (*to).into(),
                    source: (*from).into(),
                    sink: (*to).into(),
                    kind: "jxs".into(),
                    direction: "in".into(),
                    latency_ms: Some(40.0),
                    ..VideoConn::default()
                })
                .collect(),
            ..VideoReport::default()
        }
    }

    #[test]
    fn the_video_view_runs_left_to_right_inside_no_place_set() {
        // A place only an Audio box has: the Video view stands all its
        // boxes in "no place set".
        let mut g = rig();
        g.places = vec![("player".into(), "FOH".into())];
        let v = only(&g, Layer::Video);
        let p = layout(&v);
        assert_eq!(
            p.titles.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(),
            [NO_PLACE]
        );
        // The cameras, then what they feed.
        assert!(x(&v, &p, "cam1") < x(&v, &p, "strih"));
        assert_eq!(x(&v, &p, "cam1"), x(&v, &p, "cam2"));
        // The vdisplay stands alone here; its leg's own box right of it.
        assert!(x(&v, &p, "10.0.7.21:9000") < x(&v, &p, "screen-1"));
        runs_left_to_right(&v, &p);
        inside_areas(&v, &p);
    }

    #[test]
    fn a_chain_stands_one_sub_column_per_step() {
        // cameras and an unnamed input → strih → stream (SNV's Video view).
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        let mut v = video(
            &["cam", "strih", "stream"],
            &[("cam", "strih"), ("strih", "stream")],
        );
        v.connections.push(VideoConn {
            id: "cg".into(),
            node: "strih".into(),
            sink: "strih".into(),
            sink_input: "CG".into(),
            kind: "ndi".into(),
            direction: "in".into(),
            ..VideoConn::default()
        });
        with_video(&mut g, &v, Span::H1);
        let p = layout(&g);
        let (cam, cg, strih, stream) = (
            x(&g, &p, "cam"),
            x(&g, &p, "CG"),
            x(&g, &p, "strih"),
            x(&g, &p, "stream"),
        );
        assert_eq!(cam, cg);
        assert!(cam < strih && strih < stream);
        assert_eq!(strih - cam, stream - strih, "one step each");
        runs_left_to_right(&g, &p);
        // The one area of "no place set" holds every sub-column.
        assert_eq!(p.areas.len(), 1);
        inside_areas(&g, &p);
        // The same rig lays out the same way every time.
        assert_eq!(layout(&g), p);
    }

    #[test]
    fn the_hubs_legs_stand_right_of_it() {
        let mut g = rig();
        g.places = vec![("player".into(), "FOH".into())];
        let v = only(&g, Layer::Intercom);
        let p = layout(&v);
        let hub = x(&v, &p, "10.9.9.9:8790");
        // Its legs' ends: a Dante device, a camera, its own box for a phone.
        for end in ["desk", "cam1", "phone-ana"] {
            assert!(hub < x(&v, &p, end), "{end} right of the hub");
            assert_eq!(x(&v, &p, end), x(&v, &p, "desk"), "{end}");
        }
        // The vdisplay still stands under its PC.
        let (desk, vd) = (p.nodes[at(&v, "desk")], p.nodes[at(&v, "10.0.7.21:9000")]);
        assert_eq!(vd.x, desk.x);
        assert!(vd.y > desk.y);
        runs_left_to_right(&v, &p);
        inside_areas(&v, &p);
    }

    #[test]
    fn a_hub_under_the_pc_its_own_leg_ends_at_stands_left_of_it() {
        // The hub runs on the desk's PC and has a leg to the desk: under
        // the desk that leg would curl back into its own stack.
        let mut desk = dev("desk", 2, &[]);
        desk.address = "10.0.7.21:4440".into();
        let d = Devices {
            devices: vec![desk, dev("player", 2, &[])],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::H1);
        g.places = vec![("player".into(), "FOH".into())];
        let hub = Service {
            id: "10.0.7.21:8790".into(),
            host: "10.0.7.21".into(),
            app: Some("intercom-hub".into()),
            health: Some("ok".into()),
            status: serde_json::json!({"app": "intercom-hub", "health": "ok", "links": [
                {"id": "desk", "to": "desk", "kind": "dante", "direction": "both", "health": "ok"},
                {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"}
            ]}),
            age_s: Some(1),
            ..Service::default()
        };
        crate::services::with_services(&mut g, &[hub], &d);
        let v = only(&g, Layer::Intercom);
        assert_eq!(v.nodes[at(&v, "10.0.7.21:8790")].of, Some(at(&v, "desk")));
        let p = layout(&v);
        let hub = x(&v, &p, "10.0.7.21:8790");
        assert!(hub < x(&v, &p, "desk"));
        assert!(hub < x(&v, &p, "phone-ana"));
        runs_left_to_right(&v, &p);
        // Dragging it still moves its PC (#213: the box it hangs from).
        assert!(
            svg(&v, &p, None)
                .contains(r#"data-service="10.0.7.21:8790" data-place="" data-drag="desk""#)
        );
    }

    #[test]
    fn a_loop_is_broken_by_name_the_same_every_time() {
        let pair = |devices: Vec<dcontroller_api::Device>| {
            let mut g = build(
                &Devices {
                    devices,
                    ..Devices::default()
                },
                None,
                Span::H1,
            );
            g.places = vec![("elsewhere".into(), "Attic".into())];
            g
        };
        let a = pair(vec![
            dev("alpha", 2, &[Some("beta")]),
            dev("beta", 2, &[Some("alpha")]),
        ]);
        let b = pair(vec![
            dev("beta", 2, &[Some("alpha")]),
            dev("alpha", 2, &[Some("beta")]),
        ]);
        for g in [&a, &b] {
            let p = layout(g);
            assert!(x(g, &p, "alpha") < x(g, &p, "beta"));
            runs_left_to_right(g, &p);
        }
    }

    #[test]
    fn a_source_in_a_real_place_counts_for_nothing() {
        // rack (in Stage) feeds desk and amp; src (no place) feeds desk.
        let d = Devices {
            devices: vec![
                dev("rack", 2, &[]),
                dev("src", 2, &[]),
                dev("desk", 2, &[Some("rack"), Some("src")]),
                dev("amp", 0, &[Some("rack")]),
            ],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::H1);
        g.places = vec![("rack".into(), "Stage".into())];
        let p = layout(&g);
        assert!(x(&g, &p, "src") < x(&g, &p, "desk"));
        assert_eq!(x(&g, &p, "amp"), x(&g, &p, "src"), "fed only from Stage");
        runs_left_to_right(&g, &p);
        inside_areas(&g, &p);
    }

    #[test]
    fn a_real_place_keeps_one_column_in_the_owners_order() {
        let mut g = Graph::default();
        with_video(
            &mut g,
            &video(
                &["cam", "strih", "stream"],
                &[("cam", "strih"), ("strih", "stream")],
            ),
            Span::H1,
        );
        // The owner put strih before cam in FOH: one column, his order.
        g.places = vec![("strih".into(), "FOH".into()), ("cam".into(), "FOH".into())];
        let p = layout(&g);
        let (cam, strih) = (p.nodes[at(&g, "cam")], p.nodes[at(&g, "strih")]);
        assert_eq!(cam.x, strih.x);
        assert!(strih.y < cam.y);
        assert!(x(&g, &p, "stream") > strih.x);
        inside_areas(&g, &p);
    }
}
