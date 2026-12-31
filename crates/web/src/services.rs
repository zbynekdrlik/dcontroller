//! Rig services on the Map (#197): a box per configured service, coloured
//! by the service's own health, standing under the box of its host when
//! the Map has one; a line per leg its status reports (#198), from its box
//! to what the leg reaches. Pure, so it is tested on the host.

use mcontrol_api::service::{Lamp, Link, MACHINE_APP, Service, programs};
use mcontrol_api::{Devices, VideoReport};

use crate::map::{self, Edge, Graph, LegLine, Node, NodeKind, Sel, State};

/// A service's state as the Map's colour: only a trouble that lasts (#345).
pub fn state_of(s: &Service) -> State {
    word_state(s.lasting().0)
}

/// Its trouble has not lasted yet (#345): the Map draws it as before, fine.
fn passing(s: &Service) -> bool {
    s.ill() && s.lasting().0 == "ok"
}

fn word_state(word: &str) -> State {
    match word {
        "ok" => State::Ok,
        "warn" => State::Warn,
        "bad" => State::Bad,
        _ => State::Unknown,
    }
}

/// The box of `host` on the map: a Dante device whose ARC address is that
/// IP or whose name it is, or a video node of that name. A host's first
/// label counts as its name (`cam2.lan` is `cam2`). Never an ASIO side, a
/// missing source or another service.
pub fn host_box(g: &Graph, host: &str, d: &Devices) -> Option<usize> {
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
    g.nodes.iter().position(|n| {
        matches!(n.kind, NodeKind::Device | NodeKind::Video) && (named(&n.name) || at_ip(&n.name))
    })
}

/// The box a leg's `to` names (#198): a Dante device, a video node, or
/// another service by its id or (when only one has it) its app; the names'
/// case aside. Never the leg's own service, never a leg's own box.
pub fn leg_target(g: &Graph, services: &[Service], from: usize, to: &str) -> Option<usize> {
    let by_app = || {
        let mut named = services
            .iter()
            .filter(|s| s.app.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(to)));
        match (named.next(), named.next()) {
            (Some(s), None) => map::service_node_of(g, &s.id),
            _ => None,
        }
    };
    map::node_of(g, to)
        .or_else(|| map::video_node_of(g, to))
        .or_else(|| map::service_node_of(g, to))
        .or_else(by_app)
        .filter(|&i| i != from)
}

/// The kind of a leg that takes another service's web page (#385).
pub const WEB: &str = "web";

/// The kind of a leg to a display its service shows a page on (#385).
pub const STAGE: &str = "stage";

/// The kind of a leg to a wall: Resolume Arena on another PC (presenter).
pub const WALL: &str = "resolume";

/// What a display or a wall that shows nothing of its service says.
pub const NOT_CONNECTED: &str = "not connected";

/// The box behind the host a web page is taken from (#385: vswitcher takes
/// presenter's pages by their address, `to` is the host it names): the
/// service listed at it, else the box whose page the rig knows there
/// (`Graph.sites`), a service before a device: a program's page is said on
/// both. Never the leg's own service.
fn web_target(g: &Graph, from: usize, to: &str) -> Option<usize> {
    let behind = || {
        g.sites
            .iter()
            .filter(|(host, _)| host.eq_ignore_ascii_case(to))
            .map(|(_, on)| on)
    };
    map::service_node_of(g, to)
        .or_else(|| map::service_node_of(g, &format!("{to}:80")))
        .or_else(|| behind().find_map(|on| map::service_node_of(g, on)))
        .or_else(|| {
            behind().find_map(|on| map::node_of(g, on).or_else(|| map::video_node_of(g, on)))
        })
        .filter(|&i| i != from)
}

/// A leg's state, on the Map and in its service's panel alike: its own
/// health as the service says it; a tally lamp on a weak WiFi (#265,
/// [`Lamp::weak`]; `lamps` is its service's [`Service::lamps`], none while
/// it does not answer) at least warn, with its signal in its words.
pub fn leg_state(lamps: &[Lamp], l: &Link) -> (State, Option<String>) {
    // Not in use (#345): no reading, a lamp's last signal none either.
    if l.off {
        return (State::Unknown, None);
    }
    let state = word_state(l.state());
    match lamps.iter().find(|x| x.id == l.id).and_then(Lamp::weak) {
        Some(dbm) => (state.max(State::Warn), Some(crate::lamps::weak_words(dbm))),
        // A leg in trouble says why in the service's own words (owner
        // 16.12.2026: a red line with only its latency said nothing).
        None if state >= State::Warn => (state, l.problems.first().cloned()),
        None => (state, None),
    }
}

/// Service `s`'s leg as it counts now (#345), on the Map and in the panel
/// alike: [`leg_state`], but nothing of a service whose PC is off (its last
/// status is no reading of now) nor of a picture's leg whose other end is
/// off (its line is not measured, [`map::end_off`], or was never read), and
/// no trouble while the service's own has not lasted yet.
pub fn leg_now(
    video: Option<&VideoReport>,
    services: &[Service],
    s: &Service,
    lamps: &[Lamp],
    l: &Link,
) -> (State, Option<String>) {
    let end_off = || match drawn(video, services, s, l) {
        Drawn::Video(id) => video.is_some_and(|v| {
            let mut line = v.connections.iter().filter(|c| c.id == id);
            line.any(|c| map::end_off(v, c))
        }),
        // A picture whose line was never read: the box it goes to, by the
        // leg's name. Any other leg is measured by who says it.
        Drawn::Own | Drawn::Nothing => {
            l.kind.eq_ignore_ascii_case("jpeg-xs") && video.is_some_and(|v| map::pc_off(v, &l.to))
        }
    };
    match leg_state(lamps, l) {
        _ if s.gone() || end_off() => (State::Unknown, None),
        (State::Warn | State::Bad, _) if passing(s) => (State::Ok, None),
        leg => leg,
    }
}

/// What service `s` is now, in a word, its colour and why, for its panel as
/// its box draws it (#345): switched off or its PC off is no trouble,
/// whatever its last status said.
pub fn now(s: &Service) -> (State, &'static str, String) {
    let (word, why) = s.lasting();
    if s.gone() {
        (State::Unknown, "offline", why)
    } else if s.off() && (!s.unreachable() || passing(s)) {
        (State::Unknown, "off", why)
    } else {
        (word_state(word), word, why)
    }
}

/// One service's legs into the graph: a line from its box (`from`) to what
/// each reaches, else to the output of another service it takes
/// ([`output`]), else to a small box of the leg's own under the service
/// (one per name: two legs to one phone share it). Coloured by the leg's
/// state ([`leg_state`]), an arrow per way; drawn like every other line,
/// labelled with its latency when the service names it (#213) and no style
/// of its kind: the kind leads its hover (#206, owner 7.12.2026). A weak
/// lamp's words are also its label (#265). A leg not in use (`Link::off`,
/// #345: a camera of the other venue in the hub's list) makes no box of its
/// own; to a box the Map has it is a grey line, "off" in its panel. A web
/// page's ([`WEB`]) goes to the box behind its host ([`web_target`]) or
/// nowhere.
fn with_legs(
    g: &mut Graph,
    services: &[Service],
    video: Option<&VideoReport>,
    s: &Service,
    from: usize,
) {
    let lamps = s.lamps().unwrap_or_default();
    for l in s.links() {
        let (state, weak) = leg_now(video, services, s, &lamps, &l);
        // A camera's JPEG XS leg is the strih's line of the same link (#289).
        match drawn(video, services, s, &l) {
            Drawn::Nothing => continue,
            // `drawn` reads the report `map::with_video` drew, so the line
            // is there; never a second line for it.
            Drawn::Video(id) => {
                if let Some(e) = g
                    .edges
                    .iter_mut()
                    .find(|e| e.sel == Sel::Video { id: id.clone() })
                {
                    let receives = video.is_some_and(|v| {
                        v.connections
                            .iter()
                            .any(|c| c.id == id && c.from_name().eq_ignore_ascii_case(&l.to))
                    });
                    let who = if receives { "receiver" } else { "sender" };
                    merge(e, s, state, weak, &l, who);
                }
                continue;
            }
            Drawn::Own => {}
        }
        if l.kind.eq_ignore_ascii_case(STAGE) {
            let to = screen_box(g, s, &l, state);
            let dark = g.nodes[to].gone;
            let state = if dark { State::Unknown } else { state };
            let words = dark.then(|| NOT_CONNECTED.to_owned());
            g.edges.push(line(s, from, to, &l, state, words, None));
            continue;
        }
        // A wall as a display: Arena is closed between events (PP,
        // 27.12.2026), and the event set names the walls it needs.
        let dark = state == State::Bad && l.kind.eq_ignore_ascii_case(WALL);
        let (state, weak) = if dark {
            (State::Unknown, None)
        } else {
            (state, weak)
        };
        let web = l.kind.eq_ignore_ascii_case(WEB);
        let to = if web {
            web_target(g, from, &l.to)
        } else {
            leg_target(g, services, from, &l.to)
        };
        let (to, own) = match to.or_else(|| output(g, services, s, &l)) {
            Some(i) => (i, false),
            // The internet has more hosts than the rig: one it does not
            // know is no box.
            None if l.off || web => continue,
            None => (own_box(g, from, &l), true),
        };
        if own && state >= State::Warn {
            // What the leg reaches has a box of its own (a sound card, a
            // screen): it is down with its leg, in its words (owner
            // 16.12.2026: "aby to bolo vidiet ze to zariadenie je down").
            // Two legs to one name share the box: the worst wins, and at
            // the same state a leg's words beat a bare state word.
            let n = &mut g.nodes[to];
            let bare = n.lines[0] == state.class();
            if n.health.is_none_or(|h| h < state)
                || (n.health == Some(state) && bare && weak.is_some())
            {
                n.health = Some(state);
                n.lines[0] = weak.clone().unwrap_or_else(|| state.class().to_owned());
            }
        }
        let words = weak
            .clone()
            .or_else(|| dark.then(|| NOT_CONNECTED.to_owned()))
            .or_else(|| l.off.then(|| "off".to_owned()));
        g.edges.push(line(s, from, to, &l, state, words, weak));
    }
}

/// Leg `l` of service `s` as a line of its own.
fn line(
    s: &Service,
    from: usize,
    to: usize,
    l: &Link,
    state: State,
    words: Option<String>,
    trouble: Option<String>,
) -> Edge {
    Edge {
        senders: Vec::new(),
        source_left: false,
        quiet: false,
        sel: Sel::Leg {
            service: s.id.clone(),
            id: l.id.clone(),
        },
        from,
        to,
        state,
        // Its latency when the service names it (#213: every line
        // carries its latency when it is known); else no label.
        label: l
            .latency_us
            .filter(|_| !s.gone() && !l.off)
            .map_or_else(String::new, map::ms_short),
        lost: None,
        title: l.title(),
        weight: (0, 0),
        uncarried: 0,
        leg: Some(LegLine {
            kind: l.kind.clone(),
            arrows: l.arrows(),
            entry: l
                .kind
                .eq_ignore_ascii_case(WALL)
                .then(|| entry_of(s, "walls", l))
                .flatten(),
        }),
        words,
        more: String::new(),
        trouble,
    }
}

/// The entry of leg `l`'s far end in the status of `s`: the one of `part`
/// with the leg's label.
fn entry_of(s: &Service, part: &str, l: &Link) -> Option<String> {
    let all = s.status[part].as_object()?;
    let (id, _) = all.iter().find(|(_, d)| d["label"] == l.detail.as_str())?;
    Some(format!("/{part}/{id}"))
}

/// The display at the end of leg `l` of `s` (#385), by its label: a box at
/// the top of the view, its address below its name. One that shows nothing
/// of its service is dark, whatever the reason: a TV without power is no
/// fault on a day with no event, and the event set names those it needs.
fn screen_box(g: &mut Graph, s: &Service, l: &Link, state: State) -> usize {
    let label = match l.detail.as_str() {
        "" => l.to.as_str(),
        d => d,
    };
    // Two of one label are told apart by their addresses.
    let taken = g.nodes.iter().any(|n| n.name.eq_ignore_ascii_case(label));
    let name = if taken { l.to.as_str() } else { label };
    let entry = entry_of(s, "stage_displays", l);
    let dark = state == State::Bad;
    g.nodes.push(Node {
        rx: 1,
        health: Some(if dark { State::Unknown } else { state }),
        gone: dark,
        at: Some(l.to.clone())
            .filter(|t| t != name)
            .into_iter()
            .collect(),
        entry,
        ..Node::new(name, NodeKind::Screen, [String::new(), String::new()])
    });
    g.nodes.len() - 1
}

/// How a rig service's leg is drawn on the Map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawn {
    /// A line of its own.
    Own,
    /// The video line of this id (#289).
    Video(String),
    /// Nothing: an end is a video node left out of the Map (#182), or the
    /// camera's service is off or not answering (the server keeps its last
    /// status: its leg says nothing of now, review 2 and 3 of PR #291).
    Nothing,
}

/// How a leg is drawn (#289, vstack#98): a camera's JPEG XS leg is the
/// strih's receive record of the same link (the `jxs` video line from the
/// camera to the leg's end), as is the leg of the strih's own program to
/// that camera or to the stream PC (#329), never a second line; with the camera or that
/// end left out of the Map (#182), or its service off or not answering,
/// it draws nothing; any other leg, or one with no video read, is its own
/// line. The camera is found by its names: the service's machine, its host
/// by name (`host_box`'s rule: an address is no name), and the video node
/// the report says runs at its host (`VideoNode.host`, #260) at the
/// service's own port (`VideoNode.port`: vcapture serves both on one), else
/// the only node there unless another service of that PC is listed at its
/// port: every service on a PC says the PC's name (contract §2), so on a PC
/// with two cameras the port tells them apart, and without it a leg stays
/// its own line.
pub fn drawn(video: Option<&VideoReport>, services: &[Service], s: &Service, l: &Link) -> Drawn {
    if !l.kind.eq_ignore_ascii_case("jpeg-xs") {
        return Drawn::Own;
    }
    if s.off() || s.unreachable() {
        return Drawn::Nothing;
    }
    let Some(v) = video else {
        return Drawn::Own;
    };
    // A vswitcher beside the OBS that cuts on its strih (#329) says nothing
    // of the lines OBS has.
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if s.app
        .as_deref()
        .is_some_and(|a| is(a, mcontrol_api::VSWITCHER))
        && v.nodes.iter().any(|n| {
            s.machine.as_ref().is_some_and(|m| is(&m.name, &n.name))
                && n.cuts() != Some(mcontrol_api::VSWITCHER)
        })
    {
        return Drawn::Nothing;
    }
    let by_name = s.host.parse::<std::net::IpAddr>().is_err();
    let short = s.host.split('.').next().unwrap_or(&s.host);
    // Its camera at its host: the node at its own port (vcapture serves
    // its video read and its status on one port), else the only node there
    // when no other service of that PC is listed at that node's port.
    let port =
        s.id.rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok());
    let at_host: Vec<&mcontrol_api::VideoNode> = v
        .nodes
        .iter()
        .filter(|n| {
            n.host
                .as_deref()
                .is_some_and(|h| h.eq_ignore_ascii_case(&s.host))
        })
        .collect();
    let by_port = at_host.iter().find(|n| n.port.is_some() && n.port == port);
    // A port another service of that PC is listed at is that one's camera:
    // of that PC by its host or by its machine's name (one listed by name,
    // the other by address).
    let same_pc = |o: &Service| {
        o.host.eq_ignore_ascii_case(&s.host)
            || matches!((&o.machine, &s.machine), (Some(a), Some(b)) if a.name.eq_ignore_ascii_case(&b.name))
    };
    let claimed = |p: Option<u16>| {
        p.is_some()
            && services
                .iter()
                .any(|o| o.id != s.id && same_pc(o) && port_of(&o.id) == p)
    };
    let lone = (at_host.len() == 1 && !claimed(at_host[0].port)).then(|| at_host[0]);
    let camera: Vec<&str> = s
        .machine
        .iter()
        .map(|m| m.name.as_str())
        .chain([s.host.as_str(), short].into_iter().filter(|_| by_name))
        .chain(by_port.copied().or(lone).map(|n| n.name.as_str()))
        .collect();
    // The service sends to the leg's end (a camera, a strih its program),
    // or receives from it (vswitcher its cameras, #329). Its `direction`
    // does not tell: vcapture says `up` for what it sends.
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let record = |name: &str| {
        v.connections.iter().find(|c| {
            c.direction == "in"
                && c.kind == "jxs"
                && ((same(&c.sink, &l.to) && same(c.from_name(), name))
                    || (same(&c.sink, name) && same(c.from_name(), &l.to)))
        })
    };
    match camera.iter().copied().find_map(record) {
        Some(c) if v.drawn().any(|d| d.id == c.id) => Drawn::Video(c.id.clone()),
        // Its line has an end left out (#182).
        Some(_) => Drawn::Nothing,
        None if v.left_out(&l.to) || camera.iter().any(|n| v.left_out(n)) => Drawn::Nothing,
        None => Drawn::Own,
    }
}

/// The port of a service's id (`host:port`), `None` without one.
fn port_of(id: &str) -> Option<u16> {
    id.rsplit_once(':').and_then(|(_, p)| p.parse().ok())
}

/// Where the service panel's row of a leg leads: its line, the video line
/// it is (#289), none when it draws nothing or is not in use (#345).
pub fn leg_hash(
    video: Option<&VideoReport>,
    services: &[Service],
    s: &Service,
    l: &Link,
) -> Option<String> {
    if l.off {
        return None;
    }
    match drawn(video, services, s, l) {
        Drawn::Own => Some(
            Sel::Leg {
                service: s.id.clone(),
                id: l.id.clone(),
            }
            .hash(),
        ),
        Drawn::Video(id) => Some(Sel::Video { id }.hash()),
        Drawn::Nothing => None,
    }
}

/// A camera's JPEG XS leg on the strih's line (#289): the line takes the
/// leg's state when it is worse, with the leg's words, so the strip lists
/// it as a video line's trouble (`map/problems.rs`); a sender's ok never
/// makes a line its receiver does not measure clean. Its hover says what
/// the sender says.
/// `who`: `sender`, or `receiver` for the program that takes it (#329).
fn merge(e: &mut Edge, s: &Service, state: State, weak: Option<String>, l: &Link, who: &str) {
    e.senders.push(map::Sender {
        service: s.id.clone(),
        leg: l.id.clone(),
        state,
        words: weak.clone(),
    });
    if state > e.state && (e.state != State::Unknown || state >= State::Warn) {
        let words = weak.unwrap_or_else(|| format!("the {who} says {}", l.state()));
        e.state = state;
        e.words = Some(words.clone());
        e.trouble = Some(words);
    }
    let said: Vec<&str> = std::iter::once(l.detail.as_str())
        .chain(l.problems.iter().map(String::as_str))
        .filter(|t| !t.is_empty())
        .collect();
    if !said.is_empty() {
        e.title.push_str(&format!(" · {who}: {}", said.join(" · ")));
    }
}

/// The output of another service that leg `l` of `s` takes (#329:
/// SongPlayer's NDI program into vswitcher): what comes to one service
/// (`up`) under the name and kind another sends it by (`down`) is one
/// connection. The box of the sender's leg, made when missing.
fn output(g: &mut Graph, services: &[Service], s: &Service, l: &Link) -> Option<usize> {
    if l.arrows() != (true, false) {
        return None;
    }
    let sent = |k: &Link| {
        k.arrows() == (false, true)
            && k.to.eq_ignore_ascii_case(&l.to)
            && k.kind.eq_ignore_ascii_case(&l.kind)
            && !k.off
    };
    let mut senders = services.iter().filter(|o| o.id != s.id);
    let (sender, leg) =
        senders.find_map(|o| Some((&o.id, o.links().into_iter().find(|k| sent(k))?)))?;
    let from = map::service_node_of(g, sender)?;
    Some(own_box(g, from, &leg))
}

/// The leg's own box under its service, made when missing.
fn own_box(g: &mut Graph, service: usize, l: &Link) -> usize {
    if let Some(i) = g.nodes.iter().position(|n| {
        n.kind == NodeKind::Leg && n.of == Some(service) && n.name.eq_ignore_ascii_case(&l.to)
    }) {
        return i;
    }
    g.nodes.push(Node {
        of: Some(service),
        ..Node::new(l.to.clone(), NodeKind::Leg, [String::new(), String::new()])
    });
    g.nodes.len() - 1
}

/// Service `s` on the box of the video node that is the same program
/// (#259): the node's words with the service's version, its health and
/// problem beside the node's own, off or not answering as a service's box.
fn on_node(n: &mut Node, s: &Service) {
    let gone = s.gone();
    let program = map::Program {
        id: s.id.clone(),
        app: s.name(),
        version: s.version.clone(),
        health: if gone { State::Unknown } else { state_of(s) },
        words: s.lasting().1,
    };
    let unreachable = s.unreachable() && !passing(s) && !gone;
    n.lines[0] = format!("video · {}", program.label());
    n.off = s.off() && !unreachable && !gone;
    n.unreachable = unreachable;
    n.gone = gone;
    n.program = Some(program);
}

/// Every service into the graph: its box (its name is its id), under its
/// host's box when there is one, its lines the app and version and its
/// first problem (or why it says nothing); then every service's legs, once
/// all the boxes a leg may reach are there. A service that is the program
/// of a video node with a box of its own (#259, `service::programs`: an
/// OBS's) gets none: what it says is on the node's box (`Node.program`),
/// the same rule as the machines' parts (`mcontrol_api::machines`).
pub fn with_services(
    g: &mut Graph,
    services: &[Service],
    d: &Devices,
    video: Option<&VideoReport>,
) {
    let programs = programs(video, services);
    for s in services {
        let node = programs
            .iter()
            .find(|(_, x)| x.id == s.id)
            .and_then(|(n, _)| map::video_node_of(g, n));
        if let Some(i) = node {
            on_node(&mut g.nodes[i], s);
            continue;
        }
        let of = host_box(g, &s.host, d);
        let app = match (&s.app, &s.version) {
            (Some(a), Some(v)) => format!("{a} {v}"),
            (Some(a), None) => a.clone(),
            _ => "service".to_owned(),
        };
        // Contract v2 (#260): switched off, or not answering. An off one
        // that is fine says "off" on its second line, as its row does.
        let gone = s.gone();
        let unreachable = s.unreachable() && !passing(s) && !gone;
        let off = s.off() && !unreachable && !gone;
        let (state, words) = s.lasting();
        let second = if off && state == "ok" {
            "off".to_owned()
        } else {
            of_the_pc(s, &words)
        };
        // Its machine's only voice for a service that does not run (#259),
        // while it answers: what it said before is old news.
        let problems = match s.app.as_deref() {
            Some(MACHINE_APP) if !s.unreachable() && !passing(s) => {
                s.problems.iter().skip(1).map(|p| of_the_pc(s, p)).collect()
            }
            _ => Vec::new(),
        };
        g.nodes.push(Node {
            health: Some(if gone { State::Unknown } else { state_of(s) }),
            app: s.app.clone(),
            problems,
            of,
            off,
            unreachable,
            gone,
            ..Node::new(s.id.clone(), NodeKind::Service, [app, second])
        });
    }
    for s in services {
        if let Some(from) = map::service_node_of(g, &s.id) {
            with_legs(g, services, video, s, from);
        }
    }
    map::quiet_lines(g);
    // A device past its PC's mDNS hub (#307).
    for name in crate::mdnshub::past(d, services) {
        if let Some(i) = map::node_of(g, name) {
            g.nodes[i].past_hub = true;
        }
    }
}

/// What machine service `s` says (contract v2 §4: `<id>: <what is wrong>`),
/// without the id when it is its own: then it is of the PC itself, no
/// service's (#345).
fn of_the_pc(s: &Service, words: &str) -> String {
    let own = s.status.get("services").and_then(|l| {
        l.as_array()?
            .iter()
            .find(|x| x.get("app").and_then(|a| a.as_str()) == Some(MACHINE_APP))?
            .get("id")?
            .as_str()
    });
    own.and_then(|id| words.strip_prefix(id)?.strip_prefix(": "))
        .unwrap_or(words)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{self, Sel};
    use mcontrol_api::Device;

    fn svc(id: &str, health: &str) -> Service {
        Service {
            id: id.into(),
            host: id.rsplit_once(':').unwrap().0.into(),
            app: Some("vdisplay".into()),
            version: Some("0.1.33".into()),
            health: Some(health.into()),
            problems: if health == "ok" {
                vec![]
            } else {
                vec!["NDI source not found".into()]
            },
            age_s: Some(1),
            ..Service::default()
        }
    }

    /// The lines among the rig's problems: name, words, state.
    fn lines_wrong(g: &Graph) -> Vec<(String, String, State)> {
        map::testkit::wrong(g)
            .into_iter()
            .filter(|w| w.0.contains(" → "))
            .collect()
    }

    fn graph() -> (Graph, Devices) {
        let d = Devices {
            devices: vec![Device {
                name: "stage-io".into(),
                address: "10.0.7.21:4440".into(),
                ..Device::default()
            }],
            ..Devices::default()
        };
        let mut g = map::build(&d, None, map::Span::default());
        g.nodes.push(Node::new(
            "cambox2",
            NodeKind::Video,
            ["video · cambox".into(), String::new()],
        ));
        (g, d)
    }

    #[test]
    fn a_service_stands_under_the_box_of_its_host_or_alone() {
        let (mut g, d) = graph();
        let services = [
            svc("cambox2.lan:8790", "warn"),
            svc("10.0.7.21:9000", "ok"),
            svc("10.9.9.9:8790", "bad"),
        ];
        with_services(&mut g, &services, &d, None);
        let cam = g.nodes.iter().position(|n| n.name == "cambox2").unwrap();
        let dev = map::node_of(&g, "stage-io").unwrap();
        let at = |id: &str| &g.nodes[map::service_node_of(&g, id).unwrap()];
        assert_eq!(
            at("cambox2.lan:8790").of,
            Some(cam),
            "a video node by its name"
        );
        assert_eq!(
            at("10.0.7.21:9000").of,
            Some(dev),
            "a Dante device by its IP"
        );
        assert_eq!(
            at("10.9.9.9:8790").of,
            None,
            "no box at that host: one of its own"
        );
        assert_eq!(at("cambox2.lan:8790").health, Some(State::Warn));
        assert_eq!(at("10.0.7.21:9000").health, Some(State::Ok));
        assert_eq!(at("10.9.9.9:8790").health, Some(State::Bad));
        assert_eq!(
            at("cambox2.lan:8790").lines,
            [
                "vdisplay 0.1.33".to_owned(),
                "NDI source not found".to_owned()
            ]
        );
        assert!(map::has(
            &g,
            &Sel::Service {
                id: "10.9.9.9:8790".into()
            }
        ));
        // An IP is never taken for a name by its first part.
        assert_eq!(host_box(&g, "10.0.7.22", &d), None);
    }

    #[test]
    fn a_service_box_is_coloured_by_its_health_carries_its_id_and_is_laid_out_under_its_host() {
        let (mut g, d) = graph();
        with_services(
            &mut g,
            &[svc("10.0.7.21:9000", "warn"), svc("10.9.9.9:1", "ok")],
            &d,
            None,
        );
        let p = map::layout(&g);
        let dev = map::node_of(&g, "stage-io").unwrap();
        let s = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        assert_eq!(p.nodes[s].x, p.nodes[dev].x, "in its host's column");
        assert!(p.nodes[s].y > p.nodes[dev].y, "under its host");
        let svg = map::svg(&g, &p, None);
        assert!(
            svg.contains(r#"<g class="node service warn" data-testid="map-node" data-node="10.0.7.21:9000" data-service="10.0.7.21:9000""#),
            "{svg}"
        );
        assert!(map::testkit::says(&svg, "vdisplay"), "{svg}");
        // A service that is no intercom is the Video view's (#213), never
        // the Audio one's, wherever its host stands.
        for id in ["10.9.9.9:1", "10.0.7.21:9000"] {
            let sel = Sel::Service { id: id.into() };
            assert!(map::has(&map::only(&g, map::Layer::Video), &sel), "{id}");
            assert!(!map::has(&map::only(&g, map::Layer::Audio), &sel), "{id}");
        }
    }

    #[test]
    fn a_service_in_trouble_stays_bright_with_problems_only_and_a_chosen_one_is_marked() {
        let (mut g, d) = graph();
        with_services(
            &mut g,
            &[svc("10.9.9.9:1", "bad"), svc("10.9.9.8:1", "ok")],
            &d,
            None,
        );
        let p = map::layout(&g);
        let show = map::Show {
            problems: true,
            ..map::Show::default()
        };
        let sel = Sel::Service {
            id: "10.9.9.8:1".into(),
        };
        let svg = map::svg_with(&g, &p, Some(&sel), &show);
        assert!(
            svg.contains(
                r#"<g class="node service bad" data-testid="map-node" data-node="10.9.9.9:1""#
            ),
            "{svg}"
        );
        // Ok is no colour of its own (#213): only trouble colours a frame.
        assert!(
            svg.contains(
                r#"<g class="node service sel calm" data-testid="map-node" data-node="10.9.9.8:1""#
            ),
            "{svg}"
        );
    }

    /// The intercom's hub at the stage box's address, with its legs.
    fn hub(links: serde_json::Value) -> Service {
        let mut s = svc("10.0.7.21:8790", "ok");
        s.app = Some("intercom".into());
        s.status = serde_json::json!({"app": "intercom", "health": "ok", "links": links});
        s
    }

    /// A vcapture status (vstack 1.9.8): its camera's JPEG XS leg; its
    /// machine named or not.
    fn vcapture(id: &str, machine: Option<&str>, links: serde_json::Value) -> Service {
        let mut s = svc(id, "ok");
        s.app = Some("vcapture".into());
        s.machine = machine.map(|m| mcontrol_api::service::ServiceMachine {
            name: m.into(),
            addresses: vec![id.rsplit_once(':').unwrap().0.into()],
        });
        s.status = serde_json::json!({"app": "vcapture", "health": "ok", "links": links});
        s
    }

    fn jxs_leg(health: &str, problems: &[&str]) -> serde_json::Value {
        serde_json::json!([{"id": "jxs", "to": "strih-snv", "kind": "jpeg-xs",
            "direction": "up", "health": health, "problems": problems,
            "detail": "4 bpp (cap 4) · 30.0 fps · lost 0/5 s"}])
    }

    const CAM2: &str = "jxs:strih-snv:JXS cam2 src";
    const CAM2_NDI: &str = "ndi:strih-snv:NDI cam2";
    const CAM4: &str = "jxs:strih-snv:JXS cam4 src";

    /// The strih's receive records (#289): cam2 by NDI (listed first) and
    /// by JPEG XS, cam3 by JPEG XS, cam4 by JPEG XS with no figure yet.
    fn strih_video() -> mcontrol_api::VideoReport {
        use mcontrol_api::{VideoConn, VideoNode, VideoReport};
        let node = |name: &str, kind: &str| VideoNode {
            name: name.into(),
            kind: kind.into(),
            ..VideoNode::default()
        };
        let input = |cam: &str, kind: &str, latency_ms: Option<f64>| VideoConn {
            id: format!("{kind}:strih-snv:{} {cam} src", kind.to_uppercase()),
            node: "strih-snv".into(),
            sink: "strih-snv".into(),
            sink_input: format!("{} {cam} src", kind.to_uppercase()),
            source: cam.into(),
            kind: kind.into(),
            direction: "in".into(),
            latency_ms,
            ..VideoConn::default()
        };
        let mut ndi = input("cam2", "ndi", Some(5.0));
        ndi.id = CAM2_NDI.into();
        VideoReport {
            nodes: ["cam2", "cam3", "cam4", "cam5"]
                .map(|c| node(c, "cambox"))
                .into_iter()
                .chain([node("strih-snv", "obs")])
                .collect(),
            connections: vec![
                ndi,
                input("cam2", "jxs", Some(70.0)),
                input("cam3", "jxs", Some(70.0)),
                input("cam4", "jxs", None),
            ],
            ..VideoReport::default()
        }
    }

    /// The graph as the page builds it: video lines, then the services.
    fn video_rig(v: &mcontrol_api::VideoReport, services: &[Service]) -> Graph {
        let d = Devices::default();
        let mut g = map::build(&d, None, map::Span::default());
        map::with_video(&mut g, v, map::Span::H1);
        with_services(&mut g, services, &d, Some(v));
        g
    }

    fn video_line<'a>(g: &'a Graph, id: &str) -> &'a Edge {
        g.edges
            .iter()
            .find(|e| e.sel == Sel::Video { id: id.into() })
            .unwrap()
    }

    fn legs_of(g: &Graph, id: &str) -> usize {
        g.edges
            .iter()
            .filter(|e| matches!(&e.sel, Sel::Leg { service, .. } if service == id))
            .count()
    }

    #[test]
    fn a_cameras_jpeg_xs_leg_and_the_strihs_receive_record_are_one_line() {
        // #289 (vstack#98): vcapture's leg and the strih's JPEG XS record of
        // the same camera -> strih link are one line, the sender's warning
        // on it as the strip counts a video line's quality (#245).
        let cap = "the receiver caps the link at 4 bpp";
        let services = [
            vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("warn", &[cap])),
            // A camera on the older program: no leg.
            vcapture("10.77.9.63:8896", Some("cam3"), serde_json::json!([])),
            // A leg the strih does not report: drawn on its own.
            vcapture("10.77.9.65:8896", Some("cam5"), jxs_leg("ok", &[])),
        ];
        let v = strih_video();
        let g = video_rig(&v, &services);
        assert_eq!(legs_of(&g, "10.77.9.62:8896"), 0);
        let cam2 = video_line(&g, CAM2);
        assert_eq!(cam2.state, State::Warn);
        assert_eq!(cam2.words.as_deref(), Some(cap));
        assert_eq!(cam2.trouble.as_deref(), Some(cap));
        assert!(
            cam2.title
                .ends_with(" · sender: 4 bpp (cap 4) · 30.0 fps · lost 0/5 s · the receiver caps the link at 4 bpp"),
            "{}",
            cam2.title
        );
        // Its NDI line is another flow: untouched.
        let ndi = video_line(&g, CAM2_NDI);
        assert_eq!((ndi.state, ndi.words.is_none()), (State::Ok, true));
        assert!(!ndi.title.contains("sender"), "{}", ndi.title);
        assert_eq!(
            lines_wrong(&g),
            [("cam2 → strih-snv".to_owned(), cap.to_owned(), State::Warn)]
        );
        assert_eq!(
            video_line(&g, "jxs:strih-snv:JXS cam3 src").state,
            State::Ok
        );
        assert_eq!(legs_of(&g, "10.77.9.65:8896"), 1);
    }

    #[test]
    fn the_legs_of_a_strihs_own_vswitcher_are_the_lines_it_receives_and_sends() {
        // #329: vswitcher 0.10.0's links, its cameras and its program.
        let link = |id: &str, to: &str, way: &str, problems: &[&str]| {
            serde_json::json!({"id": id, "to": to, "kind": "jpeg-xs", "direction": way,
                "health": if problems.is_empty() { "ok" } else { "warn" },
                "problems": problems, "detail": "0.0.0.0:7002"})
        };
        let mut s = svc("10.77.9.22:8780", "ok");
        s.app = Some("vswitcher".into());
        s.machine = Some(mcontrol_api::service::ServiceMachine {
            name: "strih-snv".into(),
            addresses: vec![],
        });
        s.status = serde_json::json!({"app": "vswitcher", "links": [
            link("camera/cam2", "cam2", "up", &[]),
            link("camera/cam3", "cam3", "up", &["bez obrazu"]),
            link("program", "stream-snv", "down", &[]),
        ]});
        let mut v = strih_video();
        v.nodes[4].kind = "vswitcher".into();
        const PGM: &str = "jxs:stream-snv:JXS PGM src";
        v.connections.push(mcontrol_api::VideoConn {
            id: PGM.into(),
            node: "stream-snv".into(),
            sink: "stream-snv".into(),
            source: "strih-snv".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(893.0),
            ..mcontrol_api::VideoConn::default()
        });
        let g = video_rig(&v, std::slice::from_ref(&s));
        assert_eq!(legs_of(&g, "10.77.9.22:8780"), 0, "no second line");
        let cam2 = video_line(&g, CAM2);
        assert_eq!(cam2.state, State::Ok);
        assert!(
            cam2.title.ends_with(" · receiver: 0.0.0.0:7002"),
            "{}",
            cam2.title
        );
        let cam3 = video_line(&g, "jxs:strih-snv:JXS cam3 src");
        assert_eq!(
            (cam3.state, cam3.words.as_deref()),
            (State::Warn, Some("bez obrazu"))
        );
        assert!(video_line(&g, PGM).title.contains(" · sender: "));
        // Tried beside the OBS that cuts, it says nothing of OBS's lines.
        v.nodes[4].kind = "obs".into();
        let g = video_rig(&v, &[s]);
        assert_eq!(legs_of(&g, "10.77.9.22:8780"), 0, "no line of its own");
        let cam3 = video_line(&g, "jxs:strih-snv:JXS cam3 src");
        assert_eq!((cam3.state, cam3.words.as_deref()), (State::Ok, None));
        assert!(!cam3.title.contains("receiver"), "{}", cam3.title);
    }

    /// SongPlayer's NDI output and the strih that takes it (#329): the two
    /// legs of one name are one connection, a line from the sender's row.
    #[test]
    fn what_a_service_takes_of_another_ones_output_is_a_line_from_that_output() {
        let link = |id: &str, way: &str, health: &str, problems: &[&str]| {
            serde_json::json!([{"id": id, "to": "SP-program", "kind": "ndi",
                "direction": way, "health": health, "problems": problems}])
        };
        let on = |id: &str, app: &str, pc: &str, links: serde_json::Value| {
            let mut s = svc(id, "ok");
            s.app = Some(app.into());
            s.machine = Some(mcontrol_api::service::ServiceMachine {
                name: pc.into(),
                addresses: vec![],
            });
            s.status = serde_json::json!({"app": app, "links": links});
            s
        };
        let player = on(
            "10.77.9.21:8920",
            "songplayer",
            "resolume-snv",
            link("ndi-sp-program", "down", "ok", &[]),
        );
        let strih = |health: &str, problems: &[&str]| {
            on(
                "10.77.9.22:8780",
                "vswitcher",
                "strih-snv",
                link("source/sp-program", "up", health, problems),
            )
        };
        let rig = |services: &[Service]| {
            let d = Devices::default();
            let mut g = map::build(&d, None, map::Span::default());
            with_services(&mut g, services, &d, None);
            let mut g = map::machines::with_machines(&g, &d, None, services, &[]);
            map::machines::rows::settle(&mut g);
            g
        };
        let ok = strih("ok", &[]);
        // Whichever is listed first.
        for services in [[player.clone(), ok.clone()], [ok.clone(), player.clone()]] {
            let g = rig(&services);
            let outputs: Vec<usize> = (0..g.nodes.len())
                .filter(|&i| g.nodes[i].kind == NodeKind::Leg)
                .collect();
            let [output] = outputs[..] else {
                panic!("one row for one output: {outputs:?}");
            };
            let of = |id: &str| map::service_node_of(&g, id).unwrap();
            assert_eq!(g.nodes[output].of, Some(of("10.77.9.21:8920")));
            let taken = g
                .edges
                .iter()
                .find(|e| e.from == of("10.77.9.22:8780"))
                .unwrap();
            assert_eq!((taken.to, taken.state), (output, State::Ok));
            // The arrow at the strih, the line drawn; the sender's own leg
            // to its row is none.
            assert_eq!(taken.leg.as_ref().unwrap().arrows, (true, false));
            let p = map::layout(&g);
            let drawn = map::svg(&g, &p, None);
            assert_eq!(drawn.matches(r#"data-testid="map-edge""#).count(), 1);
            // Its row chooses the sender's leg.
            assert!(matches!(&g.nodes[output].leg,
                Some((Sel::Leg { id, .. }, State::Ok)) if id == "ndi-sp-program"));
        }
        // What does not arrive is the line's trouble, not the sender's row's.
        let g = rig(&[player, strih("bad", &["no picture"])]);
        let output = (0..g.nodes.len())
            .find(|&i| g.nodes[i].kind == NodeKind::Leg)
            .unwrap();
        assert!(matches!(&g.nodes[output].leg, Some((_, State::Ok))));
        assert_eq!(
            lines_wrong(&g)
                .iter()
                .map(|w| (w.1.as_str(), w.2))
                .collect::<Vec<_>>(),
            [("no picture", State::Bad)]
        );
        // Nobody says that they send it: a row of its own, as before.
        let g = rig(&[ok]);
        let output = g.nodes.iter().find(|n| n.kind == NodeKind::Leg).unwrap();
        assert_eq!(output.of, map::service_node_of(&g, "10.77.9.22:8780"));
    }

    #[test]
    fn a_worse_receive_record_keeps_its_words_and_a_senders_ok_measures_nothing() {
        let mut v = strih_video();
        v.connections[1].lost_1h = 12;
        let warn = vcapture(
            "10.77.9.62:8896",
            Some("cam2"),
            jxs_leg("warn", &["the automatic bpp stepped down to 3 (loss)"]),
        );
        let g = video_rig(&v, &[warn]);
        let cam2 = video_line(&g, CAM2);
        assert_eq!((cam2.state, cam2.words.as_deref()), (State::Bad, None));
        assert!(cam2.lost.is_some());
        assert!(
            cam2.title.contains(" · sender: 4 bpp (cap 4) · 30.0 fps · lost 0/5 s · the automatic bpp stepped down to 3 (loss)"),
            "an equal or lower sender still says itself in the hover: {}",
            cam2.title
        );
        // A record with no figure is not measured: a sender's ok does not
        // make it clean; a sender's fault does make it red.
        let v = strih_video();
        let ok = vcapture("10.77.9.64:8896", Some("cam4"), jxs_leg("ok", &[]));
        let g = video_rig(&v, &[ok]);
        assert_eq!(video_line(&g, CAM4).state, State::Unknown);
        assert_eq!(legs_of(&g, "10.77.9.64:8896"), 0);
        let bad = vcapture(
            "10.77.9.64:8896",
            Some("cam4"),
            jxs_leg("bad", &["no picture"]),
        );
        let g = video_rig(&v, &[bad]);
        let cam4 = video_line(&g, CAM4);
        assert_eq!(
            (cam4.state, cam4.words.as_deref()),
            (State::Bad, Some("no picture"))
        );
        assert_eq!(
            lines_wrong(&g),
            [(
                "cam4 → strih-snv".to_owned(),
                "no picture".to_owned(),
                State::Bad
            )]
        );
    }

    #[test]
    fn a_merged_leg_counts_once_and_a_bare_bad_sender_says_so() {
        let v = strih_video();
        let services = [
            vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("bad", &[])),
            vcapture(
                "10.77.9.65:8896",
                Some("cam5"),
                jxs_leg("warn", &["starting"]),
            ),
        ];
        let g = video_rig(&v, &services);
        assert_eq!(
            video_line(&g, CAM2).words.as_deref(),
            Some("the sender says bad")
        );
        // The strip: the merged leg is its video line's, never a leg too.
        let said: Vec<String> = lines_wrong(&g).into_iter().map(|w| w.1).collect();
        assert_eq!(said, ["the sender says bad", "starting"]);
    }

    #[test]
    fn a_camera_is_its_machine_or_its_host_and_one_left_out_draws_no_leg() {
        let v = strih_video();
        // No machine said: the host's name is the camera's; the kind's case
        // aside.
        let mut by_host = vcapture("cam2.lan:8896", None, jxs_leg("warn", &["x"]));
        by_host.status["links"][0]["kind"] = "JPEG-XS".into();
        let g = video_rig(&v, std::slice::from_ref(&by_host));
        assert_eq!(legs_of(&g, "cam2.lan:8896"), 0);
        assert_eq!(video_line(&g, CAM2).state, State::Warn);
        // An address is no name: nothing to merge with.
        let by_ip = vcapture("10.77.9.62:8896", None, jxs_leg("warn", &["x"]));
        let g = video_rig(&v, std::slice::from_ref(&by_ip));
        assert_eq!(legs_of(&g, "10.77.9.62:8896"), 1);
        assert_eq!(video_line(&g, CAM2).state, State::Ok);
        // Another kind of leg to the strih is never its video line.
        let mut other = vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("warn", &["x"]));
        other.status["links"][0]["kind"] = "ndi".into();
        let g = video_rig(&v, std::slice::from_ref(&other));
        assert_eq!(legs_of(&g, "10.77.9.62:8896"), 1);
        assert_eq!(video_line(&g, CAM2_NDI).state, State::Ok);
        // The panel's row opens the line the leg is.
        let cam2 = vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("ok", &[]));
        let l = &cam2.links()[0];
        assert_eq!(
            leg_hash(Some(&v), &[], &cam2, l),
            Some(Sel::Video { id: CAM2.into() }.hash())
        );
        assert_eq!(
            leg_hash(None, &[], &cam2, l),
            Some(
                Sel::Leg {
                    service: "10.77.9.62:8896".into(),
                    id: "jxs".into()
                }
                .hash()
            )
        );
        // A camera or a strih left out of the Map (#182): no line at all.
        for out in ["CAM2", "strih-snv"] {
            let mut v = strih_video();
            v.left_out = vec![out.into()];
            let g = video_rig(&v, std::slice::from_ref(&cam2));
            assert_eq!(legs_of(&g, "10.77.9.62:8896"), 0, "{out}");
            assert!(
                !g.nodes.iter().any(|n| n.kind == NodeKind::Leg),
                "{out}: no box of the leg's own"
            );
            assert_eq!(leg_hash(Some(&v), &[], &cam2, l), None, "{out}");
        }
    }

    #[test]
    fn a_sender_that_stopped_answering_leaves_its_line_as_the_strih_reads_it() {
        // Review 2 of PR #291: the server keeps the last status of a
        // service that stopped answering; its old leg says nothing now.
        let v = strih_video();
        for off in [false, true] {
            let mut cam2 = vcapture(
                "10.77.9.62:8896",
                Some("cam2"),
                jxs_leg("bad", &["no picture"]),
            );
            if off {
                cam2.state = Some("off".into());
                assert!(cam2.off());
            } else {
                cam2.error = Some("connection refused".into());
                assert!(cam2.unreachable());
            }
            let g = video_rig(&v, std::slice::from_ref(&cam2));
            let line = video_line(&g, CAM2);
            assert_eq!(
                (line.state, line.words.as_deref()),
                (State::Ok, None),
                "off {off}"
            );
            assert!(!line.title.contains("sender"), "{}", line.title);
            assert_eq!(legs_of(&g, "10.77.9.62:8896"), 0, "never a second line");
            assert!(lines_wrong(&g).is_empty());
        }
        // A report the graph was not built from: no line of its own either.
        let cam2 = vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("warn", &["x"]));
        let d = Devices::default();
        let mut g = map::build(&d, None, map::Span::default());
        with_services(&mut g, std::slice::from_ref(&cam2), &d, Some(&v));
        assert_eq!(legs_of(&g, "10.77.9.62:8896"), 0);
    }

    #[test]
    fn a_camera_is_also_the_video_node_at_the_services_address_and_its_row_says_the_leg() {
        // Review 2 of PR #291: SNV lists its services by address and a
        // machine may be named otherwise; `/api/video` gives each node's
        // host.
        let mut v = strih_video();
        v.nodes[0].host = Some("10.77.9.62".into());
        let cap = "the receiver caps the link at 4 bpp";
        let cam2 = vcapture("10.77.9.62:8896", Some("camera-2"), jxs_leg("warn", &[cap]));
        let mut g = video_rig(&v, std::slice::from_ref(&cam2));
        assert_eq!(legs_of(&g, "10.77.9.62:8896"), 0);
        assert_eq!(video_line(&g, CAM2).state, State::Warn);
        // Its row in its PC box says the leg as it would any other leg.
        crate::map::machines::rows::settle(&mut g);
        let at = map::service_node_of(&g, "10.77.9.62:8896").unwrap();
        assert_eq!(
            g.nodes[at].leg_lines,
            vec![(State::Warn, format!("jxs: {cap}"))]
        );
        let fine = vcapture("10.77.9.62:8896", Some("camera-2"), jxs_leg("ok", &[]));
        let mut g = video_rig(&v, std::slice::from_ref(&fine));
        crate::map::machines::rows::settle(&mut g);
        let at = map::service_node_of(&g, "10.77.9.62:8896").unwrap();
        assert_eq!(
            g.nodes[at].leg_lines,
            vec![(State::Ok, "jxs: 1 link ok".to_owned())]
        );
    }

    #[test]
    fn a_silent_cameras_leg_is_never_drawn_and_two_cameras_on_one_pc_keep_their_own_lines() {
        // Review 3 of PR #291. A vcapture that stopped answering with no
        // receive record of the strih: its stale leg is no line either.
        let v = strih_video();
        let mut cam5 = vcapture("10.77.9.65:8896", Some("cam5"), jxs_leg("ok", &[]));
        cam5.error = Some("connection refused".into());
        assert!(cam5.unreachable());
        let g = video_rig(&v, std::slice::from_ref(&cam5));
        assert_eq!(legs_of(&g, "10.77.9.65:8896"), 0);
        assert!(!g.nodes.iter().any(|n| n.kind == NodeKind::Leg));
        assert!(lines_wrong(&g).is_empty());
        assert_eq!(leg_hash(Some(&v), &[], &cam5, &cam5.links()[0]), None);
        // Two cameras on one PC (one host): each vcapture is its own
        // machine's camera, never the first node at the host; a node left
        // out there leaves the other's line alone.
        let mut v = strih_video();
        v.nodes[0].host = Some("10.77.9.70".into());
        v.nodes[1].host = Some("10.77.9.70".into());
        let warn = |id: &str, m: &str| vcapture(id, Some(m), jxs_leg("warn", &[m]));
        let (a, b) = (
            warn("10.77.9.70:8896", "cam3"),
            warn("10.77.9.70:8897", "cam2"),
        );
        let g = video_rig(&v, &[a.clone(), b.clone()]);
        assert_eq!(video_line(&g, CAM2).trouble.as_deref(), Some("cam2"));
        assert_eq!(
            video_line(&g, "jxs:strih-snv:JXS cam3 src")
                .trouble
                .as_deref(),
            Some("cam3")
        );
        let mut out = v.clone();
        out.left_out = vec!["cam2".into()];
        let g = video_rig(&out, std::slice::from_ref(&a));
        assert_eq!(
            video_line(&g, "jxs:strih-snv:JXS cam3 src").state,
            State::Warn,
            "cam2 left out at the same host takes nothing from cam3"
        );
        // One record told by two listings (by address and by name): both
        // rows say the leg.
        let by_ip = vcapture("10.77.9.62:8896", Some("cam2"), jxs_leg("ok", &[]));
        let by_name = vcapture("cam2.lan:8896", Some("cam2"), jxs_leg("ok", &[]));
        let mut g = video_rig(&strih_video(), &[by_ip, by_name]);
        crate::map::machines::rows::settle(&mut g);
        for id in ["10.77.9.62:8896", "cam2.lan:8896"] {
            let at = map::service_node_of(&g, id).unwrap();
            assert_eq!(
                g.nodes[at].leg_lines,
                vec![(State::Ok, "jxs: 1 link ok".to_owned())],
                "{id}"
            );
        }
    }

    #[test]
    fn a_pc_with_two_cameras_merges_by_the_camera_alone_and_one_left_out_stays_out() {
        // Review 4 of PR #291: every service on a box says the PC's name
        // (contract §2: `mediabox-besiedka-snv`), so on a PC with two
        // cameras neither the machine nor the host tells which camera a
        // leg is: it stays its own line, never the first camera's.
        let mut v = strih_video();
        v.nodes[0].host = Some("10.77.9.70".into());
        v.nodes[1].host = Some("10.77.9.70".into());
        let pc = |id: &str| vcapture(id, Some("mediabox-x"), jxs_leg("warn", &["x"]));
        let (a, b) = (pc("10.77.9.70:8896"), pc("10.77.9.70:8897"));
        let g = video_rig(&v, &[a, b]);
        assert_eq!(legs_of(&g, "10.77.9.70:8896"), 1);
        assert_eq!(legs_of(&g, "10.77.9.70:8897"), 1);
        assert_eq!(video_line(&g, CAM2).state, State::Ok);
        assert!(video_line(&g, CAM2).senders.is_empty());
        // The one camera at its host is its camera; left out (#182) with no
        // record of the strih, it draws nothing.
        let mut v = strih_video();
        v.nodes[3].host = Some("10.77.9.75".into());
        v.left_out = vec!["cam5".into()];
        let lone = vcapture(
            "10.77.9.75:8896",
            Some("mediabox-y"),
            jxs_leg("warn", &["x"]),
        );
        let g = video_rig(&v, std::slice::from_ref(&lone));
        assert_eq!(legs_of(&g, "10.77.9.75:8896"), 0);
        assert!(lines_wrong(&g).is_empty());
    }

    #[test]
    fn two_cameras_on_one_pc_are_told_apart_by_the_port_of_their_video_node() {
        // Review 5 of PR #291: vcapture serves its video read and its
        // status on one port, so on a PC with two cameras the node at the
        // service's port is its camera, also while another camera of that
        // PC has no node in the report yet.
        let mut v = strih_video();
        for (k, port) in [(0, 8896), (1, 8897)] {
            v.nodes[k].host = Some("10.77.9.70".into());
            v.nodes[k].port = Some(port);
        }
        let pc = |id: &str, m: &str| vcapture(id, Some("mediabox-x"), jxs_leg("warn", &[m]));
        let g = video_rig(
            &v,
            &[pc("10.77.9.70:8896", "a"), pc("10.77.9.70:8897", "b")],
        );
        assert_eq!(video_line(&g, CAM2).trouble.as_deref(), Some("a"));
        assert_eq!(
            video_line(&g, "jxs:strih-snv:JXS cam3 src")
                .trouble
                .as_deref(),
            Some("b")
        );
        // The second camera not in the report: its leg is its own line,
        // never the first camera's.
        let mut one = v.clone();
        one.nodes.remove(1);
        let g = video_rig(
            &one,
            &[pc("10.77.9.70:8896", "a"), pc("10.77.9.70:8897", "b")],
        );
        assert_eq!(video_line(&g, CAM2).trouble.as_deref(), Some("a"));
        assert_eq!(legs_of(&g, "10.77.9.70:8897"), 1);
    }

    #[test]
    fn the_one_camera_of_a_pc_is_its_whatever_port_its_list_names() {
        // Review 6 of PR #291: a camera's node is listed at camera-box's
        // port (8899) while its vcapture is listed at 8896, on a PC whose
        // services say the PC's name: still its one camera. A port another
        // service of that PC is listed at is that service's camera.
        let mut v = strih_video();
        v.nodes[0].host = Some("10.77.9.70".into());
        v.nodes[0].port = Some(8899);
        let one = vcapture(
            "10.77.9.70:8896",
            Some("mediabox-x"),
            jxs_leg("warn", &["a"]),
        );
        let g = video_rig(&v, std::slice::from_ref(&one));
        assert_eq!(legs_of(&g, "10.77.9.70:8896"), 0);
        assert_eq!(video_line(&g, CAM2).trouble.as_deref(), Some("a"));
        let other = vcapture("10.77.9.70:8899", Some("mediabox-x"), jxs_leg("ok", &[]));
        let g = video_rig(&v, &[one, other]);
        assert_eq!(legs_of(&g, "10.77.9.70:8896"), 1, "8899 is the other's");
    }

    #[test]
    fn a_port_is_claimed_by_a_service_of_the_same_pc_by_its_name_or_its_host_only() {
        // Review 7 of PR #291: the other service of the PC is listed by
        // name, this one by address: one PC by its machine name. A service
        // of another PC at that port claims nothing.
        let mut v = strih_video();
        v.nodes[1].host = Some("10.77.9.70".into());
        v.nodes[1].port = Some(8897);
        let a = vcapture(
            "10.77.9.70:8896",
            Some("mediabox-x"),
            jxs_leg("warn", &["a"]),
        );
        let mut b = vcapture(
            "mediabox-x.lan:8897",
            Some("mediabox-x"),
            jxs_leg("ok", &[]),
        );
        b.host = "mediabox-x.lan".into();
        let g = video_rig(&v, &[a.clone(), b]);
        assert_eq!(legs_of(&g, "10.77.9.70:8896"), 1, "cam3 is the other's");
        let elsewhere = vcapture("10.77.9.71:8897", Some("mediabox-y"), jxs_leg("ok", &[]));
        let g = video_rig(&v, &[a.clone(), elsewhere.clone()]);
        assert_eq!(
            legs_of(&g, "10.77.9.70:8896"),
            0,
            "another PC's port is no claim"
        );
        // The panel's row follows the same rule with every service.
        let l = &a.links()[0];
        assert_eq!(
            leg_hash(Some(&v), &[a.clone(), elsewhere], &a, l),
            Some(
                Sel::Video {
                    id: "jxs:strih-snv:JXS cam3 src".into()
                }
                .hash()
            )
        );
        let mut c = vcapture("10.77.9.70:8897", Some("mediabox-x"), jxs_leg("ok", &[]));
        c.host = "10.77.9.70".into();
        assert_eq!(
            leg_hash(Some(&v), &[a.clone(), c], &a, l),
            Some(
                Sel::Leg {
                    service: a.id.clone(),
                    id: "jxs".into()
                }
                .hash()
            )
        );
    }

    #[test]
    fn a_web_page_comes_from_the_service_behind_its_host_and_an_unknown_host_is_no_box() {
        // As SNV's strih names them (#385): by the service's own name, by
        // its published name, with a port, a page of a PC, and two hosts the
        // rig does not know, one of them in trouble.
        let web = |to: &str, health: &str| {
            serde_json::json!({"id": format!("web/{to}"), "to": to, "kind": "web",
                "direction": "up", "health": health, "detail": "Bible"})
        };
        let hosts = [
            ("presenter-snv.lan", "ok"),
            ("PRSNV.example.org", "warn"),
            ("songs-snv.lan:8940", "ok"),
            ("ableset.example.org", "ok"),
            ("presenter.lan", "bad"),
            ("songs-snv.lan", "ok"),
            ("intercom.example.org", "ok"),
        ];
        let links = hosts.map(|(to, health)| web(to, health));
        let services = [
            hub(serde_json::json!(links)),
            svc("presenter-snv.lan:80", "ok"),
            svc("10.0.9.26:8940", "ok"),
        ];
        let page = |on: &str, url: &str, local: &str| mcontrol_api::Page {
            on: on.into(),
            url: url.into(),
            local: vec![local.into()],
            ..mcontrol_api::Page::default()
        };
        let (mut g, d) = graph();
        g.sites = map::address::sites(&mcontrol_api::Addresses {
            pages: vec![
                // Its Dante device has the page too: the line is the service's.
                page(
                    "stage-io",
                    "https://prsnv.example.org/",
                    "http://presenter-snv.lan/",
                ),
                page(
                    "presenter-snv.lan:80",
                    "https://prsnv.example.org/",
                    "http://presenter-snv.lan/",
                ),
                page("10.0.9.26:8940", "", "http://songs-snv.lan:8940/"),
                page(
                    "cambox2",
                    "https://ableset.example.org/",
                    "http://10.0.7.30/",
                ),
                page(
                    "10.0.7.21:8790",
                    "https://intercom.example.org/",
                    "http://10.0.7.21:8790/",
                ),
            ],
            ..Default::default()
        });
        let boxes = g.nodes.len() + services.len();
        with_services(&mut g, &services, &d, None);
        assert_eq!(g.nodes.len(), boxes, "no box for a host of the internet");
        let lines: Vec<(String, &str, State)> = (g.edges.iter())
            .filter_map(|e| match &e.sel {
                Sel::Leg { id, .. } => Some((id.clone(), g.nodes[e.to].name.as_str(), e.state)),
                _ => None,
            })
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "web/presenter-snv.lan".into(),
                    "presenter-snv.lan:80",
                    State::Ok
                ),
                (
                    "web/PRSNV.example.org".into(),
                    "presenter-snv.lan:80",
                    State::Warn
                ),
                ("web/songs-snv.lan:8940".into(), "10.0.9.26:8940", State::Ok),
                ("web/ableset.example.org".into(), "cambox2", State::Ok),
            ]
        );
        let e = g.edges.iter().find(|e| e.leg.is_some()).unwrap();
        assert_eq!(e.leg.as_ref().unwrap().arrows, (true, false));
    }

    #[test]
    fn a_leg_reaches_the_box_the_map_knows_else_one_of_its_own() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "desk", "to": "STAGE-IO", "kind": "dante", "direction": "both", "health": "ok"},
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "warn",
                "detail": "48 kHz · 12 ms", "problems": ["loss 2%"]},
            {"id": "screen", "to": "vdisplay", "kind": "hdmi", "direction": "down", "health": "bad"},
            {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"},
            {"id": "ana2", "to": "phone-ana", "kind": "webrtc", "direction": "up"},
            {"id": "self", "to": "intercom", "kind": "alsa"}
        ]);
        let display = svc("10.9.9.9:8790", "ok");
        let services = [hub(links), display];
        with_services(&mut g, &services, &d, None);
        let from = map::service_node_of(&g, "10.0.7.21:8790").unwrap();
        let leg = |id: &str| {
            g.edges
                .iter()
                .find(|e| {
                    e.sel
                        == Sel::Leg {
                            service: "10.0.7.21:8790".into(),
                            id: id.into(),
                        }
                })
                .unwrap()
        };
        let name = |i: usize| (g.nodes[i].name.as_str(), g.nodes[i].kind);
        assert_eq!(
            name(leg("desk").to),
            ("stage-io", NodeKind::Device),
            "a Dante device, case aside"
        );
        assert_eq!(
            name(leg("cam2").to),
            ("cambox2", NodeKind::Video),
            "a video node"
        );
        assert_eq!(
            name(leg("screen").to),
            ("10.9.9.9:8790", NodeKind::Service),
            "another service by its app"
        );
        assert_eq!(
            name(leg("ana").to),
            ("phone-ana", NodeKind::Leg),
            "a free label: a box of its own"
        );
        assert_eq!(
            leg("ana").to,
            leg("ana2").to,
            "two legs to one phone share its box"
        );
        assert_eq!(g.nodes[leg("ana").to].of, Some(from), "under its service");
        // Its own app is itself: never a line to its own box.
        assert_eq!(name(leg("self").to), ("intercom", NodeKind::Leg));
        assert!(
            g.edges
                .iter()
                .filter(|e| e.leg.is_some())
                .all(|e| e.from == from)
        );
        // Coloured by the leg's own health, never the service's.
        assert_eq!(leg("cam2").state, State::Warn);
        assert_eq!(leg("screen").state, State::Bad);
        assert_eq!(leg("ana2").state, State::Unknown);
        // No transport tag on the line (#206, owner 7.12.2026): its kind
        // goes first in its hover, before its values and problems.
        assert_eq!(leg("cam2").title, "vban\n48 kHz · 12 ms\nloss 2%");
        assert_eq!(leg("desk").title, "dante");
        assert!(
            g.edges
                .iter()
                .filter(|e| e.leg.is_some())
                .all(|e| e.label.is_empty())
        );
        assert_eq!(leg("ana").leg.as_ref().unwrap().arrows, (true, false));
        assert_eq!(leg("screen").leg.as_ref().unwrap().arrows, (false, true));
        assert_eq!(leg("self").leg.as_ref().unwrap().kind, "alsa");
        // A service with no links draws no leg.
        let (mut g2, d2) = graph();
        with_services(&mut g2, &[svc("10.9.9.9:8790", "warn")], &d2, None);
        assert!(g2.edges.iter().all(|e| e.leg.is_none()));
    }

    /// presenter's status at SNV, 27.12.2026: its TVs and the walls.
    fn presenter() -> Service {
        let tv = |id: &str, to: &str, health: &str, detail: &str| {
            serde_json::json!({"id": id, "to": to, "kind": "stage", "direction": "down",
                "state": "on", "health": health, "detail": detail,
                "problems": if health == "ok" { vec![] } else { vec!["no page is paired"] }})
        };
        Service {
            app: Some("presenter".into()),
            status: serde_json::json!({
                "stage_displays": {
                    "b35b": {"label": "Stage SD2", "health": "ok"},
                    "0459": {"label": "Stage SD3", "health": "bad"}
                },
                "links": [
                    tv("stage-9035", "sd2l.lan", "ok", "Stage SD2"),
                    tv("stage-384e", "sd3l.lan", "bad", "Stage SD3")
                ]
            }),
            ..svc("10.0.7.21:80", "ok")
        }
    }

    /// Owner, 27.12.2026 07:09 CET: the Video view had no stage display as a
    /// device of its own. And one without power was red on a day off.
    #[test]
    fn a_stage_tv_is_a_device_of_its_own_and_one_not_connected_is_grey() {
        let (mut g, d) = graph();
        with_services(&mut g, &[presenter()], &d, None);
        let tv = |name: &str| g.nodes.iter().position(|n| n.name == name).unwrap();
        let (on, off) = (tv("Stage SD2"), tv("Stage SD3"));
        let from = map::service_node_of(&g, "10.0.7.21:80").unwrap();
        for (i, at) in [(on, "sd2l.lan"), (off, "sd3l.lan")] {
            let n = &g.nodes[i];
            assert_eq!(n.of, None, "at the top of the view, in no other's frame");
            assert_eq!(n.at, [at], "its address below its name");
            let e = g.edges.iter().find(|e| e.to == i).unwrap();
            assert_eq!(e.from, from, "a line from presenter");
        }
        assert_eq!(map::node_state(&g, on).0, State::Ok);
        assert_eq!(
            map::node_state(&g, off),
            (State::Unknown, "not connected".to_owned())
        );
        assert!(lines_wrong(&g).is_empty() && map::testkit::wrong(&g).is_empty());
        let video = map::only(&g, map::Layer::Video);
        let svg = map::svg(&video, &map::layout(&video), None);
        for words in [
            "Stage SD2",
            "sd2l.lan",
            "Stage SD3",
            "sd3l.lan",
            "not connected",
        ] {
            assert!(map::testkit::says(&svg, words), "{words}");
        }
        assert!(!svg.contains("node leg"), "no row of its own at presenter");
        for other in [map::Layer::Audio, map::Layer::Intercom] {
            assert!(
                !map::only(&g, other)
                    .nodes
                    .iter()
                    .any(|n| n.name == "Stage SD2")
            );
        }
    }

    /// PP, 27.12.2026 20:22 CET: Arena is closed between events, and both of
    /// presenter's lines to it were red on a day with none (owner: grey, as
    /// the stage displays; red when an event needs it).
    #[test]
    fn a_wall_not_connected_is_grey_until_an_event_needs_it() {
        use mcontrol_api::{ReadKind, Readiness, ReadyItem, ReadyRead, ReadyState};
        let wall = |health: &str| {
            let mut s = presenter();
            s.status["walls"] = serde_json::json!({
                "c81a": {"label": "arena songs", "health": health},
                "4756": {"label": "arena bridge", "health": "ok"}
            });
            s.status["links"] = serde_json::json!([
                {"id": "resolume-arena-songs", "to": "resolume.lan:8100", "kind": "resolume",
                    "direction": "down", "state": "on", "health": health, "detail": "arena songs",
                    "problems": if health == "ok" { vec![] } else { vec!["no answer"] }},
                {"id": "resolume-arena-bridge", "to": "resolume.lan:8090", "kind": "resolume",
                    "direction": "down", "state": "on", "health": "ok", "detail": "arena bridge"}
            ]);
            s
        };
        let set = |due| Readiness {
            due,
            items: vec![ReadyItem {
                name: "LED wall songs".into(),
                state: ReadyState::Idle,
                why: "no answer".into(),
                read: ReadyRead {
                    kind: ReadKind::Service,
                    target: "10.0.7.21:80".into(),
                    pointer: Some("/walls/c81a/health".into()),
                },
                part_of: None,
                value: None,
            }],
        };
        let of = |g: &Graph, leg: &str| {
            let e = g
                .edges
                .iter()
                .find(|e| matches!(&e.sel, Sel::Leg { id, .. } if id == leg));
            let e = e.unwrap();
            (e.state, e.words.clone())
        };
        let songs = "resolume-arena-songs";
        let (mut g, d) = graph();
        with_services(&mut g, &[wall("bad")], &d, None);
        crate::readiness::with_readiness(&mut g, &set(false));
        let dark = Some("not connected".to_owned());
        assert_eq!(of(&g, songs), (State::Unknown, dark));
        assert!(map::testkit::wrong(&g).is_empty(), "no trouble anywhere");
        // The event is near: the line it names, in its words, that one only.
        let from = map::service_node_of(&g, "10.0.7.21:80").unwrap();
        crate::readiness::with_readiness(&mut g, &set(true));
        assert_eq!(of(&g, songs), (State::Bad, Some("no answer".into())));
        assert_eq!(of(&g, "resolume-arena-bridge").0, State::Ok);
        assert!(g.nodes[from].ready.is_empty(), "said once, where it is");
        // Connected: green, as ever.
        let (mut g, d) = graph();
        with_services(&mut g, &[wall("ok")], &d, None);
        assert_eq!(of(&g, songs), (State::Ok, None));
    }

    /// presenter#1148: the LED wall is Arena on another PC, no service of
    /// the rig: its line ends at that PC, no row `resolume.lan:8090` here.
    #[test]
    fn a_leg_to_a_port_of_another_pc_ends_at_that_pc() {
        let (mut g, d) = graph();
        let wall = |to: &str| {
            serde_json::json!({"id": to, "to": to, "kind": "screen", "direction": "down",
                "state": "on", "health": "bad", "problems": ["no answer"]})
        };
        let mut from = presenter();
        from.status["links"] = serde_json::json!([
            wall("resolume.lan:8090"),
            wall("10.0.7.40:8090"),
            wall("elsewhere.lan:8090")
        ]);
        let on = |id: &str, name: &str, app: &str| Service {
            app: Some(app.into()),
            machine: Some(mcontrol_api::service::ServiceMachine {
                name: name.into(),
                addresses: vec![id.rsplit_once(':').unwrap().0.into()],
            }),
            ..svc(id, "ok")
        };
        let services = [
            from,
            on("10.0.7.30:8920", "resolume", "songplayer"),
            on("10.0.7.40:8940", "songs", "wall-songs"),
        ];
        with_services(&mut g, &services, &d, None);
        let g = map::machines::with_machines(&g, &d, None, &services, &[]);
        let ends: Vec<(&str, NodeKind)> = g
            .edges
            .iter()
            .filter(|e| e.leg.is_some())
            .map(|e| (g.nodes[e.to].name.as_str(), g.nodes[e.to].kind))
            .collect();
        assert_eq!(
            ends,
            [
                ("resolume", NodeKind::Machine),
                ("songs", NodeKind::Machine),
                ("elsewhere.lan:8090", NodeKind::Leg),
            ],
            "by the PC's name, by its address; a PC nobody knows stays its own box"
        );
        let video = map::only(&g, map::Layer::Video);
        assert_eq!(
            lines_wrong(&video)[0],
            (
                "presenter → resolume".into(),
                "no answer".into(),
                State::Bad
            ),
            "its trouble is the line's"
        );
        let svg = map::svg(&video, &map::layout(&video), None);
        assert!(!map::testkit::says(&svg, "resolume.lan:8090"));
    }

    /// The event needs that TV: then it is red, on its own box.
    #[test]
    fn an_event_makes_red_the_stage_tv_it_names() {
        use mcontrol_api::{ReadKind, Readiness, ReadyItem, ReadyRead, ReadyState};
        let (mut g, d) = graph();
        with_services(&mut g, &[presenter()], &d, None);
        let set = |due| Readiness {
            due,
            items: vec![ReadyItem {
                name: "stage TV SD3".into(),
                state: ReadyState::Idle,
                why: "bad".into(),
                read: ReadyRead {
                    kind: ReadKind::Service,
                    target: "10.0.7.21:80".into(),
                    pointer: Some("/stage_displays/0459/health".into()),
                },
                part_of: None,
                value: None,
            }],
        };
        let tv = g.nodes.iter().position(|n| n.name == "Stage SD3").unwrap();
        let from = map::service_node_of(&g, "10.0.7.21:80").unwrap();
        crate::readiness::with_readiness(&mut g, &set(false));
        assert_eq!(map::node_state(&g, tv).0, State::Unknown);
        crate::readiness::with_readiness(&mut g, &set(true));
        assert_eq!(map::node_state(&g, tv).0, State::Bad);
        assert!(g.nodes[from].ready.is_empty(), "said once, where it is");
    }

    #[test]
    fn the_intercom_view_keeps_a_hub_that_names_itself_intercom_hub() {
        // A live hub (intercom v1.9.50) reports `app: "intercom-hub"`
        // (#198): its box and legs are the view.
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "ok"}
        ]);
        let mut h = hub(links);
        h.app = Some("intercom-hub".into());
        h.status["app"] = serde_json::json!("intercom-hub");
        with_services(&mut g, &[h], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let names: Vec<&str> = ic.nodes.iter().map(|n| n.name.as_str()).collect();
        assert!(names.contains(&"10.0.7.21:8790"), "{names:?}");
        assert!(names.contains(&"cambox2"), "{names:?}");
        assert_eq!(ic.edges.len(), 1);
        assert!(ic.edges.iter().all(|e| e.leg.is_some()));
        // Another app is still left out.
        let (mut g2, d2) = graph();
        let mut other = hub(serde_json::json!([{"id": "x", "to": "cambox2", "kind": "vban"}]));
        other.app = Some("vdisplay".into());
        with_services(&mut g2, &[other], &d2, None);
        assert!(map::only(&g2, map::Layer::Intercom).edges.is_empty());
    }

    #[test]
    fn a_legs_own_box_is_down_only_with_a_leg_in_trouble_and_a_shared_one_takes_the_worst_words() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "screen", "to": "tv", "kind": "hdmi", "direction": "down", "health": "ok",
                "problems": ["stale"]},
            {"id": "a", "to": "card", "kind": "alsa", "direction": "both", "health": "bad"},
            {"id": "b", "to": "card", "kind": "alsa", "direction": "both", "health": "bad",
                "problems": ["card MGXU is not on the box"]},
            {"id": "c", "to": "card", "kind": "alsa", "direction": "both", "health": "warn",
                "problems": ["late"]}
        ]);
        let mut h = hub(links);
        h.id = "10.0.7.99:8790".into();
        h.host = "10.0.7.99".into();
        with_services(&mut g, &[h], &d, None);
        let node = |name: &str| g.nodes.iter().find(|n| n.name == name).unwrap();
        // An ok leg's box: no state, no words, whatever its leg lists.
        assert_eq!(node("tv").health, None);
        assert_eq!(node("tv").lines[0], "");
        // The shared box: the worst state, the words of the bad leg that
        // has them (not the first one's bare word, not the warn's).
        assert_eq!(node("card").health, Some(State::Bad));
        assert_eq!(node("card").lines[0], "card MGXU is not on the box");
        let card = g.nodes.iter().position(|n| n.name == "card").unwrap();
        assert_eq!(
            map::node_state(&g, card),
            (State::Bad, "card MGXU is not on the box".to_owned())
        );
    }

    #[test]
    fn a_leg_not_in_use_is_no_green_row_and_a_grey_line_to_a_box_the_map_has() {
        // SNV 24.12.2026: the hub's rows cam1, cam4, cam6 and cam7
        // were green at a venue that has none of them ("never heard").
        let (mut g, d) = graph();
        let leg = |id: &str, to: &str, state: &str| {
            serde_json::json!({"id": id, "to": to, "kind": "vban", "direction": "both",
                "health": "ok", "state": state, "detail": "never heard", "latency_ms": 16.0})
        };
        let mut h = hub(serde_json::json!([
            leg("cam1", "cam1", "off"),
            leg("cam2", "cambox2", "off"),
            leg("cutters", "cutters", "on"),
        ]));
        h.id = "10.0.7.99:8790".into();
        h.host = "10.0.7.99".into();
        with_services(&mut g, std::slice::from_ref(&h), &d, None);
        // What the Map has no box for makes none.
        assert!(!g.nodes.iter().any(|n| n.name == "cam1"));
        assert!(g.nodes.iter().any(|n| n.name == "cutters"));
        // To a box it has: grey, "off", no latency, no trouble.
        let ids: Vec<&Sel> = g
            .edges
            .iter()
            .filter(|e| e.leg.is_some())
            .map(|e| &e.sel)
            .collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        let line = |id: &str| {
            let sel = Sel::Leg {
                service: h.id.clone(),
                id: id.into(),
            };
            g.edges.iter().find(|e| e.sel == sel).unwrap()
        };
        let cam2 = line("cam2");
        assert_eq!(
            (cam2.state, cam2.words.as_deref(), cam2.label.as_str()),
            (State::Unknown, Some("off"), "")
        );
        assert_eq!(cam2.trouble, None);
        assert_eq!(line("cutters").state, State::Ok);
        assert!(lines_wrong(&g).is_empty());
        // No reading of it counts, a weak lamp's signal neither.
        let weak = Lamp {
            id: "cam1".into(),
            to: "cam1".into(),
            driven_by: Some("wifi".into()),
            rssi_dbm: Some(-80),
        };
        let cam1 = &h.links()[0];
        assert_eq!(
            leg_now(None, &[], &h, &[weak], cam1),
            (State::Unknown, None)
        );
        // Its service's panel lists it; what is not drawn leads nowhere.
        assert_eq!(leg_hash(None, &[], &h, &h.links()[0]), None);
        assert!(leg_hash(None, &[], &h, &h.links()[2]).is_some());
    }

    #[test]
    fn the_intercom_view_keeps_the_intercom_its_legs_and_what_they_reach() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "cam2", "to": "cambox2", "kind": "vban", "direction": "both", "health": "ok"},
            {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "bad",
                "detail": "opus 32 kbit/s", "problems": ["no packets for 4 s"]}
        ]);
        // The hub at a host that is no box: it stands alone.
        let mut h = hub(links);
        h.id = "10.0.7.99:8790".into();
        h.host = "10.0.7.99".into();
        let other = svc("10.0.7.21:9000", "ok");
        with_services(&mut g, &[h, other], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let names: Vec<&str> = ic.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["cambox2", "10.0.7.99:8790", "phone-ana"]);
        assert_eq!(ic.edges.len(), 2);
        assert!(ic.edges.iter().all(|e| e.leg.is_some()));
        let phone = ic.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
        assert_eq!(ic.nodes[phone].of, Some(1), "under its service, re-indexed");
        // The intercom's legs are the Intercom view's only.
        for layer in [map::Layer::Audio, map::Layer::Video] {
            let v = map::only(&g, layer);
            assert!(v.edges.iter().all(|e| e.leg.is_none()), "{layer:?}");
            assert!(v.nodes.iter().all(|n| n.kind != NodeKind::Leg), "{layer:?}");
        }
        // Drawn like any line (#206): its colour, its arrow at the hub's end,
        // its hover with its kind first; no style of its kind; the phone's
        // box chooses its leg.
        let p = map::layout(&ic);
        assert!(p.nodes[phone].y > p.nodes[1].y, "the phone under its hub");
        assert_eq!(p.nodes[phone].x, p.nodes[1].x);
        let svg = map::svg(&ic, &p, None);
        assert!(
            svg.contains(r##"<g class="edge bad leg" data-testid="map-edge" data-edge="#map/leg/10.0.7.99%3A8790/ana" data-from="10.0.7.99:8790" data-to="phone-ana" data-state="bad" data-kind="webrtc" data-direction="up"><path class="line" d=""##),
            "{svg}"
        );
        assert!(
            svg.contains(r#"marker-start="url(#map-arrow-start-bad)"/>"#),
            "{svg}"
        );
        assert!(
            svg.contains("<title>webrtc\nopus 32 kbit/s\nno packets for 4 s</title>"),
            "{svg}"
        );
        // No style of its kind; in trouble its label says why in the
        // service's words (owner 16.12.2026), in the trouble's colour.
        assert!(
            !svg.contains("leg-webrtc") && !svg.contains("leg-vban"),
            "{svg}"
        );
        // What the bad leg reaches, in a box of its own, is down with it
        // and says why (owner 16.12.2026).
        assert!(
            svg.contains(r#"<g class="node leg bad" data-testid="map-node" data-node="phone-ana""#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-testid="map-node-leg-down""#)
                && map::testkit::says(&svg, "no packets for 4 s")
                && svg.contains("<title>phone-ana · no packets for 4 s</title>"),
            "{svg}"
        );
        // The ok leg's box (cambox2 is a video node here) stays as it was.
        assert_eq!(svg.matches("map-node-leg-down").count(), 1, "{svg}");
        assert!(
            svg.contains(r#"<tspan class="trouble bad">no packets for 4 s</tspan>"#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-direction="both"><path class="line""#)
                && svg.contains(
                    r#"marker-start="url(#map-arrow-start-l0)" marker-end="url(#map-arrow-l0)"/>"#
                ),
            "{svg}"
        );
        assert!(
            svg.contains(r##"<g class="node leg bad" data-testid="map-node" data-node="phone-ana" data-edge="#map/leg/10.0.7.99%3A8790/ana""##),
            "{svg}"
        );
        // A leg chosen is in the Intercom view, and only there; it names no
        // view of its own (#213: a service's legs go where it goes).
        let sel = Sel::Leg {
            service: "10.0.7.99:8790".into(),
            id: "ana".into(),
        };
        assert!(map::has(&ic, &sel));
        assert!(!map::has(&map::only(&g, map::Layer::Audio), &sel));
        assert_eq!(map::Layer::of(&sel), None);
    }

    #[test]
    fn the_style_sheet_has_no_look_per_kind_of_leg() {
        // Owner 7.12.2026 (#206): no transport line styles; a leg is drawn
        // like every other line, its colour its state.
        let css = include_str!("../public/style.css");
        assert!(!css.contains(".leg-"), "a look per kind of leg");
        assert!(!css.contains(".edge.leg "), "a look for legs alone");
    }

    #[test]
    fn a_service_under_its_host_keeps_its_legs_under_it_in_its_column() {
        let (mut g, d) = graph();
        let links = serde_json::json!([
            {"id": "a", "to": "phone-a", "kind": "webrtc", "direction": "up", "health": "ok"},
            {"id": "desk", "to": "stage-io", "kind": "dante", "direction": "both", "health": "ok"}
        ]);
        with_services(&mut g, &[hub(links)], &d, None);
        let ic = map::only(&g, map::Layer::Intercom);
        let at = |n: &str| ic.nodes.iter().position(|x| x.name == n).unwrap();
        let p = map::layout(&ic);
        let (dev, hub, phone) = (at("stage-io"), at("10.0.7.21:8790"), at("phone-a"));
        assert_eq!(ic.nodes[hub].of, Some(dev), "its host is a leg's end: kept");
        assert!(p.nodes[dev].y < p.nodes[hub].y && p.nodes[hub].y < p.nodes[phone].y);
        assert_eq!(p.nodes[phone].x, p.nodes[dev].x);
        assert!(
            p.nodes[phone].h < p.nodes[hub].h,
            "a leg's own box is small"
        );
    }

    #[test]
    fn a_leg_selection_round_trips_through_the_hash() {
        let sel = Sel::Leg {
            service: "hub:8790".into(),
            id: "cam 1".into(),
        };
        assert_eq!(sel.hash(), "#map/leg/hub%3A8790/cam%201");
        assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
        assert_eq!(sel.device(), None);
        assert!(sel.same(&Sel::Leg {
            service: "HUB:8790".into(),
            id: "cam 1".into()
        }));
        assert!(!sel.same(&Sel::Leg {
            service: "hub:8790".into(),
            id: "cam 2".into()
        }));
    }

    #[test]
    fn a_service_selection_round_trips_through_the_hash() {
        let sel = Sel::Service {
            id: "cam2:8790".into(),
        };
        assert_eq!(sel.hash(), "#map/service/cam2%3A8790");
        assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
        assert_eq!(sel.device(), None);
        assert_eq!(map::Layer::of(&sel), None);
    }
}

#[cfg(test)]
mod leg_words {
    use super::*;

    fn link(id: &str, health: &str, problems: &[&str]) -> Link {
        Link {
            id: id.into(),
            to: id.into(),
            kind: "alsa".into(),
            direction: "both".into(),
            health: Some(health.into()),
            problems: problems.iter().map(|p| (*p).to_owned()).collect(),
            detail: String::new(),
            latency_us: None,
            off: false,
        }
    }

    #[test]
    fn a_leg_in_trouble_says_its_first_problem_an_ok_leg_says_nothing() {
        let bad = link("cutters", "bad", &["card MGXU is not on the box", "second"]);
        assert_eq!(
            leg_state(&[], &bad),
            (State::Bad, Some("card MGXU is not on the box".to_owned()))
        );
        let warn = link("phone", "warn", &["late"]);
        assert_eq!(
            leg_state(&[], &warn),
            (State::Warn, Some("late".to_owned()))
        );
        // Trouble with no words of the service's: no words.
        assert_eq!(leg_state(&[], &link("x", "bad", &[])), (State::Bad, None));
        // A healthy leg says nothing, whatever it lists.
        assert_eq!(
            leg_state(&[], &link("desk", "ok", &["stale"])),
            (State::Ok, None)
        );
    }
}
