//! A machine's frame row by row (#280, mockup v1, owner 17.12.2026): its
//! services and video nodes first, each with its parts under it (its Dante
//! device, the boxes of its legs that are its own: a sound card, a
//! screen), what is wrong said in words under a row, the legs to other
//! boxes that are fine said as one line, then the machine's own notes (a
//! Dante firewall that is off). Pure: the layout sizes the frame from
//! [`entries`] and [`notes`], the drawing writes them.

use super::super::views::{
    away, by_line, is_intercom, machine_of, node_state, own_state, rows_of, state_of,
};
use super::super::{Graph, NodeKind, State};

/// A row's name line, in px.
pub const ROW_H: f64 = 22.0;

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

/// A note of the machine's own, a row with no box: its title, its word,
/// the line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub title: &'static str,
    pub word: &'static str,
    pub why: &'static str,
    pub state: State,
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

/// The leading row of machine `m` that Dante device `d` stands under: the
/// service [`settle`] gave it (`Node.lead`), when that is a row of `m`.
pub fn lead_of(g: &Graph, m: usize, d: usize) -> Option<usize> {
    let lead = g.nodes[d].lead.as_deref()?;
    rows_of(g, m)
        .into_iter()
        .find(|&r| leads(g, r) && g.nodes[r].name == lead)
}

/// The service Dante device `d` of machine `m` belongs to, on the whole
/// graph: a service of `m` with a leg to it, else the one the rig's naming
/// gives it (`<machine>-<word>`, the word the start of a service's app or
/// of a video node's kind: `strih-pp-obs`, `strih-pp-intercom`).
fn lead_by_rule(g: &Graph, m: usize, d: usize) -> Option<usize> {
    let rows = rows_of(g, m);
    if let Some(e) = g.edges.iter().find(|e| {
        e.leg.is_some()
            && e.to == d
            && rows.contains(&e.from)
            && g.nodes[e.from].service().is_some()
    }) {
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
/// frame, or to the Dante device that stands under its service. One to the
/// box of another service's leg (what it takes of its output, #329) is a
/// line.
pub fn hidden_leg(g: &Graph, e: &super::super::Edge) -> bool {
    e.leg.is_some()
        && ((framed(g, e.to).is_some() && g.nodes[e.to].of == Some(e.from))
            || (matches!(g.nodes[e.to].kind, NodeKind::Device | NodeKind::Missing)
                && machine_of(g, e.to).is_some()
                && machine_of(g, e.to) == machine_of(g, e.from)
                && g.nodes[e.to].lead.as_deref() == Some(g.nodes[e.from].name.as_str())))
}

/// What every frame says of its services' legs, read once on the whole
/// graph `g` (the views keep only their own legs, and a frame is the same
/// in every view): each Dante device's service (`Node.lead`), each
/// service's lines about its legs to other boxes and each device's about
/// its service's legs into it in trouble (`Node.leg_lines`), each leg's
/// own box's leg and worst state (`Node.leg`; its service's own legs, never
/// those of a service that takes its output).
pub fn settle(g: &mut Graph) {
    for i in 0..g.nodes.len() {
        g.nodes[i].lead = None;
        g.nodes[i].leg_lines.clear();
        g.nodes[i].leg = None;
    }
    for i in 0..g.nodes.len() {
        if g.nodes[i].kind == NodeKind::Leg {
            let legs: Vec<&super::super::Edge> = g
                .edges
                .iter()
                .filter(|e| e.leg.is_some() && e.to == i && g.nodes[i].of == Some(e.from))
                .collect();
            let worst = legs.iter().map(|e| e.state).max();
            g.nodes[i].leg = legs.first().zip(worst).map(|(e, w)| (e.sel.clone(), w));
        }
    }
    let machines: Vec<usize> = (0..g.nodes.len())
        .filter(|&m| g.nodes[m].kind == NodeKind::Machine)
        .collect();
    for m in machines {
        for d in rows_of(g, m) {
            if matches!(g.nodes[d].kind, NodeKind::Device | NodeKind::Missing) {
                let lead = lead_by_rule(g, m, d).map(|l| g.nodes[l].name.clone());
                g.nodes[d].lead = lead;
            }
        }
    }
    for s in 0..g.nodes.len() {
        if g.nodes[s].service().is_some() {
            let lines = legs_lines(g, s);
            g.nodes[s].leg_lines = lines;
        }
    }
    // A device's own lines: its service's legs into it in trouble.
    let into: Vec<(usize, (State, String))> = g
        .edges
        .iter()
        .filter(|e| hidden_leg(g, e) && framed(g, e.to).is_none() && e.state >= State::Warn)
        .map(|e| (e.to, (e.state, leg_words(g, e))))
        .collect();
    for (d, line) in into {
        g.nodes[d].leg_lines.push(line);
    }
}

/// A leg's name in its service's lines: its id, else what it reaches.
fn leg_id(g: &Graph, e: &super::super::Edge) -> String {
    match &e.sel {
        super::super::Sel::Leg { id, .. } => id.clone(),
        _ => g.nodes[e.to].name.clone(),
    }
}

/// A leg in trouble in words: `cam1: no signal`.
fn leg_words(g: &Graph, e: &super::super::Edge) -> String {
    let id = leg_id(g, e);
    format!(
        "{id}: {}",
        e.trouble
            .clone()
            .unwrap_or_else(|| e.state.class().to_owned())
    )
}

/// The leg boxes of service `s` (its own boxes, `Node.of`), in order.
fn own_legs(g: &Graph, s: usize) -> Vec<usize> {
    (0..g.nodes.len())
        .filter(|&k| g.nodes[k].kind == NodeKind::Leg && g.nodes[k].of == Some(s))
        .collect()
}

/// Why row `i` is in trouble, in its own words, when that says more than
/// its state's word: a service's first problem, a box's own trouble. What
/// the event set finds wrong with it first (#294), even while it does not
/// answer (its word says only that), then a service's own problem unless an
/// entry says it already (its why is often the service's own first). Each
/// is a line of its own in its own colour, as on a box standing alone. A
/// video node's row alike (#259), with its program's service last. A
/// machine service's row says every problem: it speaks for the services of
/// its machine that do not run, which have no row.
fn reason(g: &Graph, i: usize) -> Vec<Under> {
    let n = &g.nodes[i];
    let (state, words) = row_state(g, i);
    if state < State::Warn || (n.unreachable && n.ready.is_empty()) {
        return Vec::new();
    }
    let said = |state: State, text: String| {
        let bare = text.is_empty() || text == state.class() || text == "warn" || text == "bad";
        (!bare).then_some(Under { state, text })
    };
    match n.kind {
        NodeKind::Video | NodeKind::Device => by_line(n)
            .into_iter()
            .filter_map(|(state, text)| said(state, text))
            .collect(),
        NodeKind::Service => {
            // Not answering: its word says it, its last problems are old.
            let own = match n.health {
                Some(h) if h >= State::Warn && !n.unreachable => h,
                _ => State::Ok,
            };
            let first = super::about(n).map_or(n.lines[1].as_str(), |a| a.1);
            let told = |p: &str| n.ready.iter().any(|r| r.says.contains(p));
            let entries = n
                .ready
                .iter()
                .filter_map(|r| said(State::Bad, r.says.clone()));
            let problems = std::iter::once(first)
                .chain(n.problems.iter().map(String::as_str))
                .filter(|p| own >= State::Warn && !told(p))
                .filter_map(|p| said(own, p.to_owned()));
            entries.chain(problems).collect()
        }
        _ => said(state, words).into_iter().collect(),
    }
}

/// A row's state and words in its frame: [`node_state`], but a Dante
/// firewall that is off is the machine's note, not its device's.
pub fn row_state(g: &Graph, i: usize) -> (State, String) {
    state_of(g, i, machine_of(g, i).is_none())
}

/// A name's order key: its letters, then its trailing number as a
/// number (`cam2` before `cam10`).
fn natural(n: &str) -> (String, u64, String) {
    let digits = n.len() - n.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (head, num) = n.split_at(n.len() - digits);
    (head.to_lowercase(), num.parse().unwrap_or(0), n.to_owned())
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

/// The lines about service `s`'s legs to other boxes (not its own parts
/// in its frame): one for the fine ones, one each for those in trouble.
fn legs_lines(g: &Graph, s: usize) -> Vec<(State, String)> {
    // Its legs drawn as lines, then a camera's JPEG XS leg that is a video
    // line (#289): each with its own id, state and words.
    let own = g
        .edges
        .iter()
        .filter(|e| e.leg.is_some() && e.from == s && !hidden_leg(g, e))
        .map(|e| (leg_id(g, e), e.state, e.trouble.clone()));
    let merged = g
        .edges
        .iter()
        .flat_map(|e| &e.senders)
        .filter(|x| Some(x.service.as_str()) == g.nodes[s].service())
        .map(|x| (x.leg.clone(), x.state, x.words.clone()));
    let legs: Vec<(String, State, Option<String>)> = own.chain(merged).collect();
    let mut out: Vec<(State, String)> = legs
        .iter()
        .filter(|l| l.1 >= State::Warn)
        .map(|(id, state, words)| {
            let words = words.clone().unwrap_or_else(|| state.class().to_owned());
            (*state, format!("{id}: {words}"))
        })
        .collect();
    // One its service judges not, or whose PC is off, is not "ok".
    let mut fine: Vec<String> = legs
        .iter()
        .filter(|l| l.1 == State::Ok)
        .map(|l| l.0.clone())
        .collect();
    fine.sort_by_key(|n| natural(n));
    if !fine.is_empty() {
        let link = if fine.len() == 1 { "link" } else { "links" };
        let kind = if is_intercom(g.nodes[s].app.as_deref()) {
            format!("intercom {link}")
        } else {
            link.to_owned()
        };
        out.insert(
            0,
            (
                State::Ok,
                format!("{}: {} {kind} ok", runs(&fine), fine.len()),
            ),
        );
    }
    out
}

/// A box's lines about legs, as [`settle`] gave them.
fn legs_under(g: &Graph, i: usize) -> Vec<Under> {
    g.nodes[i]
        .leg_lines
        .iter()
        .map(|(state, text)| Under {
            state: *state,
            text: text.clone(),
        })
        .collect()
}

/// Machine `m`'s rows in the order its frame draws them: its services and
/// video nodes, each followed by its parts (its Dante devices, its own leg
/// boxes), then the Dante devices tied to none.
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
    // A video node's second line (its Dante input's loss, #279: "Dante
    // audio: N samples lost") stays said in its frame.
    let second = |r: usize| {
        let n = &g.nodes[r];
        (n.kind == NodeKind::Video && !n.lines[1].is_empty()).then(|| Under {
            state: State::Unknown,
            text: n.lines[1].clone(),
        })
    };
    let top = |r: usize| Entry {
        node: r,
        sub: false,
        under: reason(g, r)
            .into_iter()
            .chain(second(r))
            .chain(legs_under(g, r))
            .collect(),
    };
    for &r in rows.iter().filter(|&&r| leads(g, r)) {
        out.push(top(r));
        for (j, &d) in rows.iter().enumerate() {
            if lead[j] == Some(r) {
                out.push(Entry {
                    node: d,
                    sub: true,
                    under: reason(g, d).into_iter().chain(legs_under(g, d)).collect(),
                });
            }
        }
        // Its own leg boxes: a part down says why under its row.
        for l in own_legs(g, r) {
            out.push(Entry {
                node: l,
                sub: true,
                under: reason(g, l).into_iter().collect(),
            });
        }
    }
    for (k, &r) in rows.iter().enumerate() {
        if !leads(g, r) && lead[k].is_none() {
            out.push(top(r));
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

/// What a machine's head says in its hover: `ok`, `N problems` (its rows
/// in trouble and its notes, a part under a service counted by its
/// service), or `not answering` / `off` when all its rows are so.
pub fn summary(g: &Graph, m: usize) -> String {
    let rows = rows_of(g, m);
    if !rows.is_empty() && rows.iter().all(|&r| g.nodes[r].unreachable) {
        return "not answering".to_owned();
    }
    let off = |r: &usize| g.nodes[*r].off || away(&g.nodes[*r]);
    if !rows.is_empty() && rows.iter().all(off) {
        return "off".to_owned();
    }
    // A row with its parts under it is one problem when any is in
    // trouble.
    let mut groups: Vec<State> = Vec::new();
    for e in entries(g, m) {
        let st = shown_state(g, e.node);
        match (e.sub, groups.last_mut()) {
            (true, Some(last)) => *last = (*last).max(st),
            _ => groups.push(st),
        }
    }
    let bad = groups
        .into_iter()
        .chain(notes(g, m).iter().map(|n| n.state))
        .filter(|s| *s >= State::Warn)
        .count();
    match bad {
        0 => "ok".to_owned(),
        1 => "1 problem".to_owned(),
        k => format!("{k} problems"),
    }
}

/// A row's word at its right and its state: a service's `ok`, `warning`,
/// `fault`, `N parts down`, `off`, `not answering`; a video node's the
/// same; a device's `offline` when it is off the network. A service off
/// or a device offline that the event set needs (#294) keeps its word,
/// bad.
pub fn row_word(g: &Graph, i: usize) -> (String, State) {
    let n = &g.nodes[i];
    if n.unreachable {
        return ("not answering".to_owned(), State::Bad);
    }
    if n.gone {
        // Its PC off (#345); red only while the event needs it (#294).
        let needed = if n.ready.is_empty() {
            State::Unknown
        } else {
            State::Bad
        };
        return ("offline".to_owned(), needed);
    }
    if n.kind == NodeKind::Leg {
        // A leg's own box: its leg's state, its words in trouble.
        let state = n.leg.as_ref().map_or(State::Unknown, |l| l.1);
        // A bare state word is said as every row's (`fault`, `warning`).
        let bare = n.lines[0].is_empty() || n.lines[0] == state.class();
        let words = match state {
            State::Bad if bare => "fault".to_owned(),
            State::Warn if bare => "warning".to_owned(),
            State::Bad | State::Warn => n.lines[0].clone(),
            _ => String::new(),
        };
        return (words, state);
    }
    let (state, words) = row_state(g, i);
    // The event needs it (#294): its own word, in the event's colour.
    let needed = if n.ready.is_empty() {
        State::Unknown
    } else {
        State::Bad
    };
    if n.service().is_some() && n.off && (state < State::Warn || !n.ready.is_empty()) {
        return ("off".to_owned(), needed);
    }
    if n.kind == NodeKind::Missing {
        return ("offline".to_owned(), needed);
    }
    if n.service().is_some() {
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
    // A Dante device: its service's legs into it in trouble too (read on
    // the whole graph, said under it).
    let state = match n.kind {
        NodeKind::Device | NodeKind::Missing => {
            n.leg_lines.iter().map(|l| l.0).fold(state, State::max)
        }
        _ => state,
    };
    // The event needs it and nothing of its own is wrong (#294): the
    // entry's word (`off`, `not working`), red, never "fault" (a presenter
    // whose stage TV is off is no fault of the presenter's).
    // With trouble of its own, its own word ("warning", "fault"), red.
    if let Some(word) = n.ready.first().map(|r| r.word) {
        let own = own_state(g, i, machine_of(g, i).is_none()).0;
        let own = match n.kind {
            NodeKind::Device | NodeKind::Missing => {
                n.leg_lines.iter().map(|l| l.0).fold(own, State::max)
            }
            _ => own,
        };
        let word = match own {
            State::Warn => "warning",
            State::Bad => "fault",
            State::Ok | State::Unknown => word,
        };
        return (word.to_owned(), State::Bad);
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
        // Its status says no health: said so, a hollow dot.
        State::Unknown if n.kind == NodeKind::Service => {
            (n.rests.unwrap_or("unknown").to_owned(), state)
        }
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
    use super::super::super::{Graph, Layer, machine_node_of, only, service_node_of};
    use super::*;

    #[test]
    fn a_leg_box_down_says_why_under_its_row_and_fine_legs_are_sorted() {
        let mut full = machine_rig();
        let phone = full
            .nodes
            .iter()
            .position(|n| n.name == "phone-ana")
            .unwrap();
        full.nodes[phone].health = Some(State::Bad);
        full.nodes[phone].lines[0] = "card MGXU is not on the box".into();
        for e in full.edges.iter_mut().filter(|e| e.to == phone) {
            e.state = State::Bad;
        }
        settle(&mut full);
        let g = only(&full, Layer::Intercom);
        let rows = drawn(&g);
        let at = rows.iter().find(|r| r.0 == "phone-ana").unwrap();
        assert_eq!(at.2, ["card MGXU is not on the box"]);
        // Its name keeps its room: no words at its right.
        let s = super::super::super::svg(&g, &super::super::super::layout(&g), None);
        assert!(s.contains(">phone-ana</text>"), "{s}");
        let mut names = vec![
            "dsg".to_owned(),
            "cam10".into(),
            "cam2".into(),
            "cam1".into(),
        ];
        names.sort_by_key(|n| natural(n));
        assert_eq!(names, ["cam1", "cam2", "cam10", "dsg"]);
    }

    #[test]
    fn a_leg_box_down_with_no_reason_keeps_its_word_at_the_right() {
        // Its service names no detail: `services::with_legs` leaves the
        // bare state word. No line under it, so the word must stay.
        let mut full = machine_rig();
        let phone = full
            .nodes
            .iter()
            .position(|n| n.name == "phone-ana")
            .unwrap();
        full.nodes[phone].health = Some(State::Bad);
        full.nodes[phone].lines[0] = "bad".into();
        for e in full.edges.iter_mut().filter(|e| e.to == phone) {
            e.state = State::Bad;
        }
        settle(&mut full);
        let g = only(&full, Layer::Intercom);
        let rows = drawn(&g);
        let at = rows.iter().find(|r| r.0 == "phone-ana").unwrap();
        assert!(at.2.is_empty(), "{rows:?}");
        let s = super::super::super::svg(&g, &super::super::super::layout(&g), None);
        let i = s.find(r#"data-node="phone-ana""#).unwrap();
        let row = &s[i..i + s[i..].find("</g>").unwrap()];
        assert!(row.contains(">fault</text>"), "{row}");
    }

    #[test]
    fn each_thing_wrong_with_a_row_is_a_line_of_its_own_in_its_own_colour() {
        // As on a box standing alone (#345): the camera's light is amber
        // beside a loss that is red.
        let mut g = machine_rig();
        let cam = (0..g.nodes.len())
            .find(|&i| {
                g.nodes[i].kind == NodeKind::Video
                    && g.nodes[i].program.is_none()
                    && machine_of(&g, i).is_some()
            })
            .expect("a video node in a PC");
        g.nodes[cam].out = None;
        g.nodes[cam].capture = Some(("capture 17 lost".to_owned(), State::Bad));
        g.nodes[cam].lamp = Some(crate::lamps::Trouble::Missing);
        let said: Vec<(State, String)> = reason(&g, cam)
            .into_iter()
            .map(|u| (u.state, u.text))
            .collect();
        assert_eq!(
            said,
            [
                (State::Bad, "capture 17 lost".to_owned()),
                (State::Warn, "no tally light".to_owned()),
            ]
        );
    }

    #[test]
    fn a_video_nodes_dante_audio_loss_stays_said_in_its_frame() {
        let mut g = only(&machine_rig(), Layer::Video);
        let strih = g
            .nodes
            .iter()
            .position(|n| n.name == "strih" && n.kind == NodeKind::Video)
            .unwrap();
        g.nodes[strih].lines[1] = "Dante audio: 40 768 samples lost".into();
        let rows = drawn(&g);
        let at = rows.iter().find(|r| r.0 == "strih").unwrap();
        assert_eq!(at.2, ["Dante audio: 40 768 samples lost"]);
    }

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
        // The hub: its own leg box under it, no line to it. Its Dante
        // device, fine, is Audio's (#345).
        let hub = rows.iter().position(|r| r.0 == "10.9.9.9:8790").unwrap();
        assert!(!rows[hub].1);
        assert_eq!(rows[hub + 1], ("phone-ana".to_owned(), true, Vec::new()));
        assert!(rows.iter().all(|r| r.0 != "desk"), "{rows:?}");
        // On the whole graph the device stands under its service.
        let all = drawn(&machine_rig());
        assert!(all.iter().any(|r| r.0 == "desk" && r.1), "{all:?}");
        // Its leg in trouble to another box is a line of its own; fine,
        // the one line with the count.
        // (The hub's leg to the vdisplay, another service of the frame, is
        // no part of it: a line of its own, counted here.)
        assert_eq!(
            rows[hub].2,
            ["screen: 1 intercom link ok", "cam1: warn"],
            "{rows:?}"
        );
        let mut fine = machine_rig();
        for e in fine.edges.iter_mut().filter(|e| e.leg.is_some()) {
            e.state = State::Ok;
        }
        settle(&mut fine);
        // Read on the whole graph, the same in the view that has it.
        for rows in [drawn(&fine), drawn(&only(&fine, Layer::Intercom))] {
            let at = rows.iter().find(|r| r.0 == "10.9.9.9:8790").unwrap();
            assert_eq!(at.2, ["cam1, screen: 2 intercom links ok"], "{rows:?}");
        }
        // Every row of the machine once.
        let m = machine_node_of(&g, "strih").unwrap();
        for r in rows_of(&g, m) {
            assert_eq!(rows.iter().filter(|x| x.0 == g.nodes[r].name).count(), 1);
        }
        assert_eq!(
            super::super::super::testkit::summary(&g, m),
            ("ok".to_owned(), "ok")
        );
    }

    #[test]
    fn a_part_down_is_its_services_trouble_and_the_heads_one_problem() {
        let mut full = machine_rig();
        let phone = full
            .nodes
            .iter()
            .position(|n| n.name == "phone-ana")
            .unwrap();
        full.nodes[phone].health = Some(State::Bad);
        full.nodes[phone].lines[0] = "not connected".into();
        for e in full.edges.iter_mut().filter(|e| e.to == phone) {
            e.state = State::Bad;
        }
        settle(&mut full);
        let g = only(&full, Layer::Intercom);
        let phone = g.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        assert_eq!(row_word(&g, hub), ("1 part down".to_owned(), State::Bad));
        assert_eq!(
            row_word(&g, phone),
            ("not connected".to_owned(), State::Bad)
        );
        let m = machine_node_of(&g, "strih").unwrap();
        // The part is counted by its service: one problem.
        assert_eq!(
            super::super::super::testkit::summary(&g, m),
            ("1 problem".to_owned(), "bad")
        );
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
    fn a_part_in_trouble_counts_with_its_service_and_its_services_leg_into_it_is_said() {
        // The desk stands under the hub (a hub leg names it).
        let mut full = machine_rig();
        let desk = full.nodes.iter().position(|n| n.name == "desk").unwrap();
        full.nodes[desk].badge = Some(("clock unlocked".into(), false));
        // The hub's own leg into it in trouble: drawn as no line, said
        // under the desk's row.
        for e in full
            .edges
            .iter_mut()
            .filter(|e| e.leg.is_some() && e.to == desk)
        {
            e.state = State::Bad;
            e.trouble = Some("no audio".into());
        }
        settle(&mut full);
        // In Audio the device alone; in Intercom too, for its service's
        // leg into it, under that service. The head counts them once.
        for (layer, sub) in [(Layer::Audio, false), (Layer::Intercom, true)] {
            let g = only(&full, layer);
            let m = machine_node_of(&g, "strih").unwrap();
            assert_eq!(
                super::super::super::testkit::summary(&g, m),
                ("1 problem".to_owned(), "bad"),
                "{layer:?}"
            );
            let rows = drawn(&g);
            let at = rows.iter().find(|r| r.0 == "desk").unwrap();
            assert_eq!(at.1, sub, "{layer:?}");
            assert_eq!(at.2, ["clock unlocked", "desk: no audio"], "{layer:?}");
        }
        assert!(
            only(&full, Layer::Video)
                .nodes
                .iter()
                .all(|n| n.name != "desk")
        );
    }

    #[test]
    fn a_services_leg_into_its_part_in_trouble_is_the_parts_trouble_where_it_stands() {
        // Only the hub's leg into the desk is bad (the desk itself is
        // fine), and the hub's phone is down.
        let mut full = machine_rig();
        let desk = full.nodes.iter().position(|n| n.name == "desk").unwrap();
        let phone = full
            .nodes
            .iter()
            .position(|n| n.name == "phone-ana")
            .unwrap();
        for e in full.edges.iter_mut().filter(|e| e.leg.is_some()) {
            e.state = if e.to == desk || e.to == phone {
                State::Bad
            } else {
                State::Ok
            };
            e.trouble = None;
        }
        full.nodes[phone].health = Some(State::Bad);
        settle(&mut full);
        for layer in [Layer::Audio, Layer::Intercom] {
            let g = only(&full, layer);
            let desk = g.nodes.iter().position(|n| n.name == "desk").unwrap();
            assert_eq!(row_word(&g, desk).1, State::Bad, "{layer:?}");
            let m = machine_node_of(&g, "strih").unwrap();
            assert_eq!(
                super::super::super::testkit::summary(&g, m),
                ("1 problem".to_owned(), "bad"),
                "{layer:?}"
            );
            assert_eq!(node_state(&g, m).0, State::Bad, "{layer:?}");
            // "Problems only" keeps them bright.
            for i in [m, desk] {
                assert!(
                    super::super::super::in_trouble(&g, i),
                    "{layer:?} {}",
                    g.nodes[i].name
                );
            }
        }
        // The hub and its phone in Intercom, the phone chosen as its leg.
        let g = only(&full, Layer::Intercom);
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        let phone = g.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
        for i in [hub, phone] {
            assert!(super::super::super::in_trouble(&g, i));
        }
        let sel = super::super::super::node_sel(&g, phone).unwrap();
        assert!(super::super::super::has(&g, &sel));
    }

    #[test]
    fn a_service_whose_status_says_no_health_says_unknown_never_ok() {
        let mut g = only(&machine_rig(), Layer::Intercom);
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        // `services::state_of`: no health in its status is Unknown.
        g.nodes[hub].health = Some(State::Unknown);
        assert_eq!(row_word(&g, hub), ("unknown".to_owned(), State::Unknown));
    }

    #[test]
    fn a_machine_whose_services_do_not_answer_or_are_off_says_so() {
        let mut g = only(&machine_rig(), Layer::Video);
        let m = machine_node_of(&g, "strih").unwrap();
        for r in rows_of(&g, m) {
            g.nodes[r].unreachable = true;
        }
        assert_eq!(
            super::super::super::testkit::summary(&g, m),
            ("not answering".to_owned(), "bad")
        );
        let vdisplay = service_node_of(&g, "10.0.7.21:9000").unwrap();
        assert_eq!(
            row_word(&g, vdisplay),
            ("not answering".to_owned(), State::Bad)
        );
        // Not answering is no reason line: the word says it.
        assert!(reason(&g, vdisplay).is_empty());
        for r in rows_of(&g, m) {
            g.nodes[r].unreachable = false;
            g.nodes[r].off = true;
        }
        assert_eq!(
            super::super::super::testkit::summary(&g, m),
            ("off".to_owned(), "off")
        );
        assert_eq!(row_word(&g, vdisplay), ("off".to_owned(), State::Unknown));
    }

    #[test]
    fn a_long_machine_name_is_whole_on_its_head_inside_its_frame() {
        // SNV 17.12.2026: "mediabox-besiedk…"; the owner, 24.12.2026
        // (#345): "texty su urezane".
        let mut g = only(&machine_rig(), Layer::Video);
        let m = machine_node_of(&g, "strih").unwrap();
        g.nodes[m].name = "mediabox-besiedka-with-a-long-name-snv".into();
        let p = super::super::super::layout(&g);
        let s = super::super::super::svg(&g, &p, None);
        let at = s
            .find(&format!(r#"data-machine="{}""#, g.nodes[m].name))
            .unwrap();
        let head = &s[at..at + s[at..].find("</g>").unwrap()];
        let name: Vec<String> = super::super::super::testkit::texts(head);
        assert_eq!(name.concat(), g.nodes[m].name);
        assert!(name.len() > 1, "{name:?}");
        for line in &name {
            let px = super::super::super::text::width(line, super::super::super::text::NAME_PX);
            assert!(px + 24.0 <= p.nodes[m].w, "{line}: {px} px");
        }
    }

    #[test]
    fn a_device_named_for_its_pc_and_app_stands_under_that_service() {
        // `<machine>-<word>`: the word the start of the app.
        let mut g = machine_rig();
        let m = machine_node_of(&g, "strih").unwrap();
        let desk = g.nodes.iter().position(|n| n.name == "desk").unwrap();
        let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
        // No leg names it here: only its name ties it.
        g.edges.retain(|e| !(e.leg.is_some() && e.to == desk));
        let lead = |g: &mut Graph, name: &str| {
            g.nodes[desk].name = name.into();
            settle(g);
            lead_of(g, m, desk)
        };
        assert_eq!(lead(&mut g, "desk"), None);
        assert_eq!(lead(&mut g, "strih-intercom"), Some(hub));
        assert_eq!(lead(&mut g, "strih-"), None);
        assert_eq!(lead(&mut g, "STRIH-Inter"), Some(hub));
        // A word no app or video kind starts with: none.
        assert_eq!(lead(&mut g, "strih-obs-2"), None);
    }
}
