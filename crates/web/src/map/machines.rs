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
use dcontroller_api::service::{MACHINE_APP, Service};
use dcontroller_api::{Devices, MachineJoin, VideoReport};

use super::text::{NAME_H, NAME_PX, ROW_PX, SMALL_H, SMALL_PX, plain_width, width, wrap};
use super::views::{machine_node_of, machine_of, rows_of};
use super::{Edge, Graph, Node, NodeKind, Rect, State, esc};

/// The second line of a machine with no name of its own: it carries its
/// shared address until the operator names it.
pub const NO_NAME: &str = "no name set";

/// A machine's frame (#280): its head (its name), its rows (each with its
/// lines of words), its notes, and the room under the last.
const HEAD_TOP: f64 = 9.0;
const HEAD_END: f64 = 6.0;
pub use rows::ROW_H;
const PAD_H: f64 = 7.0;
/// How far a part stands in under its service.
pub const SUB_X: f64 = 14.0;
/// Where a row's words start: after its dot; the room at its right.
const ROW_X: f64 = 26.0;
const ROW_END: f64 = 10.0;

/// A machine's name in lines, in a frame `w` wide.
fn head_names(n: &Node, w: f64) -> Vec<String> {
    wrap(n.title.as_deref().unwrap_or(&n.name), w - 24.0, NAME_PX)
}

/// `text` in small lines of at most `room`: its parts (` · `: a name, an
/// address) on a line each where they are too long for one.
fn small(text: &str, room: f64) -> Vec<String> {
    if plain_width(text) <= room {
        return vec![text.to_owned()];
    }
    text.split(" · ")
        .flat_map(|p| wrap(p, room, SMALL_PX))
        .collect()
}

/// Under a box's name, `w` wide (#345, owner 25.12.2026): the lines of its
/// address, then those of each of its own pages (a machine's: one with no
/// row).
fn reached(n: &Node, w: f64) -> (Vec<String>, Vec<Link>) {
    let room = w - 24.0;
    let at = n.at.iter().flat_map(|l| small(l, room)).collect();
    (at, links(n, room))
}

/// How high [`reached_svg`] is.
pub(super) fn reached_height(n: &Node, w: f64) -> f64 {
    let (at, pages) = reached(n, w);
    (at.len() + lines_of(&pages)) as f64 * SMALL_H
}

/// What is under a box's name as SVG at `x`, its top at `y`.
pub(super) fn reached_svg(n: &Node, w: f64, x: f64, y: f64) -> String {
    let (at, pages) = reached(n, w);
    let mut out = String::new();
    let mut y = y + 11.0;
    for t in &at {
        out.push_str(&format!(
            r#"<text class="at" data-testid="map-node-at" x="{x:.1}" y="{y:.1}">{}</text>"#,
            esc(t)
        ));
        y += SMALL_H;
    }
    out + &links_svg(&pages, x, y)
}

/// A web page's address, opening it in a tab of its own: what it is where
/// its row does not say it, then the address as it is typed, in the lines
/// it takes.
struct Link {
    url: String,
    lines: Vec<String>,
}

/// Box `n`'s published pages in lines of at most `room`.
fn links(n: &Node, room: f64) -> Vec<Link> {
    n.pages
        .iter()
        .filter(|p| !p.url.is_empty())
        .map(|p| Link {
            url: p.url.clone(),
            lines: match p.name.as_str() {
                "" => small(p.words(), room),
                name => small(&format!("{name} · {}", p.words()), room),
            },
        })
        .collect()
}

fn lines_of(links: &[Link]) -> usize {
    links.iter().map(|l| l.lines.len()).sum()
}

/// `links` one under another at `x`, the first line's foot at `y`.
fn links_svg(links: &[Link], x: f64, mut y: f64) -> String {
    let mut out = String::new();
    for l in links {
        let url = esc(&l.url);
        out.push_str(&format!(
            r#"<a href="{url}" target="_blank" rel="noopener noreferrer" draggable="false" data-testid="map-page"><title>{url}</title>"#
        ));
        for t in &l.lines {
            out.push_str(&format!(
                r#"<text class="page" x="{x:.1}" y="{y:.1}">{}</text>"#,
                esc(t)
            ));
            y += SMALL_H;
        }
        out.push_str("</a>");
    }
    out
}

/// How high a frame's head is.
pub(super) fn head_height(n: &Node, w: f64) -> f64 {
    HEAD_TOP + head_names(n, w).len() as f64 * NAME_H + reached_height(n, w) + HEAD_END
}

/// Machine `m`'s frame at (`x`, `y`), `w` wide, and each row's box with
/// its rect: its name's lines, where its lines end, at least `least` high
/// (a row many lines end at gets the room for their arrows, #345); a part
/// under its service stands in by [`SUB_X`]. The row's words are under its
/// name, inside that room where it has some (#385).
pub(super) fn frame(
    g: &Graph,
    m: usize,
    (x, y): (f64, f64),
    w: f64,
    least: &dyn Fn(usize) -> f64,
) -> (Rect, Vec<(usize, Rect)>) {
    let mut at = y + head_height(&g.nodes[m], w);
    let mut each = Vec::new();
    for e in rows::entries(g, m) {
        let dx = if e.sub { SUB_X } else { 0.0 };
        let face = face(g, m, &e, w - dx);
        let h = face.text_height().max(least(e.node));
        each.push((
            e.node,
            Rect {
                x: x + dx,
                y: at,
                w: w - dx,
                h,
            },
        ));
        at += h.max(face.text_height() + face.under_height());
    }
    at += rows::notes(g, m)
        .iter()
        .map(|n| note_height(n, w))
        .sum::<f64>();
    let h = at + PAD_H - y;
    (Rect { x, y, w, h }, each)
}

/// How high a machine's note is: its title and its why, whole.
fn note_height(note: &rows::Note, w: f64) -> f64 {
    ROW_H + wrap(note.why, w - ROW_X - ROW_END, SMALL_PX).len() as f64 * SMALL_H
}

/// What a row shows (#345): its name in lines, at its right a word only
/// when no line under it says it, and each thing wrong with it whole.
struct Face {
    names: Vec<String>,
    right: String,
    /// Its state, what it says, in the lines it takes.
    under: Vec<(State, Vec<String>)>,
    /// Its web pages, the first lines under its name.
    pages: Vec<Link>,
}

impl Face {
    /// Its name's lines.
    fn text_height(&self) -> f64 {
        ROW_H + (self.names.len() - 1) as f64 * SMALL_H
    }

    fn under_height(&self) -> f64 {
        let lines: usize = self.under.iter().map(|u| u.1.len()).sum();
        let lines = lines + lines_of(&self.pages);
        if lines == 0 {
            0.0
        } else {
            lines as f64 * SMALL_H + 4.0
        }
    }
}

/// Row `e` of machine `m`, `w` wide.
fn face(g: &Graph, m: usize, e: &rows::Entry, w: f64) -> Face {
    let n = &g.nodes[e.node];
    let (word, state) = rows::row_word(g, e.node);
    let under: Vec<(State, Vec<String>)> = e
        .under
        .iter()
        // What is fine is not said (#345): the hover and the panel do.
        .filter(|u| u.state != State::Ok)
        .map(|u| (u.state, wrap(&u.text, w - ROW_X - ROW_END, SMALL_PX)))
        .collect();
    let gone = n.unreachable || n.off || n.gone || n.kind == NodeKind::Missing;
    let said = under.iter().any(|u| u.0 >= State::Warn);
    // A service whose status names no health it knows: said so.
    let unknown = n.kind == NodeKind::Service && state == State::Unknown;
    let right = if gone || unknown || (state >= State::Warn && !said) {
        word
    } else if n.badge.as_ref().is_some_and(|b| b.0 == "PTP GM") {
        "clock".to_owned()
    } else {
        n.sends.clone()
    };
    let taken = match right.as_str() {
        "" => 0.0,
        word => width(word, SMALL_PX) + 8.0,
    };
    let label = label(g, m, e.node);
    let room = w - ROW_X - ROW_END - taken;
    Face {
        names: wrap(&label, room, ROW_PX),
        pages: links(n, w - ROW_X - ROW_END),
        right,
        under,
    }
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

/// The machine that has the address (or host name) of `node`, `host:port`.
pub fn at<'a>(g: &'a Graph, node: &str) -> Option<&'a str> {
    let host = node.rsplit_once(':').map_or(node, |(h, _)| h);
    g.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine)
        .find(|n| {
            n.lines[0]
                .split(|c: char| c == ',' || c.is_whitespace())
                .any(|a| a == host)
        })
        .map(|n| n.name.as_str())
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
                    parts: rows.iter().map(|r| r.name.clone()).collect(),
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
    let mut out = ends_at_pcs(&Graph {
        nodes,
        edges,
        places: g.places.clone(),
        sites: g.sites.clone(),
        parts,
    });
    // What each frame says of its services' legs, on the whole graph.
    rows::settle(&mut out);
    out
}

/// `g` with each leg to a port of another PC ending at that PC (#385:
/// presenter's LED wall is Arena at `resolume-snv.lan:8090`, no service of
/// the rig), found by its name or its address; the leg's own small box
/// goes. A port of the service's own PC, or of one the Map does not have,
/// keeps its box.
fn ends_at_pcs(g: &Graph) -> Graph {
    let pc = |i: usize| -> Option<usize> {
        let n = &g.nodes[i];
        let (host, port) = n.name.rsplit_once(':')?;
        if n.kind != NodeKind::Leg || port.parse::<u16>().is_err() {
            return None;
        }
        let short = host.split('.').next().unwrap_or(host);
        let m = at(g, &n.name)
            .and_then(|m| machine_node_of(g, m))
            .or_else(|| machine_node_of(g, short))?;
        (n.of.and_then(|s| machine_of(g, s)) != Some(m)).then_some(m)
    };
    let to: Vec<Option<usize>> = (0..g.nodes.len()).map(pc).collect();
    let mut out = g.clone();
    for e in &mut out.edges {
        e.to = to[e.to].unwrap_or(e.to);
    }
    let keep: Vec<bool> = to.iter().map(Option::is_none).collect();
    super::views::sub(&out, &keep, |_| true)
}

/// The name machine `m` went by before its services named it (`went`,
/// from `machines::went_by`), whose stored place it stands in while its own
/// name has none (`places::placed_at`). Only one box stands by a name's
/// place: none while another box keeps that name's place
/// (`machines::goes_by`: a machine called so, a part named so alone or in
/// a machine that reads its place under that name; a box that is no part,
/// a leg's or an ASIO side's, reads no place of its own and counts for
/// nothing), and a name two machines went by stays with the first (so a
/// place taken away, `placed_under`, touches one machine). `placed` says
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

/// A part's row in its machine's frame: its name and only what is notable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The part's name; what it is where its name is the machine's (`video
    /// · obs`); a service's app and version, as its box's name line.
    pub label: String,
    /// Its trouble's words, else what is notable while it is fine (`PTP
    /// GM`, `out 8 bpp`, `offline`); empty for none.
    pub words: String,
    /// The words' colour: warn or bad for trouble, else none.
    pub state: State,
}

/// A part as the page names it: a rig service by its app and version (its
/// box's name line; its id is an address), every other part by its name.
pub fn part_name(n: &Node) -> &str {
    match n.kind {
        NodeKind::Service if !n.lines[0].is_empty() => &n.lines[0],
        _ => &n.name,
    }
}

/// A PC's service by its app; one that has never answered by its port.
pub(super) fn app_name(n: &Node) -> String {
    match (&n.app, n.name.rsplit_once(':')) {
        (Some(app), _) => app.clone(),
        (None, Some((_, port))) => format!("port {port}"),
        (None, None) => n.name.clone(),
    }
}

/// The service a PC's own word (its machine service's one problem,
/// `<app>: …`) is about, and what it says of it; `None` for any other box,
/// and for a PC that says more than one thing.
pub(super) fn about(n: &Node) -> Option<(&str, &str)> {
    let speaks = n.app.as_deref() == Some(MACHINE_APP)
        && n.problems.is_empty()
        && n.health.is_some_and(|h| h >= State::Warn);
    speaks
        .then(|| n.lines[1].split_once(": "))
        .flatten()
        .filter(|(app, _)| !app.contains(' '))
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
    let (state, trouble) = rows::row_state(g, i);
    if state >= State::Warn {
        return Row {
            label,
            words: trouble,
            state,
        };
    }
    let words = match n.kind {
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
    let Some(m) = machine_of(g, i).or_else(|| rows::framed(g, i)) else {
        return String::new();
    };
    let Some(entry) = rows::entries(g, m).into_iter().find(|e| e.node == i) else {
        return String::new();
    };
    // A row: its dot, its name, a word at its right only when no line
    // under it says it; what is wrong with it under it, whole (#345). A
    // click chooses the part, a drag moves its machine.
    let face = face(g, m, &entry, r.w);
    let (_, state) = rows::row_word(g, i);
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
    let dot = if n.unreachable || n.off || n.gone || n.kind == NodeKind::Missing {
        "off"
    } else {
        match state {
            State::Warn | State::Bad => state.class(),
            State::Ok => "ok",
            State::Unknown => "off",
        }
    };
    let tone = match (dot, state) {
        // The quality a camera sends is no trouble (#381).
        _ if !n.sends.is_empty() && face.right == n.sends => "",
        // Off, offline or not answering while the event needs it (#294):
        // its word in red, its dot still hollow.
        _ if !n.ready.is_empty() => " bad",
        ("off", _) => " off",
        (_, State::Warn) => " warn",
        (_, State::Bad) => " bad",
        _ => "",
    };
    // Its name and what is under it are one block, in the middle of a row
    // made higher by its lines (#385).
    let text_h = face.text_height();
    let top = r.y + ((r.h - text_h - face.under_height()) / 2.0).max(0.0);
    let base = top + ROW_H / 2.0 + 5.0;
    let x = r.x + ROW_X;
    let right = if face.right.is_empty() {
        String::new()
    } else {
        format!(
            r#"<text class="badge{tone}" data-testid="map-row-words" x="{:.1}" y="{base:.1}" text-anchor="end">{}</text>"#,
            r.x + r.w - ROW_END,
            esc(&face.right)
        )
    };
    let names: String = face
        .names
        .iter()
        .enumerate()
        .map(|(k, t)| {
            format!(
                r#"<text class="name" x="{x:.1}" y="{:.1}">{}</text>"#,
                base + k as f64 * SMALL_H,
                esc(t)
            )
        })
        .collect();
    let mut under = String::new();
    let mut y = top + text_h + SMALL_H - 5.0;
    under.push_str(&links_svg(&face.pages, x, y));
    y += lines_of(&face.pages) as f64 * SMALL_H;
    for (state, lines) in &face.under {
        under.push_str(&format!(
            r#"<text class="why {}" data-testid="map-row-why" x="{x:.1}" y="{y:.1}">{}</text>"#,
            state.class(),
            spans(x, lines)
        ));
        y += lines.len() as f64 * SMALL_H;
    }
    let hover = row_hover(g, i, &entry);
    format!(
        r#"<g class="node{kind} row{}{marks}{}" data-testid="map-node" data-node="{}"{service}{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}"/><path class="sep" d="M{:.1},{:.1} h{:.0}"/><circle class="dot {dot}" cx="{:.1}" cy="{:.1}" r="4"/>{names}{right}{under}</g>"#,
        if entry.sub { " sub" } else { "" },
        match (n.off, n.gone) {
            (true, _) => " off",
            (_, true) => " missing",
            _ => "",
        },
        esc(&n.name),
        esc(&hover),
        r.x,
        r.y,
        r.w,
        r.h,
        r.x + 1.0,
        r.y,
        r.w - 2.0,
        r.x + 14.0,
        base - 5.0,
    )
}

/// A text's lines as one text: each under the other at `x`, a space
/// between two as it is read.
pub(super) fn spans(x: f64, lines: &[String]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let dy = if k == 0 { 0.0 } else { SMALL_H };
            let space = if k + 1 < lines.len() { " " } else { "" };
            format!(
                r#"<tspan x="{x:.1}" dy="{dy:.0}">{}{space}</tspan>"#,
                esc(t)
            )
        })
        .collect()
}

/// A row's hover: its whole name, what it is, its version, its words and
/// its lines, the fine ones too.
fn row_hover(g: &Graph, i: usize, entry: &rows::Entry) -> String {
    let n = &g.nodes[i];
    let row = row(g, i);
    let sends = match n.sends.as_str() {
        "" => String::new(),
        q => format!("JPEG XS {q}"),
    };
    let version = n
        .program
        .as_ref()
        .and_then(|p| p.version.clone())
        .or_else(|| n.dstack.clone())
        .unwrap_or_default();
    let hover: Vec<&str> = [
        n.name.as_str(),
        n.lines[0].as_str(),
        version.as_str(),
        sends.as_str(),
        row.words.as_str(),
    ]
    .into_iter()
    .chain(
        entry
            .under
            .iter()
            .map(|u| u.text.as_str())
            .filter(|t| !row.words.contains(t)),
    )
    .filter(|t| !t.is_empty())
    .collect();
    crate::lamps::with_hover(n, crate::resend::with_hover(n, hover.join(" · ")))
}

/// Row `i`'s name in machine `m`'s frame: a rig service by its app, a
/// video node and a Dante device by their name (what it is, where the
/// machine has the same one). Its version is its hover's and its panel's
/// (#345).
fn label(g: &Graph, m: usize, i: usize) -> String {
    let n = &g.nodes[i];
    let same = g.nodes[m].name.eq_ignore_ascii_case(&n.name);
    match (n.kind, &n.app) {
        // What a PC says of one of its services that has no row (#345).
        (NodeKind::Service, _) if about(n).is_some() => {
            about(n).map_or_else(String::new, |a| a.0.to_owned())
        }
        (NodeKind::Service, _) => app_name(n),
        (NodeKind::Video, _) if same => n.program.as_ref().map_or_else(
            || {
                n.lines[0]
                    .strip_prefix("video · ")
                    .unwrap_or(&n.name)
                    .to_owned()
            },
            |p| p.app.clone(),
        ),
        (NodeKind::Device | NodeKind::Missing, _) if same => "Dante".to_owned(),
        _ => part_name(n).to_owned(),
    }
}

/// A machine's head (#280): its name (its frame has the colour of its
/// worst row, its rows say what is wrong), and its notes at the frame's
/// foot. A click on it chooses the machine.
fn head(g: &Graph, i: usize, r: Rect, marks: &str, data: &str) -> String {
    let n = &g.nodes[i];
    let unnamed = unnamed(n);
    let sum = rows::summary(g, i);
    let notes = rows::notes(g, i);
    let mut foot = String::new();
    let mut y = r.y + r.h - PAD_H - notes.iter().map(|x| note_height(x, r.w)).sum::<f64>();
    for note in &notes {
        let x = r.x + ROW_X;
        foot.push_str(&format!(
            r#"<g data-testid="map-machine-note"><path class="sep" d="M{:.1},{y:.1} h{:.0}"/><circle class="dot {c}" cx="{:.1}" cy="{:.1}" r="4.5"/><text class="name" x="{x:.1}" y="{:.1}">{}</text><text class="badge {c}" x="{:.1}" y="{:.1}" text-anchor="end">{}</text><text class="why {c}" x="{x:.1}" y="{:.1}">{}</text></g>"#,
            r.x + 1.0,
            r.w - 2.0,
            r.x + 14.0,
            y + ROW_H / 2.0,
            y + ROW_H / 2.0 + 5.0,
            esc(note.title),
            r.x + r.w - ROW_END,
            y + ROW_H / 2.0 + 5.0,
            esc(note.word),
            y + ROW_H + SMALL_H - 5.0,
            spans(x, &wrap(note.why, r.w - ROW_X - ROW_END, SMALL_PX)),
            c = note.state.class(),
        ));
        y += note_height(note, r.w);
    }
    let names: String = head_names(n, r.w)
        .iter()
        .enumerate()
        .map(|(k, t)| {
            format!(
                r#"<text class="name{}" x="{:.1}" y="{:.1}">{}</text>"#,
                if unnamed { " unnamed" } else { "" },
                r.x + 12.0,
                r.y + HEAD_TOP + 15.0 + k as f64 * NAME_H,
                esc(t)
            )
        })
        .collect();
    let reached = reached_svg(
        n,
        r.w,
        r.x + 12.0,
        r.y + HEAD_TOP + head_names(n, r.w).len() as f64 * NAME_H,
    );
    format!(
        r#"<g class="node machine{marks}" data-testid="map-node" data-node="{}" data-machine="{}"{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/>{names}{reached}{foot}</g>"#,
        esc(&n.name),
        esc(&n.name),
        esc(&format!(
            "{} · {sum} · {}{}",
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
mod shown;
#[cfg(test)]
mod tests;
