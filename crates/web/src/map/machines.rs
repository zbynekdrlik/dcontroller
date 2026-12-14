//! Machines on the Map (#260, owner 14.12.2026: a box is the machine —
//! PC, mediabox, device — with its services inside). A machine is a
//! connected group of parts. A part is a box the Map has already: a Dante
//! device (an absent one too), a video node, a rig service. What makes two
//! parts one machine is exact, never a name pattern:
//!
//! 1. Dante devices whose ARC address is one IP (one PC's Dante leg); an
//!    absent device's address is where it was last listed, so it ties it
//!    to another device only with the same MAC (another box may have the
//!    address since);
//! 2. a video node and every rig service whose host is the node's host;
//! 3. the operator's joins (`/api/places` `machines`): every part joined
//!    to one machine name, the part that carries that name itself, and
//!    everything the links above tie to them. A name is a machine's
//!    identity (its choice, its place, its drag): two groups under one
//!    name are one machine.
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

use super::views::{machine_of, node_state};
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
    /// It is on the network now. `false`: a Dante device remembered from
    /// when it was last listed, with the address it had then.
    pub listed: bool,
    /// A Dante device's MAC addresses (lower case), as read: what says an
    /// absent device and another are one box.
    pub macs: Vec<String>,
}

/// A machine: two or more parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// The name is its own: a join's or its video node's. `false`: it has
    /// none yet and goes by its shared address (parts all off the network,
    /// at an address another machine has now: by its first part's name).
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
    // One NIC: a MAC in common.
    let one_nic = |a: &Part, b: &Part| a.macs.iter().any(|m| b.macs.contains(m));
    let mut sets = Sets::new(n);
    for a in 0..n {
        for b in a + 1..n {
            let (x, y) = (&parts[a], &parts[b]);
            // 1: one Dante address; an absent device's only with one NIC.
            let dante = same(&x.dante, &y.dante) && ((x.listed && y.listed) || one_nic(x, y));
            // 2: a video node and a service at its host.
            let hosted = same(&x.host, &y.host)
                && matches!(
                    (x.kind, y.kind),
                    (Kind::Video, Kind::Service) | (Kind::Service, Kind::Video)
                );
            // 3: joined to one machine name; the part that carries that
            // name is of that machine too.
            let joined = match (join_of(a), join_of(b)) {
                (Some(m), Some(k)) => m.eq_ignore_ascii_case(k),
                (Some(m), None) => y.name.eq_ignore_ascii_case(m),
                (None, Some(m)) => x.name.eq_ignore_ascii_case(m),
                (None, None) => false,
            };
            if dante || hosted || joined {
                sets.join(a, b);
            }
        }
    }
    let members = |sets: &Sets, root: usize| -> Vec<usize> {
        let mut all: Vec<usize> = (0..n).filter(|&i| sets.of(i) == root).collect();
        all.sort_by_key(|&i| (parts[i].kind, parts[i].name.to_lowercase(), i));
        all
    };
    // Until nothing more joins (each turn joins two sets, so this ends).
    loop {
        // What hangs from a box that is in a machine is in that machine.
        let hung = parts.iter().enumerate().find_map(|(i, part)| {
            let u = part.under.filter(|&u| u < n)?;
            (sets.of(i) != sets.of(u) && (sets.size(i) > 1 || sets.size(u) > 1)).then_some((i, u))
        });
        // One name, one machine: a group named as another (a part joined
        // to a machine's address; a join made before the machine's video
        // node was listed) is of that machine. A part alone is named only
        // by its join.
        let named = |sets: &Sets| {
            let groups: Vec<Vec<usize>> = (0..n)
                .filter(|&root| sets.of(root) == root)
                .map(|root| members(sets, root))
                .collect();
            // Each group's name and whether it is its own (a join's, a
            // video node's); a part alone is named only by its join.
            let said: Vec<Option<(String, bool)>> = groups
                .iter()
                .map(|all| match all.len() {
                    1 => join_of(all[0]).map(|m| (m.to_owned(), true)),
                    _ => Some(name_of(parts, all, &join_of)),
                })
                .collect();
            // The name a group answers to. An address names the group
            // listed there now: a group all off the network keeps its last
            // address only while no other group is listed there and no
            // earlier one, last seen there too, goes by it (it may be
            // another machine's since; of two that are off, the first has
            // it).
            let answers: Vec<Option<&str>> = (0..groups.len())
                .map(|k| {
                    let (name, own) = said[k].as_ref()?;
                    let taken = || {
                        groups.iter().enumerate().any(|(j, other)| {
                            j != k
                                && (listed_at(parts, other, name)
                                    || (j < k
                                        && seen_at(parts, other, name)
                                        && said[j]
                                            .as_ref()
                                            .is_some_and(|(n, _)| n.eq_ignore_ascii_case(name))))
                        })
                    };
                    (*own || listed_at(parts, &groups[k], name) || !taken())
                        .then_some(name.as_str())
                })
                .collect();
            (0..groups.len()).find_map(|a| {
                let name = answers[a]?;
                (a + 1..groups.len())
                    .find(|&b| answers[b].is_some_and(|other| other.eq_ignore_ascii_case(name)))
                    .map(|b| (groups[a][0], groups[b][0]))
            })
        };
        match hung.or_else(|| named(&sets)) {
            Some((a, b)) => sets.join(a, b),
            None => break,
        }
    }
    let mut machines = Vec::new();
    for first in 0..n {
        if sets.of(first) != first || sets.size(first) < 2 {
            continue;
        }
        let all = members(&sets, first);
        let (name, named) = name_of(parts, &all, &join_of);
        machines.push(Machine {
            name,
            named,
            addresses: addresses(parts, &all),
            parts: all,
        });
    }
    // In the order of their first part as given.
    machines.sort_by_key(|m| m.parts.iter().copied().min());
    // An address names one machine, the one listed there now: another whose
    // parts were last seen there goes by a part's name, so no two carry one
    // name (a name is a machine's identity).
    for k in 0..machines.len() {
        let me = &machines[k];
        // Another machine of the name `name`, if `also` holds for it.
        let other = |name: &str, also: &dyn Fn(usize, &Machine) -> bool| {
            machines
                .iter()
                .enumerate()
                .any(|(j, o)| j != k && o.name.eq_ignore_ascii_case(name) && also(j, o))
        };
        let theirs = other(&me.name, &|j, o| {
            o.named || j < k || listed_at(parts, &o.parts, &o.name)
        });
        if me.named || !theirs || listed_at(parts, &me.parts, &me.name) {
            continue;
        }
        let free = me
            .parts
            .iter()
            .map(|&i| &parts[i].name)
            .find(|name| !other(name, &|_, _| true))
            .cloned();
        if let Some(name) = free {
            machines[k].name = name;
        }
    }
    machines
}

/// Whether a part of `members` that is on the network now is at `address`.
fn listed_at(parts: &[Part], members: &[usize], address: &str) -> bool {
    members
        .iter()
        .any(|&i| parts[i].listed && is_at(&parts[i], address))
}

/// Whether a part of `members` is, or was last seen, at `address`.
fn seen_at(parts: &[Part], members: &[usize], address: &str) -> bool {
    members.iter().any(|&i| is_at(&parts[i], address))
}

fn is_at(p: &Part, address: &str) -> bool {
    [&p.dante, &p.host]
        .into_iter()
        .flatten()
        .any(|a| a.eq_ignore_ascii_case(address))
}

/// A machine's name: the join's if one of its parts has one (the first in
/// its order), else its video node's, else the address most of its parts
/// share (no name of its own yet).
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
    // Parts with no join and no video node are one group by an address,
    // so there is one; were there none, the first part's name stands in.
    seen.first().map_or_else(
        || (parts[members[0]].name.clone(), true),
        |(address, _)| ((*address).to_owned(), false),
    )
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
                let named = |x: &&dcontroller_api::Device| x.name.eq_ignore_ascii_case(&n.name);
                let listed = d.devices.iter().find(named);
                // Its last record, for one that is off the network.
                let record = listed.or_else(|| d.absent.iter().map(|a| &a.device).find(named));
                // One name, one box (#124): a Dante device that is a video
                // node too is the node's box, with both its sides.
                let node = node_host(&n.name);
                Part {
                    name: n.name.clone(),
                    kind: if node.is_some() {
                        Kind::Video
                    } else {
                        Kind::Dante
                    },
                    dante: record.and_then(|x| ip_of(&x.address)),
                    host: node.flatten(),
                    under: None,
                    listed: listed.is_some(),
                    macs: record
                        .and_then(|x| x.network.as_ref())
                        .into_iter()
                        .flatten()
                        .filter(|p| !p.mac.is_empty())
                        .map(|p| p.mac.to_lowercase())
                        .collect(),
                }
            }
            NodeKind::Video => Part {
                name: n.name.clone(),
                kind: Kind::Video,
                dante: None,
                host: node_host(&n.name).flatten(),
                under: None,
                listed: true,
                macs: Vec::new(),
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
                listed: true,
                macs: Vec::new(),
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
        return Graph { parts, ..g.clone() };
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
        parts,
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
    let (state, trouble) = node_state(g, i);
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
    let said = said(&row);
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
    } else if row.hidden > 0 {
        format!(
            r#"<text class="badge{colour}" data-testid="map-node-hidden" data-count="{}" x="{x:.1}" y="{y:.1}" text-anchor="end"><title>{}</title>{}</text>"#,
            row.hidden,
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
    let mut then: Vec<MachineJoin> = joins
        .iter()
        .filter(|j| !j.part.eq_ignore_ascii_case(part))
        .cloned()
        .collect();
    if let Some(name) = to {
        then.push(MachineJoin {
            part: part.to_owned(),
            machine: name.to_owned(),
        });
    }
    let then = group(parts, &then);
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
/// the name it had), so its place stays with a part. That is when the join
/// is to the machine's name and is the last one to it (a part off the Map
/// may carry it too), no other row has a join, and after it no machine
/// goes by that name while its other rows are still one machine.
pub fn unnamed_by_out(g: &Graph, joins: &[MachineJoin], part: &str) -> Option<Change> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mine = joins.iter().find(|j| same(&j.part, part))?;
    let c = after_join(g, joins, part, None)?;
    let last = !joins.iter().any(|j| {
        !same(&j.part, part)
            && (same(&j.machine, &c.was) || c.rows.iter().any(|row| same(row, &j.part)))
    });
    let others = |rows: &[String]| {
        rows.iter()
            .filter(|r| !same(r, part) && c.rows.iter().any(|x| same(x, r)))
            .count()
    };
    let together = matches!(c.after.as_slice(), [(_, rows)] if others(rows) == others(&c.rows));
    (same(&mine.machine, &c.was) && last && !c.kept && together).then_some(c)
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
mod tests;
