//! Machines on the Map (#260, owner 14.12.2026: a box is the machine —
//! PC, mediabox, device — with its services inside). A machine is a
//! connected group of parts. A part is a box the Map has already: a Dante
//! device (an absent one too), a video node, a rig service. What makes two
//! parts one machine is exact, never a name pattern:
//!
//! 1. Dante devices whose ARC address is one IP (one PC's Dante leg);
//! 2. a video node and every rig service whose host is the node's host;
//! 3. the operator's joins (`/api/places` `machines`): every part joined
//!    to one machine name, with everything the links above tie to them.
//!
//! A service that hangs from a box today (`services::host_box`: its host is
//! a Dante device's address or a box's name) goes where that box goes: a
//! row of its machine once the box is in one, under it as before while the
//! box stands alone. A group of one part is no machine: that box stays as
//! it is.
//!
//! [`group`] is the pure grouping, [`with_machines`] puts each machine
//! into the graph as the box its parts hang from (`Node.of`), so a part
//! keeps its lines and a drag moves the machine. Tested on the host.

use dcontroller_api::service::Service;
use dcontroller_api::{Devices, MachineJoin, VideoReport};

use super::views::{machine_of, node_state, rows_of};
use super::{Edge, Graph, Node, NodeKind, Rect, State, esc, short, show};

/// The second line of a machine with no name of its own: it carries its
/// shared address until the operator names it.
pub const NO_NAME: &str = "no name set";

/// A machine's frame: its head (the machine's name), a row per part, and
/// the room under the last row.
const HEAD_H: f64 = 28.0;
pub const ROW_H: f64 = 22.0;
const PAD_H: f64 = 5.0;

/// A machine's frame at (`x`, `y`), `w` wide, and the rect of each of its
/// `rows`: every part keeps a rect of its own, so its lines end at its row.
pub(super) fn frame(x: f64, y: f64, w: f64, rows: usize) -> (Rect, Vec<Rect>) {
    let h = HEAD_H + rows as f64 * ROW_H + PAD_H;
    let each = (0..rows)
        .map(|r| Rect {
            x,
            y: y + HEAD_H + r as f64 * ROW_H,
            w,
            h: ROW_H,
        })
        .collect();
    (Rect { x, y, w, h }, each)
}

/// What a part is, in the order a machine lists its parts (its rows, and
/// the part whose place it takes while it has none of its own): its video
/// node, its Dante devices, its services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Video,
    Dante,
    Service,
}

/// A box that can be a machine's part, with the facts that tie it to one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The box's name: a Dante device's or a video node's, a service's id.
    pub name: String,
    pub kind: Kind,
    /// A Dante device's ARC address, its IP (an absent one's as last
    /// listed); `None` for a part with no Dante side.
    pub dante: Option<String>,
    /// A video node's host (its URL in the node list) or a service's.
    pub host: Option<String>,
    /// The part it hangs from today (a service under its host's box).
    pub under: Option<usize>,
}

/// A machine: two or more parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// The name is its own: a join's, its video node's, or its one named
    /// part's. `false`: its shared address, until it is named.
    pub named: bool,
    /// Its parts (indices into the parts given), in [`Kind`]'s order, then
    /// by name.
    pub parts: Vec<usize>,
    /// Its control addresses, then its Dante ones, in words: `10.77.9.202
    /// · Dante 10.77.7.115`.
    pub addresses: String,
}

/// The machines `parts` and `joins` make, in the order of their first
/// part.
pub fn group(parts: &[Part], joins: &[MachineJoin]) -> Vec<Machine> {
    let n = parts.len();
    let join_of = |i: usize| {
        joins
            .iter()
            .find(|j| j.part.eq_ignore_ascii_case(&parts[i].name))
            .map(|j| j.machine.as_str())
    };
    let same = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    };
    let mut sets = Sets::new(n);
    for a in 0..n {
        for b in a + 1..n {
            // 1: one Dante address.
            let dante = same(&parts[a].dante, &parts[b].dante);
            // 2: a video node and a service at its host.
            let hosted = same(&parts[a].host, &parts[b].host)
                && matches!(
                    (parts[a].kind, parts[b].kind),
                    (Kind::Video, Kind::Service) | (Kind::Service, Kind::Video)
                );
            // 3: joined to one machine name.
            let joined = match (join_of(a), join_of(b)) {
                (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
                _ => false,
            };
            if dante || hosted || joined {
                sets.join(a, b);
            }
        }
    }
    // What hangs from a box that is in a machine is in that machine: until
    // nothing more joins (each turn joins two sets, so this ends).
    loop {
        let mut joined = false;
        for (i, part) in parts.iter().enumerate() {
            let Some(u) = part.under.filter(|&u| u < n) else {
                continue;
            };
            if sets.of(i) != sets.of(u) && (sets.size(i) > 1 || sets.size(u) > 1) {
                sets.join(i, u);
                joined = true;
            }
        }
        if !joined {
            break;
        }
    }
    let mut machines = Vec::new();
    for first in 0..n {
        if sets.of(first) != first || sets.size(first) < 2 {
            continue;
        }
        let mut members: Vec<usize> = (0..n).filter(|&i| sets.of(i) == first).collect();
        members.sort_by_key(|&i| (parts[i].kind, parts[i].name.to_lowercase(), i));
        let (name, named) = name_of(parts, &members, &join_of);
        machines.push(Machine {
            name,
            named,
            addresses: addresses(parts, &members),
            parts: members,
        });
    }
    // In the order of their first part as given.
    machines.sort_by_key(|m| m.parts.iter().copied().min());
    machines
}

/// A machine's name: the join's if one of its parts has one (the first in
/// its order), else its video node's, else its one named part's (a Dante
/// device with only services beside it: a service is named by its
/// address), else the address most of its parts share.
fn name_of<'a>(
    parts: &[Part],
    members: &[usize],
    join_of: &impl Fn(usize) -> Option<&'a str>,
) -> (String, bool) {
    if let Some(name) = members.iter().find_map(|&i| join_of(i)) {
        return (name.to_owned(), true);
    }
    if let Some(&i) = members.iter().find(|&&i| parts[i].kind == Kind::Video) {
        return (parts[i].name.clone(), true);
    }
    let named: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&i| parts[i].kind != Kind::Service)
        .collect();
    if let [one] = named[..] {
        return (parts[one].name.clone(), true);
    }
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for a in members
        .iter()
        .flat_map(|&i| [&parts[i].dante, &parts[i].host])
        .flatten()
    {
        match seen.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(a)) {
            Some((_, k)) => *k += 1,
            None => seen.push((a, 1)),
        }
    }
    seen.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    match seen.first() {
        Some((address, _)) => ((*address).to_owned(), false),
        // Joined by nothing with an address: its first part's name.
        None => (parts[members[0]].name.clone(), true),
    }
}

/// A machine's addresses in words: its control hosts, then `Dante` and
/// its Dante addresses; each once, in its parts' order.
fn addresses(parts: &[Part], members: &[usize]) -> String {
    let once = |of: fn(&Part) -> &Option<String>| {
        let mut all: Vec<&str> = Vec::new();
        for a in members.iter().filter_map(|&i| of(&parts[i]).as_deref()) {
            if !all.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                all.push(a);
            }
        }
        all.join(", ")
    };
    let (hosts, dante) = (once(|p| &p.host), once(|p| &p.dante));
    [
        hosts,
        if dante.is_empty() {
            dante
        } else {
            format!("Dante {dante}")
        },
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Disjoint sets of parts: each set is named by its smallest member.
struct Sets {
    up: Vec<usize>,
}

impl Sets {
    fn new(n: usize) -> Sets {
        Sets {
            up: (0..n).collect(),
        }
    }

    fn of(&self, mut i: usize) -> usize {
        while self.up[i] != i {
            i = self.up[i];
        }
        i
    }

    fn size(&self, i: usize) -> usize {
        let root = self.of(i);
        (0..self.up.len()).filter(|&k| self.of(k) == root).count()
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.up[a.max(b)] = a.min(b);
    }
}

/// The IP of an ARC address (`10.77.7.30:4440`); `None` when it has none.
fn ip_of(address: &str) -> Option<String> {
    let ip = address.rsplit_once(':').map_or(address, |(ip, _)| ip);
    (!ip.is_empty()).then(|| ip.to_owned())
}

/// The parts of `g` (a Dante device, an absent one, a video node, a rig
/// service; never an ASIO side or a leg's own box) with their facts, and
/// each part's box in `g`.
pub fn facts(
    g: &Graph,
    d: &Devices,
    video: Option<&VideoReport>,
    services: &[Service],
) -> (Vec<Part>, Vec<usize>) {
    let some = |t: &str| (!t.is_empty()).then(|| t.to_owned());
    let node_host = |name: &str| {
        video?
            .nodes
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(name))
            .map(|n| n.host.as_deref().and_then(some))
    };
    let mut at: Vec<usize> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    for (i, n) in g.nodes.iter().enumerate() {
        let part = match n.kind {
            NodeKind::Device | NodeKind::Missing => {
                let address = d
                    .devices
                    .iter()
                    .chain(d.absent.iter().map(|a| &a.device))
                    .find(|x| x.name.eq_ignore_ascii_case(&n.name))
                    .map(|x| x.address.as_str());
                // One name, one box (#124): a Dante device that is a video
                // node too is the node's box, with both its sides.
                let listed = node_host(&n.name);
                Part {
                    name: n.name.clone(),
                    kind: if listed.is_some() {
                        Kind::Video
                    } else {
                        Kind::Dante
                    },
                    dante: address.and_then(ip_of),
                    host: listed.flatten(),
                    under: None,
                }
            }
            NodeKind::Video => Part {
                name: n.name.clone(),
                kind: Kind::Video,
                dante: None,
                host: node_host(&n.name).flatten(),
                under: None,
            },
            NodeKind::Service => Part {
                name: n.name.clone(),
                kind: Kind::Service,
                dante: None,
                host: services
                    .iter()
                    .find(|s| s.id.eq_ignore_ascii_case(&n.name))
                    .and_then(|s| some(&s.host)),
                // The box it hangs from, once that is known as a part.
                under: n.of,
            },
            NodeKind::Asio | NodeKind::Leg | NodeKind::Machine => continue,
        };
        at.push(i);
        parts.push(part);
    }
    // `under` named a box of `g`: now the part that box is.
    for p in &mut parts {
        p.under = p.under.and_then(|b| at.iter().position(|&i| i == b));
    }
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
        return g.clone();
    }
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
    Graph {
        nodes,
        edges,
        places: g.places.clone(),
    }
}

/// A machine with no name of its own (its name is its address).
pub fn unnamed(n: &Node) -> bool {
    n.kind == NodeKind::Machine && n.lines[1] == NO_NAME
}

/// What a row holds: its name's characters with no words beside it and
/// their room in px (the row's width without the dot and the edges), its
/// words' characters at most and a word character's width in px.
const NAME: usize = 25;
const NAME_PX: f64 = 163.0;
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
    /// The words are its sources left out of the drawing (#255).
    pub hidden: bool,
}

/// A part as the page names it: a rig service by its app and version (its
/// box's name line; its id is an address), every other part by its name.
pub fn part_name(n: &Node) -> &str {
    match n.kind {
        NodeKind::Service if !n.lines[0].is_empty() => &n.lines[0],
        _ => &n.name,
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
    let (state, trouble) = node_state(g, i);
    if state >= State::Warn {
        return Row {
            label,
            words: trouble,
            state,
            hidden: false,
        };
    }
    let calm = |words: String, hidden: bool| Row {
        label: label.clone(),
        words,
        state: State::Ok,
        hidden,
    };
    if !n.hidden_sources.is_empty() {
        return calm(show::hidden_words(n.hidden_sources.len()), true);
    }
    let words = match n.kind {
        NodeKind::Missing => "offline".to_owned(),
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
    calm(words, false)
}

/// A machine's head or one of its rows as SVG (#260), at `r`: box `i` of
/// `g`. `marks` are the class words every box carries (its own trouble,
/// chosen or an end of what is, calm, found), `data` the attributes the
/// page reads off every box (its place, the name a drag moves, what a
/// click chooses).
pub(super) fn svg(g: &Graph, i: usize, r: Rect, marks: &str, data: &str) -> String {
    let n = &g.nodes[i];
    if n.kind == NodeKind::Machine {
        // Its head: its name (its address in the muted colour until it is
        // named); a click on it chooses the machine.
        let unnamed = unnamed(n);
        return format!(
            r#"<g class="node machine{marks}" data-testid="map-node" data-node="{}" data-machine="{}"{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/><text class="name{}" x="{:.1}" y="{:.1}">{}</text></g>"#,
            esc(&n.name),
            esc(&n.name),
            esc(&format!(
                "{} · {}",
                n.name,
                if unnamed { &n.lines[1] } else { &n.lines[0] }
            )),
            r.x,
            r.y,
            r.w,
            r.h,
            if unnamed { " unnamed" } else { "" },
            r.x + 12.0,
            r.y + 19.0,
            esc(&short(&n.name, 24)),
        );
    }
    // A row: the part's name and only what is notable; a click chooses the
    // part, a drag moves its machine.
    let row = row(g, i);
    let kind = match n.kind {
        NodeKind::Missing => " missing",
        NodeKind::Video => " video",
        NodeKind::Service => " service",
        _ => "",
    };
    // A service's row carries its id, as its box does.
    let service = if n.kind == NodeKind::Service {
        format!(r#" data-service="{}""#, esc(&n.name))
    } else {
        String::new()
    };
    let said = short(&row.words, WORDS);
    // What the name may take beside its words.
    let room = match said.chars().count() {
        0 => NAME,
        w => (((NAME_PX - w as f64 * WORD_PX - 8.0) / (NAME_PX / NAME as f64)) as usize).max(6),
    };
    let colour = match row.state {
        State::Warn | State::Bad => format!(" {}", row.state.class()),
        State::Ok | State::Unknown => String::new(),
    };
    let (x, y) = (r.x + r.w - 8.0, r.y + 15.0);
    let words = if said.is_empty() {
        String::new()
    } else if row.hidden {
        format!(
            r#"<text class="badge" data-testid="map-node-hidden" data-count="{}" x="{x:.1}" y="{y:.1}" text-anchor="end"><title>{}</title>{}</text>"#,
            n.hidden_sources.len(),
            esc(&show::hidden_hover(&n.hidden_sources)),
            esc(&said)
        )
    } else {
        format!(
            r#"<text class="badge{colour}" data-testid="map-row-words" x="{x:.1}" y="{y:.1}" text-anchor="end">{}</text>"#,
            esc(&said)
        )
    };
    let hover: Vec<&str> = [n.name.as_str(), n.lines[0].as_str(), row.words.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect();
    format!(
        r#"<g class="node{kind} row{marks}{}" data-testid="map-node" data-node="{}"{service}{data}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}"/><path class="sep" d="M{:.1},{:.1} h{:.0}"/><circle class="dot" cx="{:.1}" cy="{:.1}" r="3.5"/><text class="name" x="{:.1}" y="{:.1}">{}</text>{words}</g>"#,
        if n.dim { " dim" } else { "" },
        esc(&n.name),
        esc(&hover.join(" · ")),
        r.x,
        r.y,
        r.w,
        r.h,
        r.x + 1.0,
        r.y,
        r.w - 2.0,
        r.x + 13.0,
        r.y + r.h / 2.0,
        r.x + 24.0,
        r.y + 15.0,
        esc(&short(&row.label, room)),
    )
}

/// The machine the part named `part` stands in on the Map, if any.
pub fn standing_in<'a>(g: &'a Graph, part: &str) -> Option<&'a str> {
    (0..g.nodes.len())
        .filter(|&i| g.nodes[i].name.eq_ignore_ascii_case(part))
        .find_map(|i| machine_of(g, i))
        .map(|m| g.nodes[m].name.as_str())
}

/// The parts a join of `part` to the machine `name` names (#260): the
/// part itself and, so that the machine is one whatever named it before,
/// every part of the machine that carries the name on the Map already and
/// the box of that name itself. Each once, `part` first.
pub fn join_parts(g: &Graph, part: &str, name: &str) -> Vec<String> {
    let mut all = vec![part.to_owned()];
    let mut add = |n: &str| {
        if !all.iter().any(|x| x.eq_ignore_ascii_case(n)) {
            all.push(n.to_owned());
        }
    };
    for (i, n) in g.nodes.iter().enumerate() {
        let named = n.name.eq_ignore_ascii_case(name);
        match n.kind {
            NodeKind::Machine if named => {
                for r in rows_of(g, i) {
                    add(&g.nodes[r].name);
                }
            }
            NodeKind::Device | NodeKind::Missing | NodeKind::Video | NodeKind::Service if named => {
                add(&n.name);
            }
            _ => {}
        }
    }
    all
}

/// The parts a new name of machine `i` names: all its rows, and (as
/// [`join_parts`]) those of a machine that carries the name already.
pub fn name_parts(g: &Graph, i: usize, name: &str) -> Vec<String> {
    let rows: Vec<String> = rows_of(g, i)
        .into_iter()
        .map(|r| g.nodes[r].name.clone())
        .collect();
    let Some(first) = rows.first() else {
        return rows;
    };
    let mut all = rows.clone();
    for more in join_parts(g, first, name) {
        if !all.iter().any(|x| x.eq_ignore_ascii_case(&more)) {
            all.push(more);
        }
    }
    all
}

#[cfg(test)]
mod tests;
