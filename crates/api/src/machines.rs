//! The grouping of a rig's parts into machines (#260, owner 14.12.2026: a
//! box is the machine — PC, mediabox, device — with its services inside),
//! shared by the page (the Map's frames, `crates/web/src/map/machines.rs`)
//! and the server (what a join may do, `crates/server/src/machine.rs`), so
//! both read one rule. A machine is a connected group of parts. A part is
//! a box the Map has: a Dante device (an absent one too), a video node, a
//! rig service. What makes two parts one machine is exact, never a name
//! pattern:
//!
//! 0. the machine's own word, first (contract v2,
//!    `docs/rig-service-contract.md` §2, §4): a service's `machine.name`
//!    (for one a machine service lists that says none, the machine
//!    service's); the parts at its `machine.addresses` (a Dante device
//!    listed there now, or an absent one last listed there with the MAC of
//!    one that is, #345; a video node or an older service whose host is
//!    one) take that word. A part with a word goes by it alone (its
//!    address and its operator's join aside); a part with none is with it
//!    when it is joined to it, or carries that name while joined to no
//!    other. A service with a word is a machine even alone, named by that
//!    word;
//! 1. Dante devices whose ARC address is one IP (one PC's Dante leg); an
//!    absent device's address is where it was last listed, so it ties it
//!    to another device only with the same MAC (another box may have the
//!    address since);
//! 2. a video node and every rig service whose host is the node's host;
//! 3. the operator's joins (`/api/places` `machines`): every part joined
//!    to one machine name, the part that carries that name itself (while
//!    it is joined to no other), and everything the links above tie to
//!    them. A name is a machine's
//!    identity (its choice, its place, its drag): two groups under one
//!    name are one machine.
//!
//! A service that hangs from a box (`under`: its host is a Dante device's
//! address or a box's name) goes where that box goes: a row of its machine
//! once the box is in one. A group of one part is a machine only when its
//! part has a word or is joined to a name that is not its own (case aside:
//! the one Dante device dcontroller knows of a PC, joined to the PC's name,
//! #260 "every PC reads as a PC"); a lone part with neither stays a box.

use crate::service::{Service, programs};
use crate::{Device, Devices, MachineJoin, MachineSet, VideoConn, VideoReport};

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
    /// The machine a rig service says it runs on (contract v2 §2, its
    /// `machine.name`); for a service a machine service lists that says
    /// none itself (off and older, or down), the machine service's (§4).
    /// On a video node's part, what the service that is the same program
    /// says (#259, an OBS box). `None` for every other part.
    pub said: Option<String>,
    /// The addresses a rig service says its machine has
    /// (`machine.addresses`): the Dante devices listed there now are of
    /// that machine.
    pub addresses: Vec<String>,
}

/// A machine: two or more parts, or one whose service names its machine or
/// that is joined to a name not its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// The name is its own: its services' word, a join's or its video
    /// node's. `false`: it has none yet and goes by its shared address
    /// (parts all off the network, at an address another machine has now:
    /// by its first part's name).
    pub named: bool,
    /// Its name is its services' word (contract v2): no join renames it.
    pub said: bool,
    /// An operator's join of one of its parts to another name than its
    /// services' word: stored, not shown as its name (the panel notes it).
    pub stored: Option<String>,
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
    let word = words(parts);
    // A part that is a machine even alone: its services name one, or it is
    // joined to a name that is not its own (#260, every PC reads as a PC:
    // the one Dante device dcontroller knows of a PC, joined to the PC's
    // name). Joined to its own name it stays a box, as with no join.
    let own = |i: usize| {
        word[i].is_some() || join_of(i).is_some_and(|m| !m.eq_ignore_ascii_case(&parts[i].name))
    };
    // The set of `i` is a machine: two parts or more, or one of its own.
    let in_machine = |sets: &Sets, i: usize| sets.size(i) > 1 || own(i);
    let mut sets = Sets::new(n);
    for a in 0..n {
        for b in a + 1..n {
            let (x, y) = (&parts[a], &parts[b]);
            // 0: the machine's own word first (contract v2, #260): a part
            // that has one goes by it alone, its address and its join aside;
            // a part with none is with it when it is joined to it, or
            // carries that name while joined to no other.
            if word[a].is_some() || word[b].is_some() {
                // As rule 3: the part that carries the name, while it is
                // joined to no other.
                let with = |m: &str, other: &Part, k: usize| match join_of(k) {
                    Some(j) => j.eq_ignore_ascii_case(m),
                    None => other.name.eq_ignore_ascii_case(m),
                };
                let linked = match (word[a], word[b]) {
                    (Some(m), Some(k)) => m.eq_ignore_ascii_case(k),
                    (Some(m), None) => with(m, y, b),
                    (None, Some(m)) => with(m, x, a),
                    (None, None) => false,
                };
                if linked {
                    sets.join(a, b);
                }
                continue;
            }
            // 1: one Dante address; an absent device's only with one NIC.
            let dante = same(&x.dante, &y.dante) && ((x.listed && y.listed) || one_nic(x, y));
            // 2: a video node and a service at its host, or asked by its name.
            let at = |v: &Part, s: &Part| {
                let named = |h: &String| crate::service::host_names(h, &v.name);
                same(&v.host, &s.host) || s.host.as_ref().is_some_and(named)
            };
            let hosted = match (x.kind, y.kind) {
                (Kind::Video, Kind::Service) => at(x, y),
                (Kind::Service, Kind::Video) => at(y, x),
                _ => false,
            };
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
        // What hangs from a box that is in a machine is in that machine
        // (one of one part too), and a box a part in a machine hangs from;
        // a part with its machine's word goes by that word alone.
        let hung = parts.iter().enumerate().find_map(|(i, part)| {
            let u = part.under.filter(|&u| u < n && word[i].is_none())?;
            (sets.of(i) != sets.of(u) && (in_machine(&sets, i) || in_machine(&sets, u)))
                .then_some((i, u))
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
            // Each group's name and whether it is its own (its services'
            // word, a join's, a video node's); a part alone is named only
            // by its word or its join.
            let said: Vec<Option<(String, bool)>> = groups
                .iter()
                .map(|all| match all.len() {
                    1 if word[all[0]].is_none() => join_of(all[0]).map(|m| (m.to_owned(), true)),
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
        // A part alone is a machine only when its service names it or it
        // is joined to a name not its own.
        if sets.of(first) != first || !in_machine(&sets, first) {
            continue;
        }
        let all = members(&sets, first);
        let (name, named) = name_of(parts, &all, &join_of);
        let said = all.iter().any(|&i| parts[i].said.is_some());
        let stored = all
            .iter()
            .filter_map(|&i| join_of(i))
            .find(|j| said && !j.eq_ignore_ascii_case(&name))
            .map(str::to_owned);
        machines.push(Machine {
            name,
            named,
            said,
            stored,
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

/// The name each of `machines` (as [`group`] made them of `parts` and
/// `joins`) went by before its services named it (contract v2, #260), for
/// the Map to read the place stored under it while the machine's own name
/// has none (`map/places.rs`; nothing is moved in the store when a service
/// starts saying a name). For a machine its services name: the operator's
/// name stored on one of its parts (`stored`), else the name of the
/// machine its first row that stands in one stands in with every service's
/// word left out, and every join to a word too (a part joined to the word
/// its panel offers names nothing it went by): its address, its video
/// node's, an older join's, as the Map showed it before. `None` when that
/// is its name now (case aside), when none of its rows stands in a machine
/// then, and for a machine no service names.
pub fn went_by(parts: &[Part], joins: &[MachineJoin], machines: &[Machine]) -> Vec<Option<String>> {
    if !machines.iter().any(|m| m.said) {
        return vec![None; machines.len()];
    }
    let unsaid: Vec<Part> = parts
        .iter()
        .map(|p| Part {
            said: None,
            addresses: Vec::new(),
            ..p.clone()
        })
        .collect();
    // A service's word (whatever machine it makes).
    let word = |name: &str| {
        parts
            .iter()
            .filter_map(|p| p.said.as_deref())
            .any(|w| w.eq_ignore_ascii_case(name))
    };
    let older: Vec<MachineJoin> = joins
        .iter()
        .filter(|j| !word(&j.machine))
        .cloned()
        .collect();
    let before = group(&unsaid, &older);
    machines
        .iter()
        .map(|m| {
            if !m.said {
                return None;
            }
            m.stored
                .clone()
                .or_else(|| {
                    m.parts.iter().find_map(|&p| {
                        before
                            .iter()
                            .find(|b| b.parts.contains(&p))
                            .map(|b| b.name.clone())
                    })
                })
                .filter(|n| !n.eq_ignore_ascii_case(&m.name))
        })
        .collect()
}

/// Whether a box keeps the place stored under `name` (#260), case aside,
/// apart from the machine `except`: a machine called so; a part named so
/// standing alone; or a part named so in another machine that reads its
/// place under that name, as the Map reads one (`map/places.rs`): its own
/// name, else the name it went by (`went`, by machine), else its first row
/// that has a place (`placed` says whether a name has one). A machine that
/// only went by the name does not keep it from another, and a change of a
/// join never gives up a name a box keeps. One rule for the Map's read and
/// its give-up (`map/machines.rs` `stands_by`, `place_given_up_by`).
pub fn goes_by(
    parts: &[Part],
    machines: &[Machine],
    went: &[Option<String>],
    placed: &dyn Fn(&str) -> bool,
    name: &str,
    except: Option<usize>,
) -> bool {
    let same = |n: &str| n.eq_ignore_ascii_case(name);
    let holder = |i: usize| machines.iter().position(|x| x.parts.contains(&i));
    // The name machine `x` reads its place under, as the Map does.
    let reads = |x: usize| -> Option<&str> {
        let m = &machines[x];
        if placed(&m.name) {
            return Some(m.name.as_str());
        }
        if let Some(w) = went.get(x).and_then(|w| w.as_deref()).filter(|w| placed(w)) {
            return Some(w);
        }
        m.parts
            .iter()
            .map(|&i| parts[i].name.as_str())
            .find(|n| placed(n))
    };
    machines
        .iter()
        .enumerate()
        .any(|(k, x)| Some(k) != except && same(&x.name))
        || parts.iter().enumerate().any(|(i, p)| {
            same(&p.name)
                && match holder(i) {
                    None => true,
                    Some(x) => Some(x) != except && reads(x).is_some_and(same),
                }
        })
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

/// A machine's name: its services' word (contract v2, #260) if one of its
/// parts has one, else the join's if one of its parts has one (the first
/// in its order), else its video node's, else the address most of its
/// parts share (no name of its own yet).
pub fn name_of<'a>(
    parts: &[Part],
    members: &[usize],
    join_of: &impl Fn(usize) -> Option<&'a str>,
) -> (String, bool) {
    // Its services' word first (contract v2): the machine says its name.
    if let Some(name) = members.iter().find_map(|&i| parts[i].said.as_deref()) {
        return (name.to_owned(), true);
    }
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

/// The video boxes the Map has, each once, in the order they are drawn: the
/// ends of every video line it draws ([`VideoReport::drawn`]), then each
/// node that lost samples of its Dante audio, which is said on its box (a
/// video node with neither has none). Lost in any of the windows: the page
/// shows one the server does not know, so the box is there in all of them.
/// The page's boxes (`map::with_video`) and the machines' parts
/// ([`parts_of`]) are both read here: a box the grouping did not know would
/// stand outside its machine. A name a Dante device has too is that
/// device's box.
pub fn video_boxes(v: &VideoReport) -> Vec<&str> {
    let lost = |c: &VideoConn| {
        [c.lost_5m, c.lost_1h, c.lost_3h, c.lost_6h]
            .iter()
            .any(|n| *n > 0)
    };
    let audio = v.connections.iter().filter(|c| {
        c.direction == "in"
            && c.kind == "dante"
            && lost(c)
            && ![c.node.as_str(), c.from_name(), c.sink.as_str()]
                .iter()
                .any(|n| v.left_out(n))
    });
    let mut out: Vec<&str> = Vec::new();
    for name in v
        .drawn()
        .flat_map(|c| [c.from_name(), c.sink.as_str()])
        .chain(audio.map(|c| c.sink.as_str()))
    {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(name)) {
            out.push(name);
        }
    }
    out
}

/// The parts the API's answers make, the boxes the Map draws them as: each
/// listed Dante device (in `/api/devices` order), each absent one no listed
/// device has the name of, each source a receiver is subscribed to that is
/// neither (not on the network, no record), each video box ([`video_boxes`])
/// that is none of those, and each rig service. A Dante device that is a video node too is the node's part
/// (#124: one name, one box), with both its sides. A service that is the
/// program a video node's own box is (#259, `service::programs`: an OBS's)
/// is that box's part, which says the service's word, never a second one;
/// its node a Dante device's box or drawn nowhere, it is a part of its own.
/// A service hangs from the box of its host ([`host_of`]). The page
/// (`map::machines::facts`) and the server (`machine.rs`, what a join may
/// do) read the parts here, so both group one rig the same way.
pub fn parts_of(d: &Devices, video: Option<&VideoReport>, services: &[Service]) -> Vec<Part> {
    let some = |t: &str| (!t.is_empty()).then(|| t.to_owned());
    // A video node's host: `Some(None)` for a node with none known.
    let node_host = |name: &str| {
        video?
            .nodes
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(name))
            .map(|n| n.host.as_deref().and_then(some))
    };
    let has = |parts: &[Part], name: &str| parts.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    // A Dante box: a device listed now, remembered, or only named by a
    // subscription (no record).
    let dante = |name: &str, record: Option<&Device>, listed: bool| {
        let node = node_host(name);
        Part {
            name: name.to_owned(),
            kind: if node.is_some() {
                Kind::Video
            } else {
                Kind::Dante
            },
            dante: record.and_then(|x| ip_of(&x.address)),
            host: node.flatten(),
            under: None,
            listed,
            macs: record
                .and_then(|x| x.network.as_ref())
                .into_iter()
                .flatten()
                .filter(|p| !p.mac.is_empty())
                .map(|p| p.mac.to_lowercase())
                .collect(),
            said: None,
            addresses: Vec::new(),
        }
    };
    let mut parts: Vec<Part> = d
        .devices
        .iter()
        .map(|x| dante(&x.name, Some(x), true))
        .collect();
    let mut gone: Vec<&Device> = Vec::new();
    for a in &d.absent {
        if !has(&parts, &a.device.name) {
            parts.push(dante(&a.device.name, Some(&a.device), false));
            gone.push(&a.device);
        }
    }
    for receiver in d.devices.iter().chain(gone) {
        let sources = receiver
            .channels
            .iter()
            .flat_map(|c| &c.rx)
            .filter_map(|r| r.source.as_ref());
        for s in sources {
            if !has(&parts, &s.device) {
                parts.push(dante(&s.device, None, false));
            }
        }
    }
    let nodes_own = parts.len();
    for name in video.into_iter().flat_map(video_boxes) {
        if !has(&parts, name) {
            parts.push(Part {
                name: name.to_owned(),
                kind: Kind::Video,
                dante: None,
                host: node_host(name).flatten(),
                under: None,
                listed: true,
                macs: Vec::new(),
                said: None,
                addresses: Vec::new(),
            });
        }
    }
    let boxes = parts.len();
    // The machine a service says it runs on; one a machine service lists
    // that says none itself, the machine service's (§4: it knows its own).
    let said = |s: &Service| {
        s.machine.as_ref().map(|m| m.name.clone()).or_else(|| {
            let by = s.listed_by.as_deref()?;
            services
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(by))?
                .machine
                .as_ref()
                .map(|m| m.name.clone())
        })
    };
    let addresses = |s: &Service| {
        s.machine
            .as_ref()
            .map(|m| m.addresses.clone())
            .unwrap_or_default()
    };
    let programs = programs(video, services);
    for s in services {
        let node = programs.iter().find(|(_, x)| x.id == s.id).map(|p| p.0);
        let own = node.and_then(|n| {
            parts[nodes_own..boxes]
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(n))
        });
        if let Some(p) = own {
            p.said = said(s);
            p.addresses = addresses(s);
            continue;
        }
        let under = host_of(d, &parts[..boxes], &s.host);
        parts.push(Part {
            name: s.id.clone(),
            kind: Kind::Service,
            dante: None,
            host: some(&s.host),
            under,
            listed: true,
            macs: Vec::new(),
            said: said(s),
            addresses: addresses(s),
        });
    }
    parts
}

/// The part a service at `host` hangs from (the Map's `services::host_box`
/// rule): the first Dante device listed now or video box whose name is the
/// host (a host's first label counts as its name: `cam2.lan` is `cam2`),
/// or a listed Dante device whose ARC address is that IP. Never a device
/// that is not on the network.
pub fn host_of(d: &Devices, parts: &[Part], host: &str) -> Option<usize> {
    let short = host.split('.').next().unwrap_or(host);
    // A host given as an IP is no name: `10.0.0.5` is not `10`.
    let is_ip = host.parse::<std::net::IpAddr>().is_ok();
    let named = |name: &str| {
        name.eq_ignore_ascii_case(host) || (!is_ip && name.eq_ignore_ascii_case(short))
    };
    let at_ip = |name: &str| {
        d.devices.iter().any(|dev| {
            dev.name.eq_ignore_ascii_case(name)
                && dev
                    .address
                    .rsplit_once(':')
                    .map_or(dev.address.as_str(), |(ip, _)| ip)
                    == host
        })
    };
    // A device off the network (absent, or only a subscription's source)
    // is no host's box, nor is another service.
    parts
        .iter()
        .position(|p| p.kind != Kind::Service && p.listed && (named(&p.name) || at_ip(&p.name)))
}

/// One network card: a MAC in common.
fn one_nic(a: &Part, b: &Part) -> bool {
    a.macs.iter().any(|m| b.macs.contains(m))
}

/// The machine word each part follows (contract v2, #260): a rig service's
/// own ([`Part::said`]); a part at an address a service says its machine
/// has (a Dante device listed there now, or last listed there on the card
/// of one that is; a video node or an older service whose host is one),
/// that service's. `None` for a part with none.
fn words(parts: &[Part]) -> Vec<Option<&str>> {
    // An absent device has the address it was last listed at while a device
    // listed there now is on the same network card.
    let there = |p: &Part| {
        let same = |q: &Part| q.listed && q.dante == p.dante && one_nic(p, q);
        p.listed || parts.iter().any(same)
    };
    parts
        .iter()
        .map(|p| {
            p.said.as_deref().or_else(|| {
                let dante = p.dante.as_deref().filter(|_| there(p));
                let at = |a: &String| [dante, p.host.as_deref()].contains(&Some(a.as_str()));
                parts
                    .iter()
                    .find(|q| q.said.is_some() && q.addresses.iter().any(at))
                    .and_then(|q| q.said.as_deref())
            })
        })
        .collect()
}

/// The IP of an ARC address (`10.77.7.30:4440`); `None` when it has none.
fn ip_of(address: &str) -> Option<String> {
    let ip = address.rsplit_once(':').map_or(address, |(ip, _)| ip);
    (!ip.is_empty()).then(|| ip.to_owned())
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

/// A machine name no part or join can have (a box's name and a join's
/// have no control character): what [`held`] joins a part to, to see
/// whether any join would move it.
const NOBODY: &str = "\u{1}";

/// A box name no part or join can have, distinct from [`NOBODY`]: what
/// [`held`] names a part for its probe with no name, so no join to its
/// name and no service's word for it keeps it anywhere.
const NAMELESS: &str = "\u{2}";

/// The named machine `part` is held by (#260, the join-name line): one it
/// stands in, and still stands in whole with the part joined to any other
/// name, and with neither its join nor its name (its address, its video
/// node's host, the box it hangs from, another part's join to the
/// machine's name, its services' word, its own or by an address, keep it
/// there; its own join, or carrying the name others are joined to or a
/// service says, does not). Such a part takes no other machine name: joined to one, it
/// would stay and only rename the machine or give it a second name. `None`
/// for a part in no machine, in a machine with no name of its own yet, or
/// one a join would move out or that only its own join makes a machine (a
/// part alone joined to a PC's name, with what hangs from it).
pub fn held(parts: &[Part], joins: &[MachineJoin], part: &str) -> Option<String> {
    let i = parts
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(part))?;
    let now = group(parts, joins);
    let machine = now.iter().find(|m| m.parts.contains(&i))?;
    if !machine.named {
        return None;
    }
    // The joins with the part's own taken out.
    let others: Vec<MachineJoin> = joins
        .iter()
        .filter(|j| !j.part.eq_ignore_ascii_case(part))
        .cloned()
        .collect();
    // Joined to a name nobody has (a machine even alone, with what hangs
    // from it), and with no join and no name of its own (neither its own
    // join nor the name it carries for others' joins or a service's word
    // keeps it): every part of the machine is still in one machine with it
    // both ways.
    let moved: Vec<MachineJoin> = others
        .iter()
        .cloned()
        .chain(std::iter::once(MachineJoin {
            part: parts[i].name.clone(),
            machine: NOBODY.to_owned(),
        }))
        .collect();
    let mut nameless = parts.to_vec();
    nameless[i].name = NAMELESS.to_owned();
    let whole = |parts: &[Part], joins: &[MachineJoin]| {
        group(parts, joins)
            .iter()
            .any(|m| machine.parts.iter().all(|p| m.parts.contains(p)))
    };
    (whole(parts, &moved) && whole(&nameless, &others)).then(|| machine.name.clone())
}

/// Why `req` may not be stored (#260): a part it joins to another machine
/// name is [`held`] by its named machine, and the request is not that
/// machine's own rename (every part of it, with the name it had: "Set
/// name…"); a machine its services name (contract v2) takes no rename at
/// all. `None` when it may.
pub fn refused(parts: &[Part], joins: &[MachineJoin], req: &MachineSet) -> Option<String> {
    if req.machine.is_empty() {
        return None;
    }
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let asked = |name: &str| req.parts.iter().any(|p| same(p, name));
    let machines = group(parts, joins);
    // The machine's own rename: the name it had, every part of it.
    let whole = |m: &Machine| {
        req.was.as_deref().is_some_and(|w| same(w, &m.name))
            && m.parts.iter().all(|&i| asked(&parts[i].name))
    };
    let first = req.parts.iter().find_map(|part| {
        let machine = held(parts, joins, part)?;
        if same(&machine, &req.machine) {
            return None;
        }
        let m = machines.iter().find(|m| same(&m.name, &machine));
        // A machine its services name takes no other name from here.
        if m.is_some_and(|m| m.said) {
            return Some(said_words(part, &machine));
        }
        (!m.is_some_and(whole)).then(|| held_words(part, &machine))
    });
    first.or_else(|| renamed_by(parts, joins, req, &machines, &whole))
}

/// Why `req` would rename a named machine through one of its parts though
/// none is held: after it, a part it joins still stands with parts of the
/// machine that would stay without it (those not in its company when it
/// is joined to a name nobody has: what moves with it by its address, what
/// hangs from it and the box it hangs from, moves), under another name (a
/// name the machine already has a join to, from before its name was its
/// own).
fn renamed_by(
    parts: &[Part],
    joins: &[MachineJoin],
    req: &MachineSet,
    now: &[Machine],
    whole: &dyn Fn(&Machine) -> bool,
) -> Option<String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let asked = |i: usize| req.parts.iter().any(|p| same(p, &parts[i].name));
    // The joins with every part asked joined to `to`.
    let with = |to: &str| -> Vec<Machine> {
        let all: Vec<MachineJoin> = joins
            .iter()
            .filter(|j| !req.parts.iter().any(|p| same(p, &j.part)))
            .cloned()
            .chain(req.parts.iter().map(|p| MachineJoin {
                part: p.clone(),
                machine: to.to_owned(),
            }))
            .collect();
        group(parts, &all)
    };
    let (fresh, then) = (with(NOBODY), with(&req.machine));
    now.iter()
        .filter(|m| m.named && !whole(m) && !same(&m.name, &req.machine))
        .find_map(|m| {
            let part = m.parts.iter().copied().find(|&i| asked(i))?;
            // Joined to a name nobody has, the part is a machine even alone
            // (#260), so what hangs from it is in it: all of it moves.
            let company: Vec<usize> = fresh
                .iter()
                .find(|f| f.parts.contains(&part))
                .map_or_else(|| vec![part], |f| f.parts.clone());
            let rest: Vec<usize> = m
                .parts
                .iter()
                .copied()
                .filter(|i| !company.contains(i))
                .collect();
            then.iter()
                .find(|t| {
                    t.parts.contains(&part)
                        && rest.iter().any(|i| t.parts.contains(i))
                        && !same(&t.name, &m.name)
                })
                .map(|_| renames_words(&parts[part].name, &m.name, &req.machine))
        })
}

/// A refusal of [`refused`] for a join that would rename a machine through
/// one of its parts: the name asked, the part, the machine.
pub fn renames_words(part: &str, machine: &str, to: &str) -> String {
    format!("joined to {to}, {part} would rename the machine {machine}")
}

/// A refusal of [`refused`] for a machine its services name (contract v2):
/// the part and the machine.
pub fn said_words(part: &str, machine: &str) -> String {
    format!("{part} is in the machine {machine}, which its services name")
}

/// A refusal of [`refused`] in words: the part and the machine holding it.
pub fn held_words(part: &str, machine: &str) -> String {
    format!("{part} stays in the machine {machine} whatever its join")
}

#[cfg(test)]
mod tests;
