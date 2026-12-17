//! A machine's frame row by row (#280, mockup v1, owner 17.12.2026): its
//! services and video nodes first, each with its parts under it (its Dante
//! device, the boxes of its legs that are its own: a sound card, a
//! screen), what is wrong said in words under a row, the legs to other
//! boxes that are fine said as one line, then the machine's own notes (a
//! Dante firewall that is off). Pure: the layout sizes the frame from
//! [`entries`] and [`notes`], the drawing writes them.

use super::super::views::{is_intercom, machine_of, node_state, rows_of};
use super::super::{Graph, NodeKind, State};

/// A row's name line, a part's (under its service) and a line of words
/// under either, in px.
pub const ROW_H: f64 = 22.0;
pub const SUB_H: f64 = 20.0;
pub const UNDER_H: f64 = 15.0;

/// A line of words under a row: why it is in trouble, or its legs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Under {
    pub state: State,
    pub text: String,
}

/// One row of a frame: box `node`, under a service when `sub`, with its
/// lines of words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub node: usize,
    pub sub: bool,
    pub under: Vec<Under>,
}

impl Entry {
    /// Its height in the frame.
    pub fn height(&self) -> f64 {
        (if self.sub { SUB_H } else { ROW_H }) + self.under.len() as f64 * UNDER_H
    }
}

/// A note of the machine's own, a row with no box: its title, its word,
/// the line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub title: &'static str,
    pub word: &'static str,
    pub why: &'static str,
    pub state: State,
}

impl Note {
    pub fn height(&self) -> f64 {
        ROW_H + UNDER_H
    }
}

/// A PC's Dante-leg filter that reads open (#272): the machine's note.
pub const FIREWALL: Note = Note {
    title: "Dante firewall",
    word: "off",
    why: "other programs' traffic can reach the Dante network",
    state: State::Warn,
};

/// Whether box `i` leads its rows: a rig service or a video node.
fn leads(g: &Graph, i: usize) -> bool {
    matches!(g.nodes[i].kind, NodeKind::Service | NodeKind::Video)
}

/// What a leading row is, as one word to match a device's name by: a
/// service's app, a video node's kind (`video · obs`).
fn what(g: &Graph, i: usize) -> Option<String> {
    let n = &g.nodes[i];
    match n.kind {
        NodeKind::Service => n.app.clone(),
        NodeKind::Video => n.lines[0].strip_prefix("video · ").map(str::to_owned),
        _ => None,
    }
    .map(|w| w.to_lowercase())
}

/// The leading row of machine `m` Dante device `d` belongs to: a service
/// with a leg to it, else the one the rig's naming gives it
/// (`<machine>-<word>`, the word the start of a service's app or of a
/// video node's kind: `strih-pp-obs`, `strih-pp-intercom`).
pub fn lead_of(g: &Graph, m: usize, d: usize) -> Option<usize> {
    let rows = rows_of(g, m);
    if let Some(e) = g
        .edges
        .iter()
        .find(|e| e.leg.is_some() && e.to == d && rows.contains(&e.from))
    {
        return Some(e.from);
    }
    let machine = g.nodes[m].name.to_lowercase();
    let name = g.nodes[d].name.to_lowercase();
    let word = name.strip_prefix(&machine)?.strip_prefix('-')?;
    if word.is_empty() {
        return None;
    }
    rows.into_iter()
        .filter(|&r| leads(g, r))
        .find(|&r| what(g, r).is_some_and(|w| w.starts_with(word)))
}

/// The leg box `i` stands inside a frame (#280): its service is a row of
/// a machine. That machine.
pub fn framed(g: &Graph, i: usize) -> Option<usize> {
    let n = &g.nodes[i];
    if n.kind != NodeKind::Leg {
        return None;
    }
    machine_of(g, n.of?)
}

/// A leg drawn as no line (#280): to its own box inside its service's
/// frame, or to the Dante device that stands under its service. Kept in
/// every view (the part's row is its end), never drawn or labelled.
pub fn hidden_leg(g: &Graph, e: &super::super::Edge) -> bool {
    e.leg.is_some()
        && (framed(g, e.to).is_some()
            || machine_of(g, e.to).is_some_and(|m| lead_of(g, m, e.to) == Some(e.from)))
}

/// The leg boxes of service `s` (its own boxes, `Node.of`), in order.
fn own_legs(g: &Graph, s: usize) -> Vec<usize> {
    (0..g.nodes.len())
        .filter(|&k| g.nodes[k].kind == NodeKind::Leg && g.nodes[k].of == Some(s))
        .collect()
}

/// Why row `i` is in trouble, in its own words, when that says more than
/// its state's word: a service's first problem, a box's own trouble.
fn reason(g: &Graph, i: usize) -> Option<Under> {
    let n = &g.nodes[i];
    let (state, words) = row_state(g, i);
    if state < State::Warn || n.unreachable {
        return None;
    }
    let text = match n.kind {
        NodeKind::Service => n.lines[1].clone(),
        _ => words,
    };
    let bare = text.is_empty() || text == state.class() || text == "warn" || text == "bad";
    (!bare).then_some(Under { state, text })
}

/// A row's state and words in its frame: [`node_state`], but a Dante
/// firewall that is off is the machine's note, not its device's.
pub fn row_state(g: &Graph, i: usize) -> (State, String) {
    let n = &g.nodes[i];
    if n.leg_open && machine_of(g, i).is_some() {
        let mut clean = g.clone();
        clean.nodes[i].leg_open = false;
        return node_state(&clean, i);
    }
    node_state(g, i)
}

/// Names in runs: `cam1, cam2, cam3, lv1` → `cam1–cam3, lv1`.
pub fn runs(names: &[String]) -> String {
    let split = |s: &str| -> Option<(String, u64)> {
        let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (head, n) = s.split_at(s.len() - digits);
        n.parse().ok().map(|n| (head.to_owned(), n))
    };
    let mut out: Vec<String> = Vec::new();
    let mut k = 0;
    while k < names.len() {
        let mut end = k;
        if let Some((head, n)) = split(&names[k]) {
            while end + 1 < names.len()
                && split(&names[end + 1])
                    .is_some_and(|(h, m)| h == head && m == n + (end + 1 - k) as u64)
            {
                end += 1;
            }
        }
        out.push(if end > k + 1 {
            format!("{}–{}", names[k], names[end])
        } else if end == k + 1 {
            format!("{}, {}", names[k], names[end])
        } else {
            names[k].clone()
        });
        k = end + 1;
    }
    out.join(", ")
}

/// The lines under service `s` for its legs to other boxes: one for the
/// fine ones, one each for those in trouble.
fn legs_under(g: &Graph, s: usize) -> Vec<Under> {
    let legs: Vec<_> = g
        .edges
        .iter()
        .filter(|e| e.leg.is_some() && e.from == s && !hidden_leg(g, e))
        .collect();
    let mut out: Vec<Under> = legs
        .iter()
        .filter(|e| e.state >= State::Warn)
        .map(|e| Under {
            state: e.state,
            text: format!(
                "{}: {}",
                g.nodes[e.to].name,
                e.trouble
                    .clone()
                    .unwrap_or_else(|| e.state.class().to_owned())
            ),
        })
        .collect();
    let fine: Vec<String> = legs
        .iter()
        .filter(|e| e.state < State::Warn)
        .map(|e| g.nodes[e.to].name.clone())
        .collect();
    if !fine.is_empty() {
        let link = if fine.len() == 1 { "link" } else { "links" };
        let kind = if is_intercom(g.nodes[s].app.as_deref()) {
            format!("intercom {link}")
        } else {
            link.to_owned()
        };
        out.insert(
            0,
            Under {
                state: State::Ok,
                text: format!("{}: {} {kind} ok", runs(&fine), fine.len()),
            },
        );
    }
    out
}

/// Machine `m`'s rows in the order its frame draws them.
pub fn entries(g: &Graph, m: usize) -> Vec<Entry> {
    let rows = rows_of(g, m);
    let lead: Vec<Option<usize>> = rows
        .iter()
        .map(|&r| match g.nodes[r].kind {
            NodeKind::Device | NodeKind::Missing => lead_of(g, m, r),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for (k, &r) in rows.iter().enumerate() {
        if lead[k].is_some() {
            continue;
        }
        let mut under: Vec<Under> = reason(g, r).into_iter().collect();
        if g.nodes[r].kind == NodeKind::Service {
            under.extend(legs_under(g, r));
        }
        out.push(Entry {
            node: r,
            sub: false,
            under,
        });
        for (j, &d) in rows.iter().enumerate() {
            if lead[j] == Some(r) {
                out.push(Entry {
                    node: d,
                    sub: true,
                    under: reason(g, d).into_iter().collect(),
                });
            }
        }
        for l in own_legs(g, r) {
            out.push(Entry {
                node: l,
                sub: true,
                under: Vec::new(),
            });
        }
    }
    out
}

/// Machine `m`'s notes of its own.
pub fn notes(g: &Graph, m: usize) -> Vec<Note> {
    if rows_of(g, m).into_iter().any(|r| g.nodes[r].leg_open) {
        vec![FIREWALL]
    } else {
        Vec::new()
    }
}

/// What a machine's head says beside its name, and in which colour: `ok`,
/// `N problems` (its rows in trouble and its notes, a part under a service
/// counted by its service), or `not answering` / `off` when all its rows
/// are so.
pub fn summary(g: &Graph, m: usize) -> (String, &'static str) {
    let rows = rows_of(g, m);
    if !rows.is_empty() && rows.iter().all(|&r| g.nodes[r].unreachable) {
        return ("not answering".to_owned(), "bad");
    }
    if !rows.is_empty() && rows.iter().all(|&r| g.nodes[r].off) {
        return ("off".to_owned(), "off");
    }
    let top: Vec<Entry> = entries(g, m).into_iter().filter(|e| !e.sub).collect();
    let states: Vec<State> = top
        .iter()
        .map(|e| row_word(g, e.node).1)
        .chain(notes(g, m).iter().map(|n| n.state))
        .filter(|s| *s >= State::Warn)
        .collect();
    match (states.len(), states.iter().max()) {
        (0, _) => ("ok".to_owned(), "ok"),
        (k, Some(worst)) => (
            format!("{k} {}", if k == 1 { "problem" } else { "problems" }),
            worst.class(),
        ),
        _ => ("ok".to_owned(), "ok"),
    }
}

/// A row's word at its right and its state: a service's `ok`, `warning`,
/// `fault`, `N parts down`, `off`, `not answering`; a video node's the
/// same; a device's `offline` when it is off the network.
pub fn row_word(g: &Graph, i: usize) -> (String, State) {
    let n = &g.nodes[i];
    if n.unreachable {
        return ("not answering".to_owned(), State::Bad);
    }
    if n.kind == NodeKind::Leg {
        // A leg's own box: its leg's state, its words in trouble.
        let state = g
            .edges
            .iter()
            .filter(|e| e.leg.is_some() && e.to == i)
            .map(|e| e.state)
            .max()
            .unwrap_or(State::Unknown);
        let words = if state >= State::Warn {
            n.lines[0].clone()
        } else {
            String::new()
        };
        return (words, state);
    }
    let (state, words) = row_state(g, i);
    if n.kind == NodeKind::Service && n.off && state < State::Warn {
        return ("off".to_owned(), State::Unknown);
    }
    if n.kind == NodeKind::Missing {
        return ("offline".to_owned(), State::Unknown);
    }
    if n.kind == NodeKind::Service {
        let down: Vec<State> = own_legs(g, i)
            .into_iter()
            .filter_map(|l| g.nodes[l].health)
            .filter(|h| *h >= State::Warn)
            .collect();
        if let Some(&worst) = down.iter().max() {
            let k = down.len();
            return (
                format!("{k} {} down", if k == 1 { "part" } else { "parts" }),
                worst.max(state),
            );
        }
    }
    if !matches!(
        n.kind,
        NodeKind::Service | NodeKind::Video | NodeKind::Device
    ) {
        // A leg's own box: its trouble's words, else nothing.
        return (
            if state >= State::Warn {
                words
            } else {
                String::new()
            },
            state,
        );
    }
    match state {
        State::Warn => ("warning".to_owned(), state),
        State::Bad => ("fault".to_owned(), state),
        // A Dante device that is fine: nothing (its channels stand there).
        _ if n.kind == NodeKind::Device => (String::new(), State::Ok),
        _ => ("ok".to_owned(), State::Ok),
    }
}

/// The state a box's frame or row is drawn in: a row (or a part in a
/// frame) as its frame says it, every other box by [`node_state`].
pub fn shown_state(g: &Graph, i: usize) -> State {
    if machine_of(g, i).is_some() || framed(g, i).is_some() {
        row_word(g, i).1.max(row_state(g, i).0)
    } else {
        node_state(g, i).0
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testkit::machine_rig;
    use super::super::super::{Layer, machine_node_of, only, service_node_of};
    use super::*;

    #[test]
    fn names_in_a_row_are_said_as_runs() {
        let s = |v: &[&str]| runs(&v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            s(&[
                "cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7", "lv1"
            ]),
            "cam1–cam7, lv1"
        );
        assert_eq!(s(&["cam1", "cam2"]), "cam1, cam2");
        assert_eq!(s(&["cam1", "cam3", "desk"]), "cam1, cam3, desk");
        assert_eq!(s(&["phone"]), "phone");
    }

    /// `strih`'s rows as its frame draws them: name, under a service, the
    /// lines under it.
    fn drawn(g: &Graph) -> Vec<(String, bool, Vec<String>)> {
        let m = machine_node_of(g, "strih").unwrap();
        entries(g, m)
            .into_iter()
            .map(|e| {
                (
                    g.nodes[e.node].name.clone(),
                    e.sub,
                    e.under.into_iter().map(|u| u.text).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_services_parts_stand_under_it_and_its_fine_legs_are_one_line() {
        let g = only(&machine_rig(), Layer::Intercom);
        let rows = drawn(&g);
        // The hub: its Dante device (a leg names it) and its own leg box
        // under it, no line to either.
        let hub = rows.iter().position(|r| r.0 == "10.9.9.9:8790").unwrap();
        assert!(!rows[hub].1);
        assert_eq!(rows[hub + 1], ("desk".to_owned(), true, Vec::new()));
        assert!(rows.iter().any(|r| r.0 == "phone-ana" && r.1), "{rows:?}");
        // Its leg in trouble to another box is a line of its own; fine,
        // the one line with the count.
        assert_eq!(rows[hub].2, ["cam1: warn"], "{rows:?}");
        let mut fine = g.clone();
        for e in fine.edges.iter_mut().filter(|e| e.leg.is_some()) {
            e.state = State::Ok;
        }
        let rows = drawn(&fine);
        let at = rows.iter().find(|r| r.0 == "10.9.9.9:8790").unwrap();
        assert_eq!(at.2, ["cam1: 1 intercom link ok"], "{rows:?}");
        // Every row of the machine once.
        let m = machine_node_of(&g, "strih").unwrap();
        for r in rows_of(&g, m) {
            assert_eq!(rows.iter().filter(|x| x.0 == g.nodes[r].name).count(), 1);
        }
        assert_eq!(summary(&g, m), ("ok".to_owned(), "ok"));
    }

    #[test]
    fn a_part_down_is_its_services_trouble_and_the_heads_one_problem() {
        let mut g = only(&machine_rig(), Layer::Intercom);
        let phone = g.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
        g.nodes[phone].health = Some(State::Bad);
        g.nodes[phone].lines[0] = "not connected".into();
        for e in g.edges.iter_mut().filter(|e| e.to == phone) {
            e.state = State::Bad;
        }
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        assert_eq!(row_word(&g, hub), ("1 part down".to_owned(), State::Bad));
        assert_eq!(
            row_word(&g, phone),
            ("not connected".to_owned(), State::Bad)
        );
        let m = machine_node_of(&g, "strih").unwrap();
        // The part is counted by its service: one problem.
        assert_eq!(summary(&g, m), ("1 problem".to_owned(), "bad"));
        assert_eq!(node_state(&g, m).0, State::Bad);
        // A service in trouble says its first problem under it.
        let mut w = g.clone();
        w.nodes[hub].health = Some(State::Warn);
        w.nodes[hub].lines[1] = "colour check waits for the cameras".into();
        let rows = drawn(&w);
        let at = rows.iter().find(|r| r.0 == "10.9.9.9:8790").unwrap();
        assert_eq!(at.2[0], "colour check waits for the cameras");
    }

    #[test]
    fn a_machine_whose_services_do_not_answer_or_are_off_says_so() {
        let mut g = only(&machine_rig(), Layer::Video);
        let m = machine_node_of(&g, "strih").unwrap();
        for r in rows_of(&g, m) {
            g.nodes[r].unreachable = true;
        }
        assert_eq!(summary(&g, m), ("not answering".to_owned(), "bad"));
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        assert_eq!(row_word(&g, hub), ("not answering".to_owned(), State::Bad));
        // Not answering is no reason line: the word says it.
        assert!(reason(&g, hub).is_none());
        for r in rows_of(&g, m) {
            g.nodes[r].unreachable = false;
            g.nodes[r].off = true;
        }
        assert_eq!(summary(&g, m), ("off".to_owned(), "off"));
        assert_eq!(row_word(&g, hub), ("off".to_owned(), State::Unknown));
    }

    #[test]
    fn a_device_named_for_its_pc_and_app_stands_under_that_service() {
        // `<machine>-<word>`: the word the start of the app.
        let mut g = only(&machine_rig(), Layer::Audio);
        let m = machine_node_of(&g, "strih").unwrap();
        let desk = g.nodes.iter().position(|n| n.name == "desk").unwrap();
        // No leg names it here: only its name ties it.
        g.edges.retain(|e| !(e.leg.is_some() && e.to == desk));
        assert_eq!(lead_of(&g, m, desk), None);
        g.nodes[desk].name = "strih-intercom".into();
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        assert_eq!(lead_of(&g, m, desk), Some(hub));
        g.nodes[desk].name = "strih-".into();
        assert_eq!(lead_of(&g, m, desk), None);
        g.nodes[desk].name = "STRIH-Inter".into();
        assert_eq!(lead_of(&g, m, desk), Some(hub));
    }
}
