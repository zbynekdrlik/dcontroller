//! A rig service that is the same program as a video node (#259, one row
//! per app and machine): an OBS box is a video node of the node list
//! (`video.json`, kind `obs`) and, since its plugin speaks the contract, a
//! rig service (`/api/status`, app `obs`). The grouping
//! ([`crate::machines::parts_of`], the server's and the page's) and the
//! Map draw the two as one, the node's box.

use super::Service;
use crate::{VideoNode, VideoReport};

/// The video nodes that are a rig service's program too, by name, each with
/// that service; a service is one node's at most. They are one program when
/// the service's app is the node's kind (the case aside) and it runs on the
/// node's host (its own host, or an address it says its machine has): the
/// one served at the node's own port, else the only one while that host has
/// no other node of the kind. Two programs of one app on one machine that
/// nothing tells apart stay two rows beside the node.
pub fn programs<'a>(
    video: Option<&'a VideoReport>,
    services: &'a [Service],
) -> Vec<(&'a str, &'a Service)> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let nodes: &[VideoNode] = video.map_or(&[], |v| &v.nodes);
    let mut out: Vec<(&str, &Service)> = Vec::new();
    for n in nodes {
        let Some(host) = n.host.as_deref() else {
            continue;
        };
        let mut of = services.iter().filter(|s| {
            s.app.as_deref().is_some_and(|a| same(a, &n.kind))
                && (same(&s.host, host)
                    || s.machine
                        .as_ref()
                        .is_some_and(|m| m.addresses.iter().any(|a| same(a, host))))
                && !out.iter().any(|(_, x)| x.id == s.id)
        });
        let port = |s: &&Service| {
            let p = s.id.rsplit_once(':').and_then(|(_, p)| p.parse().ok());
            p.is_some() && p == n.port
        };
        let lone = || {
            nodes
                .iter()
                .filter(|o| {
                    same(&o.kind, &n.kind) && o.host.as_deref().is_some_and(|h| same(h, host))
                })
                .count()
                == 1
        };
        let found = of.clone().find(port).or_else(|| {
            let first = of.next()?;
            (of.next().is_none() && lone()).then_some(first)
        });
        out.extend(found.map(|s| (n.name.as_str(), s)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::ServiceMachine;
    use super::*;

    fn node(name: &str, kind: &str, host: &str, port: Option<u16>) -> VideoNode {
        VideoNode {
            name: name.into(),
            kind: kind.into(),
            host: Some(host.into()),
            port,
            ..VideoNode::default()
        }
    }

    fn service(id: &str, app: &str, addresses: &[&str]) -> Service {
        Service {
            id: id.into(),
            host: id.rsplit_once(':').unwrap().0.into(),
            app: Some(app.into()),
            machine: (!addresses.is_empty()).then(|| ServiceMachine {
                name: "pc".into(),
                addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
            }),
            ..Service::default()
        }
    }

    fn pairs(nodes: Vec<VideoNode>, services: &[Service]) -> Vec<(String, String)> {
        let v = VideoReport {
            nodes,
            ..VideoReport::default()
        };
        programs(Some(&v), services)
            .into_iter()
            .map(|(n, s)| (n.to_owned(), s.id.clone()))
            .collect()
    }

    fn pair(node: &str, id: &str) -> (String, String) {
        (node.into(), id.into())
    }

    #[test]
    fn a_node_and_the_service_of_its_kind_on_its_host_are_one_program() {
        let strih = || node("strih", "obs", "10.0.0.2", Some(8899));
        let obs = service("10.0.0.2:8899", "OBS", &[]);
        assert_eq!(
            pairs(vec![strih()], std::slice::from_ref(&obs)),
            [pair("strih", "10.0.0.2:8899")]
        );
        // Served at another port, or at another address the service says
        // its machine has: still the one OBS of that PC.
        for id in ["10.0.0.2:80", "10.7.0.2:8899"] {
            let s = service(id, "obs", &["10.0.0.2", "10.7.0.2"]);
            assert_eq!(pairs(vec![strih()], &[s]), [pair("strih", id)]);
        }
        // Another app there, the app on another PC, a node whose host no
        // list says, no video read: none.
        for s in [
            service("10.0.0.2:8899", "strih-tally", &[]),
            service("10.0.0.3:8899", "obs", &[]),
            service("10.0.0.3:8899", "obs", &["10.0.0.3"]),
        ] {
            assert_eq!(pairs(vec![strih()], &[s]), []);
        }
        let mut nowhere = strih();
        nowhere.host = None;
        assert_eq!(pairs(vec![nowhere], std::slice::from_ref(&obs)), []);
        assert_eq!(programs(None, &[obs]), []);
        // A camera's service names another app than the node's kind.
        let cam = node("cam2", "cambox", "10.0.0.62", Some(8896));
        assert_eq!(
            pairs(vec![cam], &[service("10.0.0.62:8896", "vcapture", &[])]),
            []
        );
    }

    #[test]
    fn two_of_one_app_on_one_pc_are_told_apart_by_their_port_or_stay_two() {
        let two = |a, b| {
            vec![
                node("left", "obs", "10.0.0.2", a),
                node("right", "obs", "10.0.0.2", b),
            ]
        };
        let s = [
            service("10.0.0.2:8898", "obs", &[]),
            service("10.0.0.2:8899", "obs", &[]),
        ];
        assert_eq!(
            pairs(two(Some(8899), Some(8898)), &s),
            [
                pair("left", "10.0.0.2:8899"),
                pair("right", "10.0.0.2:8898")
            ]
        );
        // One node, the services at the PC's two addresses on one port:
        // the first is the node's, the other keeps its row.
        let twice = [
            service("10.7.0.2:8899", "obs", &["10.0.0.2"]),
            service("10.0.0.2:8899", "obs", &[]),
        ];
        let one = || vec![node("left", "obs", "10.0.0.2", Some(8899))];
        assert_eq!(pairs(one(), &twice), [pair("left", "10.7.0.2:8899")]);
        // Nothing says which is which: none is merged.
        assert_eq!(pairs(two(None, None), &s), []);
        assert_eq!(pairs(two(None, None), &s[..1]), []);
        let other = [
            service("10.0.0.2:1", "obs", &[]),
            service("10.0.0.2:2", "obs", &[]),
        ];
        assert_eq!(pairs(one(), &other), []);
    }
}
