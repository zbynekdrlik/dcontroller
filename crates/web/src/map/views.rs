//! What each view of the Map shows, and the rules every kind of box goes
//! through (#213, owner 8.12.2026: one interaction model): which box a
//! drag moves, a box's own state (its frame's colour), the box a choice
//! names; a machine and its rows (#260) through the same rules. Pure, so
//! it is tested on the host (`onemodel.rs`).

use super::{
    Edge, Graph, Node, NodeKind, Sel, State, node_of, root, service_node_of, video_node_of,
};

/// Which network the Map shows (#124): the Dante audio network, the video
/// one, or the intercom (#198). All on one schema are too many lines to
/// read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    Audio,
    Video,
    /// The services whose app is one of [`INTERCOM`], their legs and what
    /// the legs reach.
    Intercom,
}

impl Layer {
    /// The view a choice belongs to, when its kind says it: a Dante line,
    /// a bridge's way and an ASIO side are Audio's, a video line Video's.
    /// A box (device, video node, service) and a service's leg name none:
    /// the page shows the first view that has it (#213: a service and its
    /// legs go where the service goes).
    pub fn of(sel: &Sel) -> Option<Layer> {
        match sel {
            Sel::Link { .. } | Sel::Bridge { .. } | Sel::Asio { .. } => Some(Layer::Audio),
            Sel::Video { .. } => Some(Layer::Video),
            Sel::Device { .. } | Sel::Service { .. } | Sel::Leg { .. } | Sel::Machine { .. } => {
                None
            }
        }
    }

    pub const ALL: [Layer; 3] = [Layer::Audio, Layer::Video, Layer::Intercom];
}

/// The apps whose services the Intercom view shows (#198): a hub of
/// intercom v1.9.50 and later names itself `intercom-hub`; a camera's end
/// of it is `intercom-cambox`.
pub const INTERCOM: [&str; 3] = ["intercom", "intercom-hub", "intercom-cambox"];

/// The apps that keep a PC's Dante audio running, no signal of their own
/// (#345): its clock service, its mDNS hub, its listener.
const AUDIO_HELPERS: [&str; 3] = ["dsync", "dmdns", "dlisten"];

/// A PC's own status service (contract v2 §4): it speaks for the PC, not
/// for a signal (#345).
const MACHINE: &str = "machine";

/// A rig service that does not answer, in its state's words (#260).
pub const UNREACHABLE: &str = "unreachable";
/// What a service's box says while its PC is off (#345), as an absent
/// Dante device's.
pub const GONE: &str = "not on the network";

/// [`GONE`], or a display's word for it (#385): it may well be on.
pub(super) fn gone_word(n: &Node) -> &'static str {
    match n.kind {
        NodeKind::Screen => crate::services::NOT_CONNECTED,
        _ => GONE,
    }
}

/// A rig service the Intercom view shows (#198), by the app it names.
pub fn is_intercom(app: Option<&str>) -> bool {
    app.is_some_and(|a| INTERCOM.contains(&a))
}

/// The view a rig service belongs to (#345): the intercom's in Intercom,
/// what keeps a PC's Dante running in Audio, every other in Video.
fn service_layer(app: Option<&str>) -> Layer {
    match app {
        _ if is_intercom(app) => Layer::Intercom,
        Some(a) if AUDIO_HELPERS.contains(&a) => Layer::Audio,
        _ => Layer::Video,
    }
}

/// A service that carries no signal: said only while it is in trouble
/// (#345); its machine's panel lists it always.
pub fn helper(app: Option<&str>) -> bool {
    app.is_some_and(|a| a == MACHINE || AUDIO_HELPERS.contains(&a))
}

/// `g` as one view shows it (#345, owner 24.12.2026: with Audio chosen, no
/// box and no row that has nothing to do with audio): a box stands in its
/// subsystem's view, and in any view as the end of a line drawn there.
/// Audio holds the Dante devices, the absent ones and the ASIO sides, with
/// the Dante lines and the bridges' ways; Video the video nodes and the
/// services of the picture, with the video lines and those services' legs;
/// Intercom the [`INTERCOM`] services and their legs. A service that
/// carries no signal ([`helper`]) stands only while it is in trouble. A
/// box attached to one the view does not show stands alone there. A
/// machine (#260) stands where one of its parts does, with those parts.
pub fn only(g: &Graph, layer: Layer) -> Graph {
    let app = |i: usize| g.nodes[i].app.as_deref();
    let keep_edge = |e: &Edge| match &e.sel {
        Sel::Link { .. } | Sel::Bridge { .. } => layer == Layer::Audio,
        Sel::Video { .. } => layer == Layer::Video,
        Sel::Leg { .. } => layer == service_layer(app(e.from)),
        Sel::Device { .. } | Sel::Service { .. } | Sel::Asio { .. } | Sel::Machine { .. } => false,
    };
    let own = |i: usize| belongs(g, i, layer);
    // A leg to a part in its service's own frame is no line (#280): it
    // brings that part into the view only to say the leg's trouble.
    let line = |e: &Edge| {
        keep_edge(e) && (e.state >= State::Warn || !super::machines::rows::hidden_leg(g, e))
    };
    let mut keep: Vec<bool> = (0..g.nodes.len())
        .map(|i| {
            own(i)
                || g.edges
                    .iter()
                    .any(|e| line(e) && (e.from == i || e.to == i))
        })
        .collect();
    // What the PC says of itself (#345), each thing where it belongs: of
    // one of its services in that service's view, else beside whichever
    // part of it the view shows.
    let mut told: Vec<(&str, Vec<String>)> = Vec::new();
    for i in (0..g.nodes.len()).filter(|&i| app(i) == Some(MACHINE)) {
        let n = &g.nodes[i];
        let beside = beside(g, i, layer);
        let here: Vec<String> = std::iter::once(&n.lines[1])
            .chain(&n.problems)
            .filter(|p| service_said(g, i, p).map_or(beside, |a| layer == service_layer(Some(a))))
            .cloned()
            .collect();
        keep[i] = !here.is_empty() && in_trouble(g, i);
        told.push((&n.name, here));
    }
    // A service's own leg boxes stand in its frame with it (#280).
    for i in 0..g.nodes.len() {
        if super::machines::rows::framed(g, i).is_some() {
            keep[i] = g.nodes[i].of.is_some_and(|s| keep[s]);
        }
    }
    for m in (0..g.nodes.len()).filter(|&m| g.nodes[m].kind == NodeKind::Machine) {
        keep[m] = rows_of(g, m).into_iter().any(|r| keep[r]);
    }
    let mut out = sub(g, &keep, keep_edge);
    let kept = (0..g.nodes.len()).filter(|&i| keep[i]);
    for (n, i) in out.nodes.iter_mut().zip(kept) {
        n.guest = !own(i)
            && app(i) != Some(MACHINE)
            && !matches!(n.kind, NodeKind::Machine | NodeKind::Leg | NodeKind::Asio);
        // A box that stands here as a line's end, or that two networks
        // share: a picture's troubles are Video's, a Dante device's not
        // (the intercom runs over Dante: there they stay).
        if layer != Layer::Video {
            (n.lamp, n.capture, n.out) = (None, None, None);
            n.sends.clear();
        }
        if layer == Layer::Video && n.kind == NodeKind::Device {
            (n.same_name, n.dsync, n.resend_missing) = (None, None, None);
            n.losing = None;
            (n.silent, n.leg_open, n.past_hub) = (false, false, false);
            n.badge = n.badge.take().filter(|b| b.1);
        }
        let mine = told
            .iter_mut()
            .find(|t| n.kind == NodeKind::Service && t.0 == n.name && !t.1.is_empty());
        if let Some((_, here)) = mine {
            n.problems = here.split_off(1);
            n.lines[1] = here.remove(0);
        }
    }
    out
}

/// Box `i` is one of view `layer`'s own, whatever lines the view draws.
fn belongs(g: &Graph, i: usize, layer: Layer) -> bool {
    let app = g.nodes[i].app.as_deref();
    match g.nodes[i].kind {
        // A camera that is a Dante device too is one box: its picture's
        // troubles are said in Video.
        NodeKind::Device if picture(&g.nodes[i]) => layer != Layer::Intercom,
        NodeKind::Device | NodeKind::Missing | NodeKind::Asio => layer == Layer::Audio,
        NodeKind::Video | NodeKind::Screen => layer == Layer::Video,
        NodeKind::Service => {
            layer == service_layer(app) && (!helper(app) || in_trouble(g, i)) && !never_met(g, i)
        }
        // A leg's own box stands with its leg only; a machine with its
        // parts.
        NodeKind::Leg | NodeKind::Machine => false,
    }
}

/// Service `i` was never read, so nobody knows what it is, and its PC is
/// off: no row beside others of that PC (#385: a mediabox that was off
/// since the server started showed a row "port 8893"), unless the event
/// needs it.
fn never_met(g: &Graph, i: usize) -> bool {
    let n = &g.nodes[i];
    let known = |r: usize| g.nodes[r].kind != NodeKind::Service || g.nodes[r].app.is_some();
    n.app.is_none() && n.gone && n.ready.is_empty() && other_rows(g, i).any(known)
}

/// Whether view `layer` says what the PC of its status service `i` says of
/// itself: beside any other part of it the view shows; alone, or with no
/// other part in any view, everywhere.
fn beside(g: &Graph, i: usize, layer: Layer) -> bool {
    let shows = |l: Layer| other_rows(g, i).any(|r| belongs(g, r, l));
    shows(layer) || !Layer::ALL.into_iter().any(shows)
}

/// The rows of box `i`'s PC but itself.
fn other_rows(g: &Graph, i: usize) -> impl Iterator<Item = usize> {
    machine_of(g, i)
        .map_or_else(Vec::new, |m| rows_of(g, m))
        .into_iter()
        .filter(move |&r| r != i)
}

/// A box says something of a picture: its capture, what it sends, its
/// tally light.
fn picture(n: &Node) -> bool {
    n.capture.is_some() || n.out.is_some() || n.lamp.is_some()
}

/// The service of its PC that `problem` of machine service `i` is about
/// (contract v2 §4: `<id>: <what is wrong>`): a word before the colon that
/// names an app the views know, one the PC has a row of, or, on a PC with
/// something in Video (where an app nobody knows belongs), one whose unit
/// the words name. `None`: the PC's own, said beside what it shows (#345: a
/// failed Dante program of a PC with no picture was said only in Video, in
/// a box of its own).
fn service_said<'a>(g: &Graph, i: usize, problem: &'a str) -> Option<&'a str> {
    let (a, what) = problem.split_once(": ")?;
    let known = is_intercom(Some(a))
        || AUDIO_HELPERS.contains(&a)
        || other_rows(g, i).any(|r| g.nodes[r].app.as_deref() == Some(a))
        || (what.contains(".service") && other_rows(g, i).any(|r| belongs(g, r, Layer::Video)));
    (!a.contains(' ') && known).then_some(a)
}

/// The machine box `i` is a row of (#260): the box it hangs from, when
/// that is a machine.
pub fn machine_of(g: &Graph, i: usize) -> Option<usize> {
    g.nodes[i]
        .of
        .filter(|&m| g.nodes[m].kind == NodeKind::Machine)
}

/// Machine `m`'s rows: its parts, in the graph's order (the machine's own
/// order: its video node, its Dante devices, its services).
pub fn rows_of(g: &Graph, m: usize) -> Vec<usize> {
    (0..g.nodes.len())
        .filter(|&i| machine_of(g, i) == Some(m))
        .collect()
}

/// The box a line's end stands in: its machine for a row, else itself.
pub fn unit(g: &Graph, i: usize) -> usize {
    machine_of(g, i).unwrap_or(i)
}

/// The boxes the pointed thing names (#206): the boxes of that name, or,
/// for a machine's head, the machine with its rows, so that its rows'
/// lines come forward. The page gives a head by its choice's address
/// (`#map/machine/<name>`): a row may carry its machine's name (#260), and
/// pointing at that row must not point at the whole machine.
pub fn pointed(g: &Graph, hover: &str) -> Vec<usize> {
    match Sel::from_hash(hover) {
        Some(Sel::Machine { name }) => machine_node_of(g, &name).map_or_else(Vec::new, |m| {
            let mut all = vec![m];
            all.extend(rows_of(g, m));
            all
        }),
        _ => (0..g.nodes.len())
            .filter(|&i| g.nodes[i].kind != NodeKind::Machine && g.nodes[i].name == hover)
            .collect(),
    }
}

/// A machine's box, by its name.
pub fn machine_node_of(g: &Graph, name: &str) -> Option<usize> {
    g.nodes
        .iter()
        .position(|n| n.kind == NodeKind::Machine && n.name.eq_ignore_ascii_case(name))
}

/// The boxes of `g` that `keep` marks, and the lines `line` keeps between
/// two of them; a box attached to one left out stands alone.
pub(super) fn sub(g: &Graph, keep: &[bool], line: impl Fn(&Edge) -> bool) -> Graph {
    let mut at = vec![usize::MAX; g.nodes.len()];
    let mut nodes = Vec::new();
    for (i, n) in g.nodes.iter().enumerate() {
        if keep[i] {
            at[i] = nodes.len();
            nodes.push(n.clone());
        }
    }
    for n in &mut nodes {
        n.of = n.of.map(|b| at[b]).filter(|&b| b != usize::MAX);
    }
    let edges = g
        .edges
        .iter()
        .filter(|e| line(e) && at[e.from] != usize::MAX && at[e.to] != usize::MAX)
        .map(|e| Edge {
            from: at[e.from],
            to: at[e.to],
            ..e.clone()
        })
        .collect();
    Graph {
        nodes,
        edges,
        places: g.places.clone(),
        sites: g.sites.clone(),
        parts: g.parts.clone(),
    }
}

/// The name a drag of box `i` moves (#213): the box it hangs from at the
/// top (an ASIO side or a service under its PC moves the PC, a leg's own
/// box its service's), else its own. A place belongs to that name, the
/// same in every view.
pub fn drag_owner(g: &Graph, i: usize) -> &str {
    &g.nodes[root(g, i)].name
}

/// A box's own state (#213): the colour of its frame and its panel's chip
/// with its word. A rig service's health as it says it; a device's or a
/// video node's own trouble (a clock that is not good, its dsync clock,
/// its capture, two devices with its name: bad; its outputs' quality,
/// #245: warn or bad as its node judges it; a cambox camera's tally light
/// not on its cambox's USB, #265: warn); an absent device is not on
/// the network (dimmed, no colour). Its lines carry their own states. A
/// machine's (#260) is its worst part's, with each part in trouble named
/// (a service by its app, never by its address). A box the event set
/// needs and finds off or not doing its job (#294, `Node.ready`) is bad
/// whatever else it is, those words first.
pub fn node_state(g: &Graph, i: usize) -> (State, String) {
    state_of(g, i, true)
}

/// [`node_state`], with or without the box's Dante firewall (a PC box
/// says it as its own note, #280).
pub fn state_of(g: &Graph, i: usize, firewall: bool) -> (State, String) {
    with_ready(&g.nodes[i].ready, own_state(g, i, firewall))
}

/// A box's state with the event set's entries it is (#294): none, its own
/// as it is; else bad (off and not doing its job alike: the event needs
/// it), the entries' words first, then its own trouble's words when it
/// has one of its own (a bare state word, its words while it is fine or
/// only off the network, say nothing more).
fn with_ready(ready: &[crate::readiness::Need], own: (State, String)) -> (State, String) {
    if ready.is_empty() {
        return own;
    }
    let (state, words) = own;
    let mut said = ready
        .iter()
        .map(|r| r.says.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    // A service that does not answer: its entry says so already; nor what
    // an entry's why says (often the service's own first problem).
    if state >= State::Warn
        && !words.is_empty()
        && words != state.class()
        && words != UNREACHABLE
        && !said.contains(&words)
    {
        said = format!("{said} · {words}");
    }
    (state.max(State::Bad), said)
}

/// A box's own state, the event set aside (a PC row's word asks it, #294).
pub(super) fn own_state(g: &Graph, i: usize, firewall: bool) -> (State, String) {
    let n = &g.nodes[i];
    // A rig service that does not answer is said so (#260): its row stays.
    if n.unreachable {
        return (State::Bad, UNREACHABLE.to_owned());
    }
    // Its PC off or not on the network: no trouble (#345).
    if n.gone {
        return (State::Unknown, gone_word(n).to_owned());
    }
    if let Some(h) = n.health {
        // A leg's own box in trouble says why (its leg's words); any other
        // box its own word, its problems being its panel's figures and list.
        if n.kind == NodeKind::Leg && !n.lines[0].is_empty() {
            return (h, n.lines[0].clone());
        }
        return (h, h.class().to_owned());
    }
    match n.kind {
        NodeKind::Missing => (State::Unknown, n.lines[0].clone()),
        NodeKind::Leg | NodeKind::Screen => (State::Unknown, "reached by a leg".to_owned()),
        NodeKind::Machine => {
            // Each row as its frame says it (#280): a service with its own
            // parts down is in their trouble, a firewall that is off is the
            // machine's note, not its device's.
            use super::machines::rows;
            let rows: Vec<(usize, (State, String))> = rows_of(g, i)
                .into_iter()
                .map(|r| {
                    let (word, st) = rows::row_word(g, r);
                    let (own, words) = rows::row_state(g, r);
                    let words = if st > own { word } else { words };
                    (r, (st.max(own), words))
                })
                .collect();
            let notes: Vec<(State, String)> = rows::notes(g, i)
                .iter()
                .map(|n| (n.state, format!("{} {}", n.title, n.word)))
                .collect();
            let worst = rows
                .iter()
                .map(|r| r.1.0)
                .chain(notes.iter().map(|n| n.0))
                .max();
            match worst {
                Some(worst) if worst >= State::Warn => (
                    worst,
                    rows.iter()
                        .filter(|r| r.1.0 >= State::Warn)
                        .map(|(r, (_, words))| {
                            format!("{}: {words}", super::machines::part_name(&g.nodes[*r]))
                        })
                        .chain(notes.iter().map(|n| n.1.clone()))
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
                // Fine, with those of its parts that are off the network.
                Some(State::Ok) => (
                    State::Ok,
                    match rows.iter().filter(|r| away(&g.nodes[r.0])).count() {
                        0 => "ok".to_owned(),
                        off => format!("ok · {off} of {} parts offline", rows.len()),
                    },
                ),
                // Every part off the network (or none left): its first's
                // words.
                _ => (
                    State::Unknown,
                    rows.first().map_or_else(String::new, |r| r.1.1.clone()),
                ),
            }
        }
        _ => {
            let (mut trouble, program) = with_program(n, firewall);
            trouble.extend(program);
            joined(trouble).unwrap_or_else(|| (State::Ok, "ok".to_owned()))
        }
    }
}

/// A box that is not on the network: an absent Dante device, a service or a
/// video node whose PC is off.
pub fn away(n: &Node) -> bool {
    n.gone || n.kind == NodeKind::Missing
}

/// One thing wrong with a box: its state and its words.
type Trouble = (State, String);

/// What is wrong with a device's or a video node's box itself, each with
/// its words and what its line on the box is called (`data-testid`).
pub(super) fn named_troubles(n: &Node, firewall: bool) -> Vec<(&'static str, State, String)> {
    let mut trouble: Vec<(&'static str, State, String)> = Vec::new();
    // Its PC is off (#345): what was read before says nothing of now.
    if n.gone {
        return trouble;
    }
    if let Some(count) = n.same_name {
        let words = format!("same name: {count} devices");
        trouble.push(("map-node-same-name", State::Bad, words));
    }
    if n.silent {
        trouble.push(("map-node-silent", State::Warn, "not answering".to_owned()));
    }
    // Its PC's Dante-leg filter reads open (#272).
    if n.leg_open && firewall {
        trouble.push(("map-node-leg", State::Bad, crate::leg::OPEN.to_owned()));
    }
    if let Some((text, false)) = &n.badge {
        trouble.push(("map-node-clock", State::Bad, text.clone()));
    }
    // It loses what it receives (#395).
    if let Some((text, st)) = &n.losing {
        trouble.push(("map-node-losing", *st, text.clone()));
    }
    // Its capture loss by its rate (#292).
    if let Some((text, st)) = n.capture.as_ref().filter(|c| c.1 >= State::Warn) {
        trouble.push(("map-node-capture", *st, text.clone()));
    }
    if let Some((text, st)) = n.dsync.as_ref().filter(|d| d.1 >= State::Warn) {
        trouble.push(("map-node-dsync", *st, text.clone()));
    }
    if let Some((text, st)) = n.out.as_ref().filter(|o| o.1 >= State::Warn) {
        trouble.push(("map-node-out", *st, text.clone()));
    }
    // A camera's tally light not on its cambox's USB (#265).
    if let Some(t) = n.lamp {
        trouble.push(("map-node-lamp", State::Warn, t.words().to_owned()));
    }
    // Past its PC's mDNS hub (#307).
    if n.past_hub {
        let words = crate::mdnshub::PAST_HUB.to_owned();
        trouble.push(("map-node-mdns", State::Warn, words));
    }
    // Its lost packets are not asked again (#164).
    if let Some(m) = &n.resend_missing {
        trouble.push(("map-node-resend", State::Warn, m.words.clone()));
    }
    // A dstack version off the rig's pin (#277) is no trouble of the rig
    // (#345): its panel and the Network page say it.
    trouble
}

/// [`named_troubles`] by their state and words.
fn troubles(n: &Node, firewall: bool) -> Vec<Trouble> {
    named_troubles(n, firewall)
        .into_iter()
        .map(|(_, state, words)| (state, words))
        .collect()
}

/// [`troubles`], and what the rig service that is the same program (#259)
/// says is wrong, in its own words; words the node says already are one
/// trouble, at the worse of the two states.
pub(super) fn with_program(n: &Node, firewall: bool) -> (Vec<Trouble>, Option<Trouble>) {
    let mut own = troubles(n, firewall);
    let Some(p) = n.program.as_ref().filter(|p| p.health >= State::Warn) else {
        return (own, None);
    };
    if let Some(t) = own.iter_mut().find(|t| t.1 == p.words) {
        t.0 = t.0.max(p.health);
        return (own, None);
    }
    (own, Some((p.health, p.words.clone())))
}

/// Troubles as one state, the worst, and their words.
fn joined(trouble: Vec<Trouble>) -> Option<Trouble> {
    let worst = trouble.iter().map(|t| t.0).max()?;
    let words: Vec<String> = trouble.into_iter().map(|t| t.1).collect();
    Some((worst, words.join(" · ")))
}

/// A device's or a video node's row, a line for each thing wrong with it
/// (#345): what the event set finds (#294), its own troubles, the problem
/// of the service that is the same program (#259).
pub(super) fn by_line(n: &Node) -> Vec<Trouble> {
    let ready: Vec<Trouble> = n
        .ready
        .iter()
        .map(|r| (State::Bad, r.says.clone()))
        .collect();
    // What an entry says already (its why is often the service's own
    // first problem).
    let told = |words: &str| ready.iter().any(|r| r.1.contains(words));
    let (own, program) = with_program(n, false);
    let program = program.filter(|t| !told(&t.1));
    ready.iter().cloned().chain(own).chain(program).collect()
}

/// Whether box `i` of `g` is in trouble: its own state (above) or one of
/// its lines in `g` is amber or red. The one rule for "Problems only"'s
/// calm boxes and for a device set "only on a problem" (#255).
pub fn in_trouble(g: &Graph, i: usize) -> bool {
    use super::machines::rows;
    // A machine (#260): one of its parts, or a part's line, or its own
    // note (#280).
    if g.nodes[i].kind == NodeKind::Machine {
        return rows_of(g, i).into_iter().any(|r| in_trouble(g, r))
            || !rows::notes(g, i).is_empty();
    }
    // A row or a part in a frame as its frame says it (#280: its parts
    // down, its service's legs into it, read on the whole graph), so a
    // view that does not draw those legs still sees the trouble.
    let own = if machine_of(g, i).is_some() || rows::framed(g, i).is_some() {
        rows::shown_state(g, i)
    } else {
        node_state(g, i).0
    };
    own >= State::Warn
        || g.nodes[i].leg_lines.iter().any(|l| l.0 >= State::Warn)
        || g.edges
            .iter()
            .any(|e| (e.from == i || e.to == i) && e.state >= State::Warn)
}

/// An ASIO side's box, by its bridge device's name.
pub fn asio_node_of(g: &Graph, device: &str) -> Option<usize> {
    g.nodes.iter().position(|n| {
        n.kind == NodeKind::Asio
            && n.of
                .is_some_and(|b| g.nodes[b].name.eq_ignore_ascii_case(device))
    })
}

/// The box a choice names, of every kind (#213): a device (absent or
/// not) or a video node by its name, an ASIO side by its bridge, a rig
/// service by its id, a machine (#260) by its name. `None` for a line.
pub fn chosen_box(g: &Graph, chosen: Option<&Sel>) -> Option<usize> {
    match chosen? {
        Sel::Device { name } => node_of(g, name).or_else(|| video_node_of(g, name)),
        Sel::Asio { device } => asio_node_of(g, device),
        Sel::Service { id } => service_node_of(g, id),
        Sel::Machine { name } => machine_node_of(g, name),
        Sel::Link { .. } | Sel::Bridge { .. } | Sel::Video { .. } | Sel::Leg { .. } => None,
    }
}

/// What a click on box `i` chooses (#213, the same rule for every kind):
/// a device (absent or not) or a video node by its name, an ASIO side by
/// its bridge, a rig service by its id, a leg's own box its leg, a
/// machine's head (#260) the machine; a row its part, like its box.
pub fn node_sel(g: &Graph, i: usize) -> Option<Sel> {
    let n = &g.nodes[i];
    match n.kind {
        NodeKind::Machine => Some(Sel::Machine {
            name: n.name.clone(),
        }),
        NodeKind::Device | NodeKind::Missing | NodeKind::Video => Some(Sel::Device {
            name: n.name.clone(),
        }),
        NodeKind::Asio => n.of.map(|b| Sel::Asio {
            device: g.nodes[b].name.clone(),
        }),
        NodeKind::Service => Some(Sel::Service { id: n.name.clone() }),
        // Its leg; inside a frame (#280) in a view that does not draw the
        // leg, the leg the whole graph gave it.
        NodeKind::Leg | NodeKind::Screen => g
            .edges
            .iter()
            .find(|e| e.to == i && e.leg.is_some())
            .map(|e| e.sel.clone())
            .or_else(|| n.leg.as_ref().map(|l| l.0.clone())),
    }
}
