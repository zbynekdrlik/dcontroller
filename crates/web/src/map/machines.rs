//! Machines on the Map (#260, owner 14.12.2026: a box is the machine —
//! PC, mediabox, device — with its services inside). The grouping itself
//! (which parts are one machine, and its name) is
//! `dcontroller_api::machines`, shared with the server; here a machine
//! becomes a box. A service that hangs from a box today
//! (`services::host_box`) stands under it as before while the box stands
//! alone, and is a row of its machine once the box is in one.
//!
//! [`group`] is the pure grouping, [`with_machines`] puts each machine
//! into the graph as the box its parts hang from (`Node.of`), so a part
//! keeps its lines and a drag moves the machine. Tested on the host.

#[cfg(test)]
use dcontroller_api::machines::name_of;
pub use dcontroller_api::machines::{Kind, Part, group, parts_of};
use dcontroller_api::machines::{Machine, goes_by, went_by};
use dcontroller_api::service::Service;
use dcontroller_api::{Devices, MachineJoin, VideoReport};

use super::views::{machine_of, rows_of};
use super::{Edge, Graph, Node, NodeKind, Rect, State, esc, short, show};

/// The second line of a machine with no name of its own: it carries its
/// shared address until the operator names it.
pub const NO_NAME: &str = "no name set";

/// A machine's frame (#280): its head (its name and what it says, its
/// addresses), its rows (each with its lines of words), its notes, and
/// the room under the last.
const HEAD_H: f64 = 40.0;
pub use rows::ROW_H;
const PAD_H: f64 = 5.0;
/// How far a part stands in under its service.
pub const SUB_X: f64 = 14.0;

/// Machine `m`'s frame at (`x`, `y`), `w` wide, and each row's box with
/// its rect (its name line: its lines end there; a part under its service
/// stands in by [`SUB_X`]).
pub(super) fn frame(g: &Graph, m: usize, x: f64, y: f64, w: f64) -> (Rect, Vec<(usize, Rect)>) {
    let mut at = y + HEAD_H;
    let mut each = Vec::new();
    for e in rows::entries(g, m) {
        let (dx, h) = if e.sub {
            (SUB_X, rows::SUB_H)
        } else {
            (0.0, ROW_H)
        };
        each.push((
            e.node,
            Rect {
                x: x + dx,
                y: at,
                w: w - dx,
                h,
            },
        ));
        at += e.height();
    }
    at += rows::notes(g, m)
        .iter()
        .map(rows::Note::height)
        .sum::<f64>();
    (
        Rect {
            x,
            y,
            w,
            h: at - y + PAD_H,
        },
        each,
    )
}

/// The parts of `g` (a Dante device, an absent one, a video node, a rig
/// service; never an ASIO side or a leg's own box) with their facts, and
/// each part's box in `g`. The parts are the API's
/// (`dcontroller_api::machines::parts_of`, the server reads the same);
/// one with no box in `g` is left out.
pub fn facts(
    g: &Graph,
    d: &Devices,
    video: Option<&VideoReport>,
    services: &[Service],
) -> (Vec<Part>, Vec<usize>) {
    let all = parts_of(d, video, services);
    let box_of = |p: &Part| {
        g.nodes.iter().position(|n| {
            let kind = match p.kind {
                Kind::Service => n.kind == NodeKind::Service,
                Kind::Dante | Kind::Video => matches!(
                    n.kind,
                    NodeKind::Device | NodeKind::Missing | NodeKind::Video
                ),
            };
            kind && n.name.eq_ignore_ascii_case(&p.name)
        })
    };
    // Each part's index among those kept.
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(all.len());
    let mut at: Vec<usize> = Vec::new();
    for p in &all {
        let b = box_of(p);
        kept.push(b.map(|_| at.len()));
        at.extend(b);
    }
    let parts = all
        .iter()
        .zip(&kept)
        .filter(|(_, k)| k.is_some())
        .map(|(p, _)| Part {
            under: p.under.and_then(|u| kept[u]),
            ..p.clone()
        })
        .collect();
    (parts, at)
}

/// `g` with its machines (#260): each machine a box of its own, standing
/// before its parts, which hang from it (`Node.of`) in the machine's
/// order; every other box and every line as it was.
pub fn with_machines(
    g: &Graph,
    d: &Devices,
    video: Option<&VideoReport>,
    services: &[Service],
    joins: &[MachineJoin],
) -> Graph {
    let (parts, at) = facts(g, d, video, services);
    let machines = group(&parts, joins);
    if machines.is_empty() {
        return Graph { parts, ..g.clone() };
    }
    let went = went_by(&parts, joins, &machines);
    let placed = |n: &str| g.places.iter().any(|(d, _)| d.eq_ignore_ascii_case(n));
    // Each box's machine.
    let mut of_machine: Vec<Option<usize>> = vec![None; g.nodes.len()];
    for (m, machine) in machines.iter().enumerate() {
        for &p in &machine.parts {
            of_machine[at[p]] = Some(m);
        }
    }
    let mut nodes: Vec<Node> = Vec::with_capacity(g.nodes.len() + machines.len());
    let mut now = vec![usize::MAX; g.nodes.len()];
    let mut frame = vec![usize::MAX; machines.len()];
    for i in 0..g.nodes.len() {
        match of_machine[i] {
            None => {
                now[i] = nodes.len();
                nodes.push(g.nodes[i].clone());
            }
            // Its machine stands where its first part stood, its parts
            // right after it.
            Some(m) if frame[m] == usize::MAX => {
                frame[m] = nodes.len();
                let rows: Vec<&Node> = machines[m].parts.iter().map(|&p| &g.nodes[at[p]]).collect();
                let unnamed = if machines[m].named { "" } else { NO_NAME };
                nodes.push(Node {
                    tx: rows.iter().map(|r| r.tx).sum(),
                    rx: rows.iter().map(|r| r.rx).sum(),
                    went_by: stands_by(&parts, &machines, &went, &placed, m),
                    ..Node::new(
                        machines[m].name.clone(),
                        NodeKind::Machine,
                        [machines[m].addresses.clone(), unnamed.to_owned()],
                    )
                });
                for &p in &machines[m].parts {
                    now[at[p]] = nodes.len();
                    nodes.push(g.nodes[at[p]].clone());
                }
            }
            Some(_) => {}
        }
    }
    for (i, old) in g.nodes.iter().enumerate() {
        nodes[now[i]].of = match of_machine[i] {
            Some(m) => Some(frame[m]),
            None => old.of.map(|b| now[b]),
        };
    }
    let edges = g
        .edges
        .iter()
        .map(|e| Edge {
            from: now[e.from],
            to: now[e.to],
            ..e.clone()
        })
        .collect();
    let mut out = Graph {
        nodes,
        edges,
        places: g.places.clone(),
        parts,
    };
    // What each frame says of its services' legs, on the whole graph.
    rows::settle(&mut out);
    out
}

/// The name machine `m` went by before its services named it (`went`,
/// from `machines::went_by`), whose stored place it stands in while its own
/// name has none (`places::placed_at`). Only one box stands by a name's
/// place: none while another box keeps that name's place
/// (`machines::goes_by`: a machine called so, a part named so alone or in
/// a machine that reads its place under that name; a box that is no part,
/// a leg's or an ASIO side's, reads no place of its own and counts for
/// nothing), and a name two machines went by stays with the first (so a
/// drawing that pins a place under its machine's name, `show::apply`, and
/// a place taken away, `placed_under`, touch one machine). `placed` says
/// whether a name has a stored place.
fn stands_by(
    parts: &[Part],
    machines: &[Machine],
    went: &[Option<String>],
    placed: &dyn Fn(&str) -> bool,
    m: usize,
) -> Option<String> {
    let name = went[m].as_ref()?;
    let earlier = went[..m]
        .iter()
        .flatten()
        .any(|w| w.eq_ignore_ascii_case(name));
    (!goes_by(parts, machines, went, placed, name, Some(m)) && !earlier).then(|| name.clone())
}

/// A machine with no name of its own (its name is its address).
pub fn unnamed(n: &Node) -> bool {
    n.kind == NodeKind::Machine && n.lines[1] == NO_NAME
}

/// What a row holds at its right: its words' characters at most and a
/// word character's width in px.
const WORDS: usize = 20;
const WORD_PX: f64 = 5.7;

/// A part's row in its machine's frame: its name and only what is notable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The part's name; what it is where its name is the machine's (`video
    /// · obs`); a service's app and version, as its box's name line.
    pub label: String,
    /// Its trouble's words, else what is notable while it is fine (`PTP
    /// GM`, `out 8 bpp`, `offline`, `1 source offline`); empty for none.
    pub words: String,
    /// The words' colour: warn or bad for trouble, else none.
    pub state: State,
    /// Its sources left out of the drawing (#255), how many: said in its
    /// words, after its trouble when it has some.
    pub hidden: usize,
}

/// A part as the page names it: a rig service by its app and version (its
/// box's name line; its id is an address), every other part by its name.
pub fn part_name(n: &Node) -> &str {
    match n.kind {
        NodeKind::Service if !n.lines[0].is_empty() => &n.lines[0],
        _ => &n.name,
    }
}

/// A row's words as drawn, in their room (the name beside them keeps six
/// characters): its trouble is cut before its sources left out, so that
/// mark stays whole. The row's hover says them all.
pub fn said(row: &Row) -> String {
    let mark = match row.hidden {
        0 => String::new(),
        k => format!(" +{k} off"),
    };
    match row.words.strip_suffix(&mark) {
        Some(trouble) if !mark.is_empty() => {
            let room = WORDS.saturating_sub(mark.chars().count()).max(2);
            format!("{}{mark}", short(trouble, room))
        }
        _ => short(&row.words, WORDS),
    }
}

/// Row `i` of its machine in `g`.
pub fn row(g: &Graph, i: usize) -> Row {
    let n = &g.nodes[i];
    let machine = machine_of(g, i).map(|m| g.nodes[m].name.as_str());
    // The part that carries the machine's name says what it is instead.
    let label =
        if machine.is_some_and(|m| m.eq_ignore_ascii_case(&n.name)) && !n.lines[0].is_empty() {
            n.lines[0].clone()
        } else {
            part_name(n).to_owned()
        };
    let hidden = n.hidden_sources.len();
    let (state, trouble) = rows::row_state(g, i);
    if state >= State::Warn {
        return Row {
            label,
            // Its sources left out stay said (their lines are not drawn).
            words: match hidden {
                0 => trouble,
                k => format!("{trouble} +{k} off"),
            },
            state,
            hidden,
        };
    }
    let words = match n.kind {
        _ if hidden > 0 => show::hidden_words(hidden),
        NodeKind::Missing => "offline".to_owned(),
        // Switched off (contract v2, #260): said, dimmed, a hollow dot.
        _ if n.off && n.service().is_some() => "off".to_owned(),
        _ => n
            .out
            .as_ref()
            .map(|o| o.0.clone())
            .or_else(|| {
                n.badge
                    .as_ref()
                    .filter(|b| b.0 == "PTP GM")
                    .map(|b| b.0.clone())
            })
            .unwrap_or_default(),
    };
    Row {
        label,
        words,
        state: State::Ok,
        hidden,
    }
}

/// A machine's head or one of its rows as SVG (#260; #280's look), at
/// `r`: box `i` of `g`. `marks` are the class words every box carries (its
/// own trouble, chosen or an end of what is, calm, found), `data` the
/// attributes the page reads off every box (its place, the name a drag
/// moves, what a click chooses).
pub(super) fn svg(g: &Graph, i: usize, r: Rect, marks: &str, data: &str) -> String {
    let n = &g.nodes[i];
    if n.kind == NodeKind::Machine {
        return head(g, i, r, marks, data);
    }
    let m = machine_of(g, i).or_else(|| rows::framed(g, i));
    let entry = m.and_then(|m| rows::entries(g, m).into_iter().find(|e| e.node == i));
    let sub = entry.as_ref().is_some_and(|e| e.sub);
    // A row: its dot, its name (a service's app, then its version
    // muted), its word at the right; its lines of words under it. A
    // click chooses the part, a drag moves its machine.
    let row = row(g, i);
    let (word, state) = rows::row_word(g, i);
    let kind = match n.kind {
        NodeKind::Missing => " missing",
        NodeKind::Video => " video",
        NodeKind::Service => " service",
        NodeKind::Leg => " leg",
        _ => "",
    };
    let service = n
        .service()
        .map_or_else(String::new, |id| format!(r#" data-service="{}""#, esc(id)));
    // Grey only off or not answering, always with its word (#280).
    let dot = if n.unreachable || n.off || n.kind == NodeKind::Missing {
        "off"
    } else {
        match state {
            State::Warn | State::Bad => state.class(),
            State::Ok => "ok",
            State::Unknown => "off",
        }
    };
    let (name, version) = label(g, i, &row.label, sub);
    // What stands at the right: its word, or a Dante device's channels
    // (left out when the name needs their room: its hover says them); a
    // mark for its sources left out (#255) stays.
    let char_px = if sub { SUB_CHAR_PX } else { NAME_CHAR_PX };
    let fits = |right: &str| {
        let words = match right.chars().count().min(WORDS) {
            0 => 0.0,
            w => w as f64 * WORD_PX + 8.0,
        };
        ((r.w - 32.0 - words) / char_px) as usize
    };
    let right = match n.kind {
        // A Dante device or a leg's own box in trouble: its words are the
        // line under it; with no line to say it, its state's word stays.
        NodeKind::Device | NodeKind::Leg
            if state >= State::Warn && entry.as_ref().is_some_and(|e| !e.under.is_empty()) =>
        {
            String::new()
        }
        NodeKind::Device if word.is_empty() => {
            let ch: Vec<String> = [(n.rx, "RX"), (n.tx, "TX")]
                .into_iter()
                .filter(|(k, _)| *k > 0)
                .map(|(k, w)| format!("{k} {w}"))
                .collect();
            let ch = ch.join(" · ");
            if name.chars().count() <= fits(&ch) {
                ch
            } else {
                String::new()
            }
        }
        _ => word.clone(),
    };
    let right = match row.hidden {
        0 => right,
        k if right.is_empty() => format!("+{k} off"),
        k => format!("{right} +{k} off"),
    };
    let tone = match (dot, state) {
        // Off, offline or not answering while the event needs it (#294):
        // its word in red, its dot still hollow.
        _ if !n.ready.is_empty() => " bad",
        ("off", _) => " off",
        (_, State::Warn | State::Bad) => {
            if state == State::Warn {
                " warn"
            } else {
                " bad"
            }
        }
        (_, State::Ok)
            if !right.is_empty() && matches!(n.kind, NodeKind::Service | NodeKind::Video) =>
        {
            " ok"
        }
        _ => "",
    };
    let right_x = r.x + r.w - 8.0;
    let mid = r.y + r.h / 2.0;
    let base = mid + 4.0;
    let testid = if row.hidden > 0 {
        format!(
            r#" data-testid="map-node-hidden" data-count="{}""#,
            row.hidden
        )
    } else {
        r#" data-testid="map-row-words""#.to_owned()
    };
    let hidden_hover = if row.hidden > 0 {
        format!(
            "<title>{}</title>",
            esc(&show::hidden_hover(&n.hidden_sources))
        )
    } else {
        String::new()
    };
    let right_svg = if right.is_empty() {
        String::new()
    } else {
        format!(
            r#"<text class="badge{tone}"{testid} x="{right_x:.1}" y="{base:.1}" text-anchor="end">{hidden_hover}{}</text>"#,
            esc(&said(&Row {
                words: right.clone(),
                ..row.clone()
            }))
        )
    };
    // The name takes what the word leaves.
    let name_room = fits(&right).max(6);
    let shown = short(&name, name_room);
    let version_svg = match version {
        Some(v) if shown.chars().count() + 1 + v.chars().count() <= name_room => {
            format!(r#"<tspan class="ver"> {}</tspan>"#, esc(&v))
        }
        _ => String::new(),
    };
    // Its lines of words, inside the row (dimmed with it); cut to the
    // frame's width, the row's hover says them whole.
    let unders: Vec<&rows::Under> = entry.iter().flat_map(|e| e.under.iter()).collect();
    let under_room = (((r.w - 32.0) / UNDER_CHAR_PX) as usize).max(8);
    let mut under = String::new();
    for (k, u) in unders.iter().enumerate() {
        let y = r.y + r.h + k as f64 * rows::UNDER_H + 10.0;
        under.push_str(&format!(
            r#"<text class="why {}" data-testid="map-row-why" x="{:.1}" y="{y:.1}">{}</text>"#,
            u.state.class(),
            r.x + 24.0,
            esc(&short(&u.text, under_room))
        ));
    }
    let hover: Vec<&str> = [n.name.as_str(), n.lines[0].as_str(), row.words.as_str()]
        .into_iter()
        .chain(
            unders
                .iter()
                .map(|u| u.text.as_str())
                .filter(|t| !row.words.contains(t)),
        )
        .filter(|t| !t.is_empty())
        .collect();
    format!(
        r#"<g class="node{kind} row{}{marks}{}" data-testid="map-node" data-node="{}"{service}{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}"/><path class="sep" d="M{:.1},{:.1} h{:.0}"/><circle class="dot {dot}" cx="{:.1}" cy="{mid:.1}" r="{}"/><text class="name" x="{:.1}" y="{base:.1}">{}{version_svg}</text>{right_svg}{under}</g>"#,
        if sub { " sub" } else { "" },
        if n.off { " off" } else { "" },
        esc(&n.name),
        esc(&crate::lamps::with_hover(
            n,
            crate::resend::with_hover(n, hover.join(" · "))
        )),
        r.x,
        r.y,
        r.w,
        r.h,
        r.x + 1.0,
        r.y,
        r.w - 2.0,
        r.x + 13.0,
        if sub { 3.0 } else { 3.5 },
        r.x + 24.0,
        esc(&shown),
    )
}

/// A character's width in a line of words under a row (10.5 px); the
/// row's hover says the line whole.
const UNDER_CHAR_PX: f64 = 5.6;
/// A name character's width in a row (12 px) and in a part's row under
/// its service (11 px).
const NAME_CHAR_PX: f64 = 6.6;
const SUB_CHAR_PX: f64 = 6.0;
/// A character's width in the head's name (13 px bold) and in its word
/// (12 px bold).
const HEAD_CHAR_PX: f64 = 7.8;
const SUM_CHAR_PX: f64 = 7.0;

/// A row's name and its version (muted, after it): a service by its app
/// and version, a video node by its kind (`obs`), with the version of the
/// service that is the same program (#259), a Dante device under its
/// service as `Dante <name>`, every other part by its name.
fn label(g: &Graph, i: usize, label: &str, sub: bool) -> (String, Option<String>) {
    let n = &g.nodes[i];
    match n.kind {
        NodeKind::Service => match (&n.app, n.lines[0].split_once(' ')) {
            (Some(app), Some((_, v))) if n.lines[0].starts_with(app.as_str()) => {
                (app.clone(), Some(v.to_owned()))
            }
            _ => (label.to_owned(), None),
        },
        NodeKind::Video => {
            let kind = label.strip_prefix("video · ");
            match (&n.program, kind) {
                (Some(p), Some(_)) => (p.app.clone(), p.version.clone()),
                (Some(p), None) => (label.to_owned(), p.version.clone()),
                (None, kind) => (kind.unwrap_or(label).to_owned(), None),
            }
        }
        // Its dstack version muted after it (#277).
        NodeKind::Device | NodeKind::Missing if sub => {
            (format!("Dante {}", n.name), n.dstack.clone())
        }
        NodeKind::Device => (label.to_owned(), n.dstack.clone()),
        _ => (label.to_owned(), None),
    }
}

/// A machine's head (#280): its name, what it says at the right (`ok`, `N
/// problems`, `not answering`), its addresses under them, and its notes
/// at the frame's foot. A click on it chooses the machine.
fn head(g: &Graph, i: usize, r: Rect, marks: &str, data: &str) -> String {
    let n = &g.nodes[i];
    let unnamed = unnamed(n);
    let (sum, tone) = rows::summary(g, i);
    let notes = rows::notes(g, i);
    let mut foot = String::new();
    let mut y = r.y + r.h - 5.0 - notes.iter().map(rows::Note::height).sum::<f64>();
    for note in &notes {
        foot.push_str(&format!(
            r#"<g data-testid="map-machine-note"><path class="sep" d="M{:.1},{y:.1} h{:.0}"/><circle class="dot {c}" cx="{:.1}" cy="{:.1}" r="3.5"/><text class="name" x="{:.1}" y="{:.1}">{}</text><text class="badge {c}" x="{:.1}" y="{:.1}" text-anchor="end">{}</text><text class="why {c}" x="{:.1}" y="{:.1}">{}</text></g>"#,
            r.x + 1.0,
            r.w - 2.0,
            r.x + 13.0,
            y + rows::ROW_H / 2.0,
            r.x + 24.0,
            y + rows::ROW_H / 2.0 + 4.0,
            esc(note.title),
            r.x + r.w - 8.0,
            y + rows::ROW_H / 2.0 + 4.0,
            esc(note.word),
            r.x + 24.0,
            y + rows::ROW_H + 10.0,
            esc(&short(note.why, (((r.w - 32.0) / UNDER_CHAR_PX) as usize).max(8))),
            c = note.state.class(),
        ));
        y += note.height();
    }
    format!(
        r#"<g class="node machine{marks}" data-testid="map-node" data-node="{}" data-machine="{}"{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/><text class="name{}" x="{:.1}" y="{:.1}">{}</text><text class="sum {tone}" data-testid="map-machine-sum" x="{:.1}" y="{:.1}" text-anchor="end">{}</text><text class="addr" x="{:.1}" y="{:.1}">{}</text>{foot}</g>"#,
        esc(&n.name),
        esc(&n.name),
        esc(&format!(
            "{} · {}{}",
            n.name,
            if unnamed { &n.lines[1] } else { &n.lines[0] },
            notes
                .iter()
                .map(|x| format!(" · {} {}: {}", x.title, x.word, x.why))
                .collect::<String>()
        )),
        r.x,
        r.y,
        r.w,
        r.h,
        if unnamed { " unnamed" } else { "" },
        r.x + 12.0,
        r.y + 19.0,
        // The name takes what the word beside it leaves.
        esc(&short(
            &n.name,
            (((r.w - 28.0 - sum.chars().count() as f64 * SUM_CHAR_PX) / HEAD_CHAR_PX) as usize)
                .max(8)
        )),
        r.x + r.w - 10.0,
        r.y + 19.0,
        esc(&sum),
        r.x + 12.0,
        r.y + 33.0,
        esc(&short(&n.lines[0], 36)),
    )
}

/// What a change of one part's join would make of the machine it stands
/// in now, asked of the grouping itself (`g.parts` and the joins).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The machine's name now.
    pub was: String,
    /// Its rows now, in their order.
    pub rows: Vec<String>,
    /// The machines those rows stand in after the change, each with its
    /// name and its rows (a row in no machine then is in none of them).
    pub after: Vec<(String, Vec<String>)>,
    /// A machine still goes by `was` after the change.
    pub kept: bool,
}

/// [`Change`] for `part` joined to `to` (`None`: its join taken out), the
/// joins being `joins` now; `None` when the part stands in no machine.
pub fn after_join(
    g: &Graph,
    joins: &[MachineJoin],
    part: &str,
    to: Option<&str>,
) -> Option<Change> {
    let parts = &g.parts;
    let names =
        |all: &[usize]| -> Vec<String> { all.iter().map(|&i| parts[i].name.clone()).collect() };
    let before = group(parts, joins);
    let machine = before.iter().find(|m| {
        m.parts
            .iter()
            .any(|&i| parts[i].name.eq_ignore_ascii_case(part))
    })?;
    let then = group(parts, &joins_after(joins, part, to));
    Some(Change {
        was: machine.name.clone(),
        rows: names(&machine.parts),
        after: then
            .iter()
            .filter(|m| m.parts.iter().any(|i| machine.parts.contains(i)))
            .map(|m| (m.name.clone(), names(&m.parts)))
            .collect(),
        kept: then
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(&machine.name)),
    })
}

/// The joins as they are after `part` is joined to `to` (`None`: its join
/// taken out).
fn joins_after(joins: &[MachineJoin], part: &str, to: Option<&str>) -> Vec<MachineJoin> {
    let mut then: Vec<MachineJoin> = joins
        .iter()
        .filter(|j| !j.part.eq_ignore_ascii_case(part))
        .cloned()
        .collect();
    then.extend(to.map(|to| MachineJoin {
        part: part.to_owned(),
        machine: to.to_owned(),
    }));
    then
}

/// The name the machine `part` stands in has now, when `part`'s join to
/// `name` names that machine anew: sent with the join, so its place
/// follows. That is when, after the join, one machine of exactly its rows
/// is called `name` (nothing joined in, nothing left: joined to what is
/// there, that one's place stands); no other join is in play (none of
/// another row, none of any other part to `name`); and the name it has is
/// none of its rows' own (its address, or this part's join so far: a
/// video node's place stays the node's).
pub fn named_anew_by(g: &Graph, joins: &[MachineJoin], part: &str, name: &str) -> Option<String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let c = after_join(g, joins, part, Some(name))?;
    let row = |x: &str| c.rows.iter().any(|r| same(r, x));
    let only = !joins
        .iter()
        .any(|j| !same(&j.part, part) && (same(&j.machine, name) || row(&j.part)));
    let whole = matches!(c.after.as_slice(), [(now, rows)]
        if same(now, name) && rows.len() == c.rows.len() && rows.iter().all(|r| row(r)));
    (!same(&c.was, name) && !row(&c.was) && only && whole).then_some(c.was)
}

/// The machine `part` stands in, when taking `part`'s join out takes that
/// machine's name off: it is then asked as the name taken off (every row,
/// the name it had), so its place stays with a part (the row that carries
/// the name, else the first row). That is when the join is to the
/// machine's name and is the last one to it (a part off the Map may carry
/// it too), no other row has a join, no box outside the machine keeps that
/// name's place (`machines::goes_by`, the one rule: a part named so alone,
/// or in a machine that reads its place under that name), and after it no
/// machine goes by that name while its other rows are still one machine,
/// or while none of its rows stands in a machine any more (a machine of one
/// part by its join, #260, with what hangs from it).
pub fn unnamed_by_out(g: &Graph, joins: &[MachineJoin], part: &str) -> Option<Change> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mine = joins.iter().find(|j| same(&j.part, part))?;
    let c = after_join(g, joins, part, None)?;
    let row = |x: &str| c.rows.iter().any(|r| same(r, x));
    let last = !joins
        .iter()
        .any(|j| !same(&j.part, part) && (same(&j.machine, &c.was) || row(&j.part)));
    let machines = group(&g.parts, joins);
    let went = went_by(&g.parts, joins, &machines);
    let placed = |n: &str| g.places.iter().any(|(d, _)| same(d, n));
    let k = g.parts.iter().position(|p| same(&p.name, part))?;
    let here = machines.iter().position(|m| m.parts.contains(&k));
    let foreign = goes_by(&g.parts, &machines, &went, &placed, &c.was, here);
    let others = |rows: &[String]| rows.iter().filter(|r| !same(r, part) && row(r)).count();
    let together = c.after.is_empty()
        || matches!(c.after.as_slice(), [(_, rows)] if others(rows) == others(&c.rows));
    (same(&mine.machine, &c.was) && last && !foreign && !c.kept && together).then_some(c)
}

/// The name the machine `part` stands in has now, when `part`'s join to its
/// own name (`name`, case aside) leaves none of its rows in a machine: the
/// same as its take-out ([`unnamed_by_out`]), so the join carries that name
/// (`was`) and the place kept under it goes to the part's own name. None
/// when a row carries that name (its place is that row's own).
pub fn unnamed_by_own_name(
    g: &Graph,
    joins: &[MachineJoin],
    part: &str,
    name: &str,
) -> Option<String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if !same(part, name) {
        return None;
    }
    unnamed_by_out(g, joins, part)?;
    let c = after_join(g, joins, part, Some(name))?;
    (c.after.is_empty() && !c.rows.iter().any(|r| same(r, &c.was))).then_some(c.was)
}

/// The name whose stored place the machine `part` stands in stands by
/// (`Node.went_by`, a machine its services name, #260) that `part`'s join
/// to `to` (its take-out: `None`) gives up: the part stays in the machine
/// of its services' word, and after the change no box goes by that name as
/// its own (`machines::goes_by` outside that machine: a machine called so,
/// a part named so alone or in a machine that reads that place) and no
/// machine holding any of its rows went by it
/// (their last join to the name gone). A part that leaves gives nothing up, alone
/// or with the rows tied to it: what it leaves, or what it goes on to,
/// keeps the name (all the rows are read, never the one). The request then
/// carries it as the name the machine had (`was`), and the server moves
/// the place along (to the word on a join; to the part on a take-out, where
/// a row before it with a place of its own from before would still stand
/// first) inside the operator's confirmed, logged change. It moves no other
/// part on the Map (`Store::set_machine_on`): a box outside the machine
/// still joined to the name keeps its join. `None` when nothing is given
/// up: the machine has a place of its own or stands by a part's, or the
/// part stands in no machine its services name.
pub fn place_given_up_by(
    g: &Graph,
    joins: &[MachineJoin],
    part: &str,
    to: Option<&str>,
) -> Option<String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let m = (0..g.nodes.len())
        .filter(|&i| same(&g.nodes[i].name, part))
        .find_map(|i| machine_of(g, i))?;
    let name = g.nodes[m].went_by.as_deref()?;
    if !same(&super::placed_as(g, &g.nodes[m].name), name) {
        return None;
    }
    let at = |n: &str| g.parts.iter().position(|p| same(&p.name, n));
    let k = at(part)?;
    let rows: Vec<usize> = rows_of(g, m)
        .into_iter()
        .filter_map(|r| at(&g.nodes[r].name))
        .collect();
    let then = joins_after(joins, part, to);
    let machines = group(&g.parts, &then);
    let went = went_by(&g.parts, &then, &machines);
    let holding = |i: usize| machines.iter().position(|x| x.parts.contains(&i));
    if !same(&machines[holding(k)?].name, &g.nodes[m].name) {
        return None;
    }
    // Who reads the place under the name after the change: a box that goes
    // by it as its own (`goes_by`, outside the word's machine the part
    // stays in), or the machine of these rows by the name it went by.
    let placed = |n: &str| g.places.iter().any(|(d, _)| d.eq_ignore_ascii_case(n));
    let owned = goes_by(&g.parts, &machines, &went, &placed, name, holding(k));
    let read = rows
        .iter()
        .filter_map(|&i| holding(i))
        .any(|x| went[x].as_deref().is_some_and(|w| same(w, name)));
    (!owned && !read).then(|| name.to_owned())
}

/// The machine the part named `part` stands in on the Map, if any.
pub fn standing_in<'a>(g: &'a Graph, part: &str) -> Option<&'a str> {
    (0..g.nodes.len())
        .filter(|&i| g.nodes[i].name.eq_ignore_ascii_case(part))
        .find_map(|i| machine_of(g, i))
        .map(|m| g.nodes[m].name.as_str())
}

#[cfg(test)]
mod drawn;
#[cfg(test)]
mod joins;
#[cfg(test)]
mod placed;
#[cfg(test)]
mod program;
pub mod rows;
#[cfg(test)]
mod tests;
