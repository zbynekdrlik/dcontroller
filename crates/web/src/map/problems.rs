//! What is wrong in one view, in words (#345, owner 24.12.2026: "ked by
//! som aj chcel vediet ze co tak je to odrezane"): each box and each line
//! in trouble once, whole, the worst first. The strip lists them, the view
//! buttons count them. Pure.

use super::machines::{about, app_name, rows};
use super::views::own_state;
use dcontroller_api::service::MACHINE_APP;

use super::{Graph, NodeKind, Sel, State, boxes, machine_of, node_sel};

/// One thing in trouble: what it is, what is wrong with it, and where a
/// click on it leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub state: State,
    pub name: String,
    pub words: String,
    pub hash: String,
}

/// `g`'s (one view's) troubles, the worst first, then the lines before the
/// boxes, in the graph's order. A leg drawn as no line is said by its end's
/// row.
pub fn problems(g: &Graph) -> Vec<Problem> {
    let lines = g
        .edges
        .iter()
        .filter(|e| e.state >= State::Warn && !rows::hidden_leg(g, e))
        .map(|e| Problem {
            state: e.state,
            name: format!("{} → {}", end(g, e.from), end(g, e.to)),
            words: e
                .words
                .as_deref()
                .or_else(|| e.wrong())
                .unwrap_or_else(|| word(e.state))
                .to_owned(),
            hash: e.sel.hash(),
        });
    // A lone service's leg to a box of its own is its line's.
    let lined = |i: usize| {
        g.nodes[i].kind == NodeKind::Leg
            && g.edges
                .iter()
                .any(|e| e.to == i && e.state >= State::Warn && !rows::hidden_leg(g, e))
    };
    let boxed = (0..g.nodes.len()).filter(|&i| !lined(i)).filter_map(|i| {
        let said = said(g, i);
        let state = said.iter().map(|s| s.0).max()?;
        let words: Vec<&str> = said.iter().map(|s| s.1.as_str()).collect();
        Some(Problem {
            state,
            name: name(g, i),
            words: words.join(" · "),
            hash: node_sel(g, i).as_ref().map_or_else(String::new, Sel::hash),
        })
    });
    let mut all: Vec<Problem> = lines.chain(boxed).collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.state));
    all
}

/// What box `i` says is wrong with it ([`words_of`]), or its state's word
/// when it is in a trouble's colour and says no more: whatever is coloured
/// is listed.
fn said(g: &Graph, i: usize) -> Vec<(State, String)> {
    let n = &g.nodes[i];
    let said = words_of(g, i);
    if !said.is_empty() || !n.ready.is_empty() || n.kind == NodeKind::Machine {
        return said;
    }
    // A service in its parts' trouble only: those say it.
    let state = if n.service().is_some() {
        own_state(g, i, true).0
    } else {
        rows::shown_state(g, i)
    };
    if state >= State::Warn {
        vec![(state, word(state).to_owned())]
    } else {
        said
    }
}

/// What box `i` says is wrong with it, as it is drawn: a row's lines (its
/// service's lines about its legs are those legs' own), a machine's notes,
/// a box's lines. What the event set says of it is the event tile's (#294).
fn words_of(g: &Graph, i: usize) -> Vec<(State, String)> {
    let n = &g.nodes[i];
    let event = |words: &str| n.ready.iter().any(|r| r.says == words);
    let bad = |s: &(State, String)| s.0 >= State::Warn && !event(&s.1);
    if n.kind == NodeKind::Machine {
        return rows::notes(g, i)
            .iter()
            .map(|x| (x.state, format!("{} {}: {}", x.title, x.word, x.why)))
            .filter(bad)
            .collect();
    }
    let Some(m) = machine_of(g, i).or_else(|| rows::framed(g, i)) else {
        return boxes::troubles(g, i).into_iter().filter(bad).collect();
    };
    if n.unreachable {
        return vec![(State::Bad, "not answering".to_owned())];
    }
    // A PC's word on one of its services: with that service's name, which
    // its row carries as its own.
    let whole = |t: String| match about(n) {
        Some((app, what)) if what == t => format!("{app}: {what}"),
        _ => t,
    };
    rows::entries(g, m)
        .into_iter()
        .filter(|e| e.node == i)
        .flat_map(|e| e.under)
        .map(|u| (u.state, u.text))
        .filter(|u| bad(u) && !(n.service().is_some() && n.leg_lines.contains(u)))
        .map(|(state, t)| (state, whole(t)))
        .collect()
}

/// A box as the list names it: a PC's service with its PC, every other box
/// by its own name.
fn name(g: &Graph, i: usize) -> String {
    let n = &g.nodes[i];
    match machine_of(g, i).or_else(|| rows::framed(g, i)) {
        Some(m) if n.service().is_some() => {
            // What a PC says of itself needs no app.
            if n.app.as_deref() == Some(MACHINE_APP) {
                return g.nodes[m].name.clone();
            }
            let app = n
                .program
                .as_ref()
                .map_or_else(|| app_name(n), |p| p.app.clone());
            format!("{} {app}", g.nodes[m].name)
        }
        _ => boxes::name_of(n).to_owned(),
    }
}

/// A line's end as the list names it: a video node by its own name (its
/// PC's), every other box as [`name`].
fn end(g: &Graph, i: usize) -> String {
    match g.nodes[i].kind {
        NodeKind::Video => g.nodes[i].name.clone(),
        _ => name(g, i),
    }
}

/// A line's state when nothing says more.
fn word(state: State) -> &'static str {
    if state == State::Bad {
        "fault"
    } else {
        "warning"
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{machine_rig, need, rig, wrong};
    use super::super::{Layer, node_of, only, service_node_of};
    use super::*;

    fn said(name: &str, words: &str, state: State) -> (String, String, State) {
        (name.to_owned(), words.to_owned(), state)
    }

    #[test]
    fn a_problem_is_named_as_it_is_drawn_the_worst_first() {
        let mut g = machine_rig();
        let desk = node_of(&g, "desk").unwrap();
        g.nodes[desk].badge = Some(("clock unlocked".into(), false));
        let vdisplay = service_node_of(&g, "10.0.7.21:9000").unwrap();
        g.nodes[vdisplay].unreachable = true;
        let k = g
            .edges
            .iter()
            .position(|e| matches!(&e.sel, Sel::Video { id } if id == "v1"))
            .unwrap();
        g.edges[k].state = State::Warn;
        // A Dante device by its name, a PC's service with its PC, a line by
        // its two ends; each in its own view only.
        assert_eq!(
            wrong(&only(&g, Layer::Audio)),
            [said("desk", "clock unlocked", State::Bad)]
        );
        assert_eq!(
            wrong(&only(&g, Layer::Video)),
            [
                said("strih vdisplay", "not answering", State::Bad),
                said("cam1 → strih", "warning", State::Warn),
            ]
        );
        // Each leads to its box or its line.
        let v = problems(&only(&g, Layer::Video));
        assert_eq!(v[0].hash, "#map/service/10.0.7.21%3A9000");
        assert_eq!(v[1].hash, "#map/video/v1");
    }

    #[test]
    fn a_pcs_own_word_names_the_pc_and_a_lone_service_its_app() {
        let mut g = machine_rig();
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        for e in g.edges.iter_mut().filter(|e| e.leg.is_some()) {
            e.state = State::Ok;
        }
        rows::settle(&mut g);
        g.nodes[hub].app = Some(MACHINE_APP.into());
        g.nodes[hub].health = Some(State::Warn);
        g.nodes[hub].lines[1] = "the disk is 98 % full".into();
        assert_eq!(
            wrong(&g),
            [said("strih", "the disk is 98 % full", State::Warn)]
        );
        // Alone, a service by its app; one that has never answered has
        // none, so by its address.
        let mut g = rig();
        g.edges.clear();
        let vdisplay = service_node_of(&g, "10.0.7.21:9000").unwrap();
        g.nodes[vdisplay].unreachable = true;
        assert_eq!(wrong(&g), [said("vdisplay", "not answering", State::Bad)]);
        g.nodes[vdisplay].app = None;
        assert_eq!(
            wrong(&g),
            [said("10.0.7.21:9000", "not answering", State::Bad)]
        );
    }

    #[test]
    fn a_pc_off_the_network_is_grey_and_no_trouble() {
        // SNV 24.12.2026 (#345): the besiedka's mediabox was switched off
        // and stood in the list four times, in red.
        let mut g = machine_rig();
        let vdisplay = service_node_of(&g, "10.0.7.21:9000").unwrap();
        g.nodes[vdisplay].gone = true;
        let v = only(&g, Layer::Video);
        assert!(wrong(&v).is_empty(), "{:?}", wrong(&v));
        let s = super::super::svg(&v, &super::super::layout(&v), None);
        assert!(super::super::testkit::says(&s, "offline"), "{s}");
        assert!(!s.contains("node machine bad"), "{s}");
        // Needed by the event: the event set says so, the box is red.
        g.nodes[vdisplay].ready = vec![need("off", "screen: off")];
        let v = only(&g, Layer::Video);
        let s = super::super::svg(&v, &super::super::layout(&v), None);
        assert!(s.contains("node machine bad"), "{s}");
    }

    #[test]
    fn what_the_event_tile_says_is_not_said_again() {
        let mut g = rig();
        g.edges.clear();
        let desk = node_of(&g, "desk").unwrap();
        g.nodes[desk].ready = vec![need("off", "mixer: off")];
        assert!(wrong(&g).is_empty());
        g.nodes[desk].badge = Some(("clock unlocked".into(), false));
        assert_eq!(wrong(&g), [said("desk", "clock unlocked", State::Bad)]);
    }
}
