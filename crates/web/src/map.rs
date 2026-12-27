//! The map (dcontroller #122): what is connected to what, and how each
//! connection did in the window chosen (#200, 5 min as it opens, #235).
//! The connections come from the devices'
//! RX subscriptions (the network as it is now), their figures from the
//! server's link summaries; a bridge device's two delays are two more
//! connections, to its ASIO side. Pure, so it is tested on the host: the
//! graph, its layout in three columns, the SVG and the hash of a choice.

use dcontroller_api::{Devices, LinkSummary, Links};

pub mod address;
#[cfg(test)]
mod agree;
mod boxes;
pub mod labels;
pub mod machines;
#[cfg(test)]
mod onemodel;
mod paths;
mod places;
pub(crate) use places::placed_at;
pub use places::{place_of, placed_as, placed_under};
pub mod problems;
#[cfg(test)]
mod readable;
pub mod show;
mod subcols;
mod text;
use subcols::Slot;
#[cfg(test)]
pub(crate) mod testkit;
mod views;

pub use views::{
    Layer, asio_node_of, away, chosen_box, drag_owner, helper, in_trouble, machine_node_of,
    machine_of, node_sel, node_state, only, pointed, rows_of,
};

/// How a connection did in the chosen window ([`Span`]), and the rules for
/// it the server's alarms take too (#259).
pub use dcontroller_api::{State, unlost_state};

/// One connection, as the hash names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sel {
    /// A source device into a receiver.
    Link { from: String, to: String },
    /// A bridge device's own path: its ASIO side to Dante, or back.
    Bridge { device: String, to_dante: bool },
    /// A device: its detail shows, with its connections.
    Device { name: String },
    /// A video connection camera-box's nodes report (#124 phase 1), by id.
    Video { id: String },
    /// A rig service (#197), by its id (`host:port`).
    Service { id: String },
    /// A leg a rig service reports (#198): the service's id and the leg's.
    Leg { service: String, id: String },
    /// A bridge's ASIO side (#213), by its bridge device: its driver's
    /// name is no device's and two bridges may share it.
    Asio { device: String },
    /// A machine (#260): a PC, a mediabox, a device, with its parts as
    /// rows; by its name.
    Machine { name: String },
}

/// Where a link to a page the Map took over lands (#130): the Overview on
/// the Map, the Devices list on its Devices table, one device (or an old
/// latency link) on that device's detail. `None`: not an old page.
pub fn moved(hash: &str) -> Option<String> {
    let path = hash.strip_prefix('#')?;
    let (head, rest) = path.split_once('/').unwrap_or((path, ""));
    match head {
        "overview" => Some("#map".to_owned()),
        "devices" | "latency" => Some(
            decode(rest)
                .filter(|n| !n.is_empty() && !n.contains('/'))
                .map_or_else(
                    || "#map/devices".to_owned(),
                    |name| Sel::Device { name }.hash(),
                ),
        ),
        _ => None,
    }
}

/// The table of the Map a hash opens on (`#map/links`, `#map/devices`,
/// `#map/schema`; the bare `#map` is the drawing, #221: the Map is the
/// drawing, its tables have their own addresses); `None` keeps the one
/// shown (a choice: a line, a box).
pub fn tab_of(hash: &str) -> Option<&'static str> {
    match hash {
        "#map" | "#map/schema" => Some("schema"),
        "#map/links" => Some("links"),
        "#map/devices" => Some("devices"),
        _ => None,
    }
}

/// `text` with every byte outside `A-Z a-z 0-9 - _ . ~` as `%XX`.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// [`encode`] undone; `None` for a broken escape or bytes that are no UTF-8.
pub fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl Sel {
    /// The page's hash for this connection.
    pub fn hash(&self) -> String {
        match self {
            Sel::Link { from, to } => format!("#map/link/{}/{}", encode(from), encode(to)),
            Sel::Bridge { device, to_dante } => format!(
                "#map/bridge/{}/{}",
                encode(device),
                if *to_dante { "to-dante" } else { "to-asio" }
            ),
            Sel::Device { name } => format!("#map/device/{}", encode(name)),
            Sel::Video { id } => format!("#map/video/{}", encode(id)),
            Sel::Service { id } => format!("#map/service/{}", encode(id)),
            Sel::Leg { service, id } => format!("#map/leg/{}/{}", encode(service), encode(id)),
            Sel::Asio { device } => format!("#map/asio/{}", encode(device)),
            Sel::Machine { name } => format!("#map/machine/{}", encode(name)),
        }
    }

    /// The connection a hash names, if it names one.
    pub fn from_hash(hash: &str) -> Option<Sel> {
        let mut parts = hash.strip_prefix("#map/")?.split('/');
        let (kind, a) = (parts.next()?, parts.next()?);
        if matches!(kind, "device" | "video" | "service" | "asio" | "machine") {
            return match (parts.next(), kind) {
                (None, "device") => Some(Sel::Device { name: decode(a)? }),
                (None, "service") => Some(Sel::Service { id: decode(a)? }),
                (None, "asio") => Some(Sel::Asio { device: decode(a)? }),
                (None, "machine") => Some(Sel::Machine { name: decode(a)? }),
                (None, _) => Some(Sel::Video { id: decode(a)? }),
                (Some(_), _) => None,
            };
        }
        let b = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        match (kind, b) {
            ("link", _) => Some(Sel::Link {
                from: decode(a)?,
                to: decode(b)?,
            }),
            ("bridge", "to-dante" | "to-asio") => Some(Sel::Bridge {
                device: decode(a)?,
                to_dante: b == "to-dante",
            }),
            ("leg", _) => Some(Sel::Leg {
                service: decode(a)?,
                id: decode(b)?,
            }),
            _ => None,
        }
    }

    /// The device whose history holds this connection: the receiver, or
    /// the bridge; a device's own (its chart of every connection in, or
    /// its bridge's both ways, as the Devices page had them, #130).
    pub fn device(&self) -> Option<&str> {
        match self {
            Sel::Link { to, .. } => Some(to),
            Sel::Bridge { device, .. } => Some(device),
            Sel::Device { name } => Some(name),
            // An ASIO side: its bridge's both ways (#213).
            Sel::Asio { device } => Some(device),
            // Its own history (`/api/video/<id>`), not a device's.
            Sel::Video { .. } => None,
            // Its own status and settings (#197), no history; a leg's
            // too (#198); a machine's parts each have their own (#260).
            Sel::Service { .. } | Sel::Leg { .. } | Sel::Machine { .. } => None,
        }
    }

    /// The same connection, the names' case aside.
    pub fn same(&self, other: &Sel) -> bool {
        match (self, other) {
            (Sel::Link { from: a, to: b }, Sel::Link { from: c, to: d }) => {
                a.eq_ignore_ascii_case(c) && b.eq_ignore_ascii_case(d)
            }
            (
                Sel::Bridge {
                    device: a,
                    to_dante: x,
                },
                Sel::Bridge {
                    device: b,
                    to_dante: y,
                },
            ) => a.eq_ignore_ascii_case(b) && x == y,
            (Sel::Device { name: a }, Sel::Device { name: b })
            | (Sel::Asio { device: a }, Sel::Asio { device: b })
            | (Sel::Machine { name: a }, Sel::Machine { name: b }) => a.eq_ignore_ascii_case(b),
            (Sel::Video { id: a }, Sel::Video { id: b }) => a == b,
            (Sel::Service { id: a }, Sel::Service { id: b }) => a.eq_ignore_ascii_case(b),
            (Sel::Leg { service: a, id: x }, Sel::Leg { service: b, id: y }) => {
                a.eq_ignore_ascii_case(b) && x == y
            }
            _ => false,
        }
    }
}

/// What a box stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Device,
    /// A source some receiver is subscribed to that is not on the network.
    Missing,
    /// A bridge's ASIO side: no Dante device.
    Asio,
    /// A video node camera-box reports (#124) that is no Dante device.
    Video,
    /// A rig service under the common contract (#197): its name is its id
    /// (`host:port`), under its host's box when the map has one.
    Service,
    /// What a rig service's leg reaches that the map has no box for (#198):
    /// a phone, an ALSA or HDMI leg. A small box under its service.
    Leg,
    /// A display a service shows its page on (#385: presenter's stage TVs),
    /// by its label: a device of its own at the end of its service's leg.
    Screen,
    /// A machine (#260): a PC, a mediabox, a device. A frame whose rows
    /// are its parts (the boxes that hang from it): its Dante devices, its
    /// video node, its rig services ([`machines`]).
    Machine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub kind: NodeKind,
    /// Two small lines under the name.
    pub lines: [String; 2],
    /// A Dante device that is on the network and does not answer the box's
    /// reads (`Device.error`): what is drawn of it is what it said last.
    pub silent: bool,
    /// The clock's word and whether it is good.
    pub badge: Option<(String, bool)>,
    /// Its own dsync clock (the device's follower or its PC's service,
    /// #124): the word and whether it is good; `None` when it gives none.
    pub dsync: Option<(String, State)>,
    /// A camera's own loss at its capture (#124): the word and its state
    /// by its rate (#292, `capture_state`); `None` for a box that counts
    /// none.
    pub capture: Option<(String, State)>,
    /// The quality of the JPEG XS outputs a video node reports (#245: the
    /// strih's program encoder), its worst: the word and its state; `None`
    /// for a box that reports none.
    pub out: Option<(String, State)>,
    /// The quality of the JPEG XS a camera's box sends (#381, `8 bpp`);
    /// empty for every other box and while it is not known.
    pub sends: String,
    /// How many devices answer under its name, when more than one (#169,
    /// dstack's warning): its box says so in red.
    pub same_name: Option<usize>,
    /// A rig service's own health (#197): its box's colour. `None` for
    /// every other box.
    pub health: Option<State>,
    /// A rig service's app as it names itself (#198: the Intercom view
    /// keeps the [`views::INTERCOM`] ones). `None` for every other box.
    pub app: Option<String>,
    /// On a video node's box, the rig service that is the same program
    /// (#259, `service::programs`: an OBS box's): one box and one row for
    /// both. `None` for every other box.
    pub program: Option<Program>,
    /// A machine service's problems after its first (#259): its row says
    /// each, the machine's services that do not run among them (they have
    /// no row of their own).
    pub problems: Vec<String>,
    /// For an ASIO side: its bridge's node; for a rig service (#197): the
    /// box of its host; for a leg's own box (#198): its service. An
    /// attached box stands under that one. For a machine's part (#260):
    /// its machine, whose frame holds it as a row.
    pub of: Option<usize>,
    /// TX and RX channel counts (the column of a device with no connection).
    pub tx: usize,
    pub rx: usize,
    /// A rig service switched off (contract v2 §3, #260): its row has a
    /// hollow dot and says "off", still in its machine (#280). Its video
    /// node's row alike (#259), as the next.
    pub off: bool,
    /// A rig service that does not answer (its config entry or its machine
    /// service names it, #260): said so, still shown.
    pub unreachable: bool,
    /// A rig service whose PC is off or not on the network (#345,
    /// `Service::gone`): grey as an absent Dante device, no trouble; what
    /// the event needs is the event set's (`ready`).
    pub gone: bool,
    /// An absent device heard on another network the box listens on (#188):
    /// plugged in wrong, so its box is drawn whoever placed it.
    pub elsewhere: bool,
    /// A machine its services name (contract v2, #260): the name it went
    /// by before their word (`machines::went_by`: the operator's name, else
    /// its address or its video node's), whose stored place it stands in
    /// while its own name has none. `None` for every other box, while
    /// another box of the rig goes by that name (that box keeps its place),
    /// and for a second machine that went by it (the first keeps it).
    pub went_by: Option<String>,
    /// A machine's parts by name, in its rows' order, read once on the
    /// whole graph (`machines::with_machines`): a view keeps only its own
    /// rows, and the machine stands by the place of any of them (#345).
    pub parts: Vec<String>,
    /// A camera with a cambox whose tally light is not on that cambox's
    /// USB (#265, `lamps::with_lamps`): a warn of its own state. `None` for
    /// every other box, and while no tally service answers.
    pub lamp: Option<crate::lamps::Trouble>,
    /// A Dante device whose PC's Dante-leg filter reads open (#272,
    /// `leg::open`): a bad of its own state, said on its box.
    pub leg_open: bool,
    /// A Dante device that announces itself although its PC's mDNS hub runs
    /// (#307, `mdnshub`): an amber trouble of its own.
    pub past_hub: bool,
    /// A dstack device that loses what it receives (#395, `losing`): the
    /// word and its state by how many a minute.
    pub losing: Option<(String, State)>,
    /// A dstack receiver whose lost packets are not asked again (#164,
    /// `resend::missing`): an amber trouble of its own.
    pub resend_missing: Option<crate::resend::Missing>,
    /// A dstack device's version (#277), and its words when it is behind
    /// the rig's pin: an amber trouble of its own (`dstackver::of`).
    pub dstack: Option<String>,
    pub dstack_off: Option<String>,
    /// What a PC box says of its services' legs (#280), read once on the
    /// whole graph: a view keeps only its own view's lines
    /// (`machines::rows::settle`): a Dante device's service, by name
    /// (it stands under it); a service's lines about its legs to other
    /// boxes, and a device's about its service's legs into it in trouble;
    /// a leg's own box's leg and state.
    pub lead: Option<String>,
    pub leg_lines: Vec<(State, String)>,
    pub leg: Option<(Sel, State)>,
    /// A display's entry in its service's status (`/stage_displays/<id>`),
    /// by which the event set names it (#385). `None` for every other box.
    pub entry: Option<String>,
    /// The event set's entries not ok that this box is (#294,
    /// `readiness::with_readiness`): a bad of its own state, said on its
    /// box and its row. Empty for every other box.
    pub ready: Vec<crate::readiness::Need>,
    /// How the box is reached (#345, [`address`]): the name it answers to
    /// and its addresses, a line each; its web pages.
    pub at: Vec<String>,
    pub pages: Vec<dcontroller_api::Page>,
    /// The name it answers to on the network when that is its own name with
    /// the venue's domain (`strih-snv.lan`): the box's title, said once.
    pub title: Option<String>,
    /// Hidden by its setting and drawn because the page's "N hidden" is on
    /// (`show::apply`): it stands out, the rest steps back.
    pub shown_hidden: bool,
    /// Not of its view (`views::only`): it stands there only as the end of
    /// a line, and goes with the last one left out (#385).
    pub guest: bool,
}

/// The rig service a video node's box is too ([`Node::program`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Its id (`host:port`).
    pub id: String,
    pub app: String,
    pub version: Option<String>,
    /// Its own health, and its first problem (else its state's word).
    pub health: State,
    pub words: String,
}

impl Program {
    /// Its app and version, as a service's row names it.
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("{} {v}", self.app),
            None => self.app.clone(),
        }
    }
}

impl Node {
    /// The id of the rig service this box is: a service's own box, or a
    /// video node's that is the same program (#259). `None` for any other.
    pub fn service(&self) -> Option<&str> {
        match self.kind {
            NodeKind::Service => Some(&self.name),
            _ => self.program.as_ref().map(|p| p.id.as_str()),
        }
    }

    /// A box with its name, its kind and its two lines; nothing else said
    /// of it yet (no clock, no state, hanging from nothing).
    pub fn new(name: impl Into<String>, kind: NodeKind, lines: [String; 2]) -> Node {
        Node {
            name: name.into(),
            kind,
            lines,
            badge: None,
            dsync: None,
            capture: None,
            out: None,
            sends: String::new(),
            same_name: None,
            health: None,
            app: None,
            program: None,
            problems: Vec::new(),
            of: None,
            tx: 0,
            rx: 0,
            off: false,
            unreachable: false,
            gone: false,
            elsewhere: false,
            silent: false,
            went_by: None,
            parts: Vec::new(),
            lamp: None,
            leg_open: false,
            past_hub: false,
            losing: None,
            resend_missing: None,
            dstack: None,
            dstack_off: None,
            lead: None,
            leg_lines: Vec::new(),
            leg: None,
            entry: None,
            ready: Vec::new(),
            at: Vec::new(),
            pages: Vec::new(),
            title: None,
            shown_hidden: false,
            guest: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub sel: Sel,
    pub from: usize,
    pub to: usize,
    pub state: State,
    /// On the line: the receiver's latency (a bridge: its hold time).
    /// Empty for none: a rig service's leg has no label (#206).
    pub label: String,
    /// On the line when audio was lost in the window: `12 late`.
    pub lost: Option<String>,
    /// On the Map's label only, after `label` (#245): a JPEG XS line's
    /// bpp; empty for none. Never in the Links table's latency column.
    pub more: String,
    /// On the Map's label only (#245): a JPEG XS line's quality trouble
    /// in a few words while its quality alone makes its state, drawn in
    /// the state's colour; `None` otherwise.
    pub trouble: Option<String>,
    /// The hover text.
    pub title: String,
    /// How bad, for the worst-first order: lost in the window, then the
    /// window's peak's share of its latency (per mille).
    pub weight: (u64, u32),
    /// Its subscribed channels no live flow carries (#163): the line is
    /// red whatever its figures say.
    pub uncarried: usize,
    /// A rig service's leg (#198): how its line is drawn.
    pub leg: Option<LegLine>,
    /// The state's words when the line's own say more than its kind's
    /// (#219: a Dante line's late packets, still missing and its resend
    /// link); `None`: the kind's words for its state.
    pub words: Option<String>,
    /// The cameras' JPEG XS legs this video line also is (#289): each
    /// service's row in its PC box says it as its leg
    /// (`machines::rows::settle`); a camera listed twice is told twice;
    /// empty for every other line.
    pub senders: Vec<Sender>,
    /// A Dante line whose source left the network a while ago (#345): what
    /// colours it, unless its source is off as a matter of course
    /// (`show::expected_off`).
    pub source_left: bool,
    /// A picture's line that nobody measures now (#345): the node that
    /// reads it, or an end of it, has its PC off.
    pub quiet: bool,
}

/// What a camera's JPEG XS leg says of the video line it is (#289): its
/// service's id, the leg's id, its own state and words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub service: String,
    pub leg: String,
    pub state: State,
    pub words: Option<String>,
}

/// A rig service's leg as the Map draws it (#198): its kind (`data-kind`
/// only: one style for every kind, #206) and its arrows (at the service's
/// end, at the far end).
impl Edge {
    /// The plain text of its Map label (#245): its label, and `more` too
    /// while the line is `chosen` or has no label else (#345: at rest a
    /// line says its latency and what is wrong, the rest is one click away).
    pub fn shown(&self, chosen: bool) -> String {
        let more = chosen || self.label.is_empty();
        [self.label.as_str(), if more { &self.more } else { "" }]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// What is wrong on its Map label: what it lost, else its quality's
    /// trouble (#245).
    pub fn wrong(&self) -> Option<&str> {
        self.lost.as_deref().or(self.trouble.as_deref())
    }

    /// Whether its Map label has anything to say (#206: else no label).
    pub fn has_text(&self) -> bool {
        !self.shown(true).is_empty() || self.wrong().is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegLine {
    pub kind: String,
    pub arrows: (bool, bool),
    /// The far end's entry in the service's status, by which the event set
    /// names it: a wall's (`/walls/<id>`). `None` for every other leg.
    pub entry: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Where the owner put each device (#122): (device, place), the places
    /// in the order their areas stand. Empty: the map is laid out by who
    /// sends and who receives.
    pub places: Vec<(String, String)>,
    /// What stands behind each host of a web page the rig knows (#385,
    /// `address::sites`): (host, box).
    pub sites: Vec<(String, String)>,
    /// The rig's parts with the facts its machines were made from (#260),
    /// kept by `machines::with_machines`: what a change of a join would
    /// make of them is asked of the same grouping (`machines::after_join`).
    pub parts: Vec<machines::Part>,
}

pub fn ms(us: u32) -> String {
    format!("{:.2} ms", f64::from(us) / 1000.0)
}

/// A latency as a line of the map carries it: no trailing zeros
/// (`5 ms`, `0.25 ms`, `8.36 ms`), so the label stays short (#122).
pub fn ms_short(us: u32) -> String {
    trimmed(f64::from(us) / 1000.0)
}

fn trimmed(ms: f64) -> String {
    format!("{} ms", figure(ms))
}

/// A figure as the Map's lines carry it: at most two decimals, no
/// trailing zeros (`4`, `4.5`, `8.36`).
fn figure(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What the owner switched on over the schema (#122).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Show {
    /// Only the connections in trouble stay bright.
    pub problems: bool,
    /// A device looked for by name, lower case; empty for none.
    pub find: String,
    /// The box pointed at (its `data-node`; a machine's head by its
    /// choice's address, [`views::pointed`]): its lines come forward and
    /// their labels go first after the trouble ones (#206).
    pub hover: Option<String>,
    /// The line pointed at, or its label (its `data-edge`): the two stand
    /// out together, though the label lies in its own layer (#206).
    pub line: Option<String>,
}

/// How long ago a device was last seen, in words.
pub fn ago_text(s: u64) -> String {
    match s {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => match s / 86_400 {
            1 => "1 day ago".to_owned(),
            n => format!("{n} days ago"),
        },
    }
}

/// `s` as coarse as [`ago_text`] says it, so what shows it is the same
/// until its words change.
pub fn ago_step(s: u64) -> u64 {
    let unit = match s {
        0..3600 => 60,
        3600..86_400 => 3600,
        _ => 86_400,
    };
    s - s % unit
}

/// `n` with a space between thousands.
pub fn num(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The window a connection's colour speaks of (#142), the same choice as
/// the chart's range under the Map (#200): 5 min, 1 h, 3 h or 6 h.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Span {
    /// What is wrong now: a fault that is over stops colouring the map
    /// after five minutes, not after an hour (#122). The Map opens on it
    /// (#235).
    #[default]
    M5,
    H1,
    H3,
    H6,
}

impl Span {
    pub const ALL: [Span; 4] = [Span::M5, Span::H1, Span::H3, Span::H6];

    /// The window's length, s: the chart's range of the same choice.
    pub fn secs(self) -> i64 {
        match self {
            Span::M5 => 300,
            Span::H1 => 3600,
            Span::H3 => 3 * 3600,
            Span::H6 => 6 * 3600,
        }
    }

    /// The window of a range, s; a range no longer offered (a stale
    /// choice) is the one the Map opens with, 5 min (#200, #235).
    pub fn of_secs(secs: i64) -> Span {
        Span::ALL
            .into_iter()
            .find(|s| s.secs() == secs)
            .unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Span::M5 => "5 min",
            Span::H1 => "1 h",
            Span::H3 => "3 h",
            Span::H6 => "6 h",
        }
    }

    /// In words, after "in the last …".
    pub fn words(self) -> &'static str {
        match self {
            Span::M5 => "5 minutes",
            Span::H1 => "hour",
            Span::H3 => "3 hours",
            Span::H6 => "6 hours",
        }
    }

    /// Late packets in the window.
    pub fn late(self, l: &LinkSummary) -> u64 {
        match self {
            Span::M5 => l.late_5m,
            Span::H1 => l.late_1h,
            Span::H3 => l.late_3h.max(l.late_1h),
            Span::H6 => l.late_6h.max(l.late_3h).max(l.late_1h),
        }
    }

    /// The window in words with what the late packets counted over it are:
    /// accepted (#351) or nothing more to say.
    pub fn late_words(self, l: &LinkSummary) -> String {
        let accepted = l.late_accepted && self.late(l) > 0;
        let more = if accepted { ", accepted" } else { "" };
        format!("in the last {}{more}", self.words())
    }

    /// Seconds with a late packet in the window (#200).
    pub fn late_s(self, l: &LinkSummary) -> u64 {
        match self {
            Span::M5 => l.late_s_5m,
            Span::H1 => l.late_s_1h,
            Span::H3 => l.late_s_3h,
            Span::H6 => l.late_s_6h,
        }
    }

    /// A connection's figures in the window, as its row and its line's
    /// hover show them (#200).
    pub fn figures(self, l: &LinkSummary) -> Figures {
        let (peak_us, latency_us) = self.peak(l);
        Figures {
            peak_us,
            latency_us,
            late_s: self.late_s(l),
            late: self.late(l),
        }
    }

    /// A bridge's underruns in the window (#200): to ASIO, from ASIO.
    pub fn underruns(self, b: &dcontroller_api::BridgeSummary) -> (u64, u64) {
        match self {
            Span::M5 => (b.to_asio_underruns_5m, b.from_asio_underruns_5m),
            Span::H1 => (b.to_asio_underruns_1h, b.from_asio_underruns_1h),
            Span::H3 => (b.to_asio_underruns_3h, b.from_asio_underruns_3h),
            Span::H6 => (b.to_asio_underruns_6h, b.from_asio_underruns_6h),
        }
    }

    /// The window's peak closest to its latency, and that latency (a
    /// server without the longer windows: the hour's).
    pub fn peak(self, l: &LinkSummary) -> (u32, u32) {
        let (p, lat) = match self {
            // Nothing came in the 5 minutes: no peak, against the hour's
            // latency (never the hour's peak: that is what M5 leaves out).
            Span::M5 if l.latency_5m_us == 0 => (0, l.latency_us),
            Span::M5 => (l.peak_5m_us, l.latency_5m_us),
            Span::H1 => (l.peak_us, l.latency_us),
            Span::H3 => (l.peak_3h_us, l.latency_3h_us),
            Span::H6 => (l.peak_6h_us, l.latency_6h_us),
        };
        if lat == 0 {
            (l.peak_us, l.latency_us)
        } else {
            (p, lat)
        }
    }
}

/// A connection's figures in one window ([`Span::figures`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Figures {
    /// The window's peak closest to its latency, and that latency.
    pub peak_us: u32,
    pub latency_us: u32,
    /// Seconds with a late packet, and late packets.
    pub late_s: u64,
    pub late: u64,
}

/// A connection's state in a window: its late packets by their rate a
/// minute, on the owner's scale for a camera's lost pictures
/// ([`dcontroller_api::capture_state`], #345): up to 1 a minute no
/// colour (its hover and its table say the count), above 1 amber, 3 and
/// more red. Late packets earlier than the window are no colour. Its
/// headroom (the peak against the latency) is a figure in the hover, the
/// Links table and the chart, never a colour: amber on a line that plays
/// fine only scares (owner, 7.12.2026, #206; #142 had amber at 90 %).
/// Late packets the box's config accepts for their sender are no colour
/// either (#351): nobody at the rig can do anything about them.
pub fn link_state(l: &LinkSummary, span: Span) -> State {
    late_state(span.late(l), l.late_accepted, span.secs())
}

/// The state of `late` packets in `secs` ([`link_state`]), wherever their
/// count stands: a line, a table, a figure of its panel. At least a minute,
/// so one packet in a chart zoomed to seconds is no colour. A chart's red
/// bars are no state: they are the late packets themselves, any of them.
pub fn late_state(late: u64, accepted: bool, secs: i64) -> State {
    if accepted {
        return State::Ok;
    }
    dcontroller_api::capture_state(late, 0, secs.unsigned_abs().max(60))
}

/// A window's peak as a share of its latency, per mille.
fn per_mille(f: Figures) -> u32 {
    if f.latency_us == 0 {
        return 0;
    }
    u32::try_from(u64::from(f.peak_us) * 1000 / u64::from(f.latency_us)).unwrap_or(u32::MAX)
}

/// Each device's own dsync clock as its box's second badge (#124), from
/// what the devices say of their clocks (`/api/clocks`).
pub fn with_dsync(g: &mut Graph, c: &dcontroller_api::Clocks) {
    for n in g.nodes.iter_mut().filter(|n| n.kind == NodeKind::Device) {
        n.dsync = c
            .nodes
            .iter()
            .find(|x| x.device.eq_ignore_ascii_case(&n.name))
            .map(|x| {
                // Only a trouble that lasts (#345).
                let state = match x.lasting().0 {
                    "ok" => State::Ok,
                    "warn" => State::Warn,
                    _ => State::Bad,
                };
                (x.word().to_owned(), state)
            });
    }
}

/// A video connection's state in a window, as a Dante line's (#124), by the
/// one rule ([`dcontroller_api::video_state`]).
pub fn video_state(c: &dcontroller_api::VideoConn, span: Span) -> State {
    let (_, dup, skip) = video_window(c, span);
    dcontroller_api::video_state(
        video_missing(c, span).total(),
        dup + skip,
        span.secs().unsigned_abs(),
        c.latency_ms.is_some(),
    )
}

/// A JPEG XS link's quality as its node judges its newest 5 s (#245,
/// camera-box issue 1589), by the one reading of its health word the
/// server's log takes too (`QualityHealth`); `None` for a link that
/// carries none or a word it does not know.
pub fn quality_state(c: &dcontroller_api::VideoConn) -> Option<State> {
    use dcontroller_api::QualityHealth as Q;
    Some(match Q::of(c.quality_health.as_deref()?)? {
        Q::Ok => State::Ok,
        Q::Warn => State::Warn,
        Q::Bad => State::Bad,
    })
}

/// Its newest window is no reading of now (#245): its node has had none
/// for too long or none yet (camera-box's "no window line …"), or the
/// server has not read its node for too long ("not read for N s").
pub fn quality_stale(c: &dcontroller_api::VideoConn) -> bool {
    c.quality_problems
        .iter()
        .any(|p| p.starts_with("no window line") || p.starts_with("not read for"))
}

/// A JPEG XS link's quality trouble in a few words, for a label or a
/// badge (#245): its frames per second when its first problem speaks of
/// them (`25 fps`), else that problem without camera-box's "in the last
/// 5 s window", else its health.
pub fn quality_short(c: &dcontroller_api::VideoConn) -> String {
    let Some(p) = c.quality_problems.first() else {
        return format!("quality {}", c.quality_health.as_deref().unwrap_or("none"));
    };
    match c.fps.filter(|f| f.is_finite()) {
        Some(fps) if p.contains(" fps") => format!("{} fps", figure(fps)),
        _ => p
            .strip_suffix(" in the last 5 s window")
            .unwrap_or(p)
            .to_owned(),
    }
}

/// A video line's state (#245): the worse of its frames in the window
/// ([`video_state`]) and its quality now ([`quality_state`]), with the
/// quality's words when the quality is what makes it warn or bad
/// (`quality now: ` and its problems, else its health: a 5 s reading,
/// not the window chosen); `None`: the frames' words.
pub fn video_line_state(c: &dcontroller_api::VideoConn, span: Span) -> (State, Option<String>) {
    let frames = video_state(c, span);
    match quality_state(c) {
        Some(q) if q > frames => (q, (q != State::Ok).then(|| quality_now(c, q))),
        _ => (frames, None),
    }
}

/// A link's quality in words, as now (#245): `quality now: ` and its
/// problems, else its health.
fn quality_now(c: &dcontroller_api::VideoConn, q: State) -> String {
    if c.quality_problems.is_empty() {
        format!("quality now: {}", q.class())
    } else {
        format!("quality now: {}", c.quality_problems.join("; "))
    }
}

/// A JPEG XS output's name (#245): its input name as camera-box gives it
/// (the strih's `camera-box JPEG XS program`), else its id, else
/// `Encoder`.
pub fn encoder_name(c: &dcontroller_api::VideoConn) -> String {
    [&c.sink_input, &c.id]
        .into_iter()
        .find(|t| !t.trim().is_empty())
        .map_or_else(|| "Encoder".to_owned(), Clone::clone)
}

/// A JPEG XS link's bits per pixel as its line and panel show it (#245):
/// `4 bpp`; empty for a link that names none (or none above 0) and while
/// its window is stale ([`quality_stale`]), whose bpp is no reading of
/// now.
pub fn bpp_text(c: &dcontroller_api::VideoConn) -> String {
    if quality_stale(c) {
        return String::new();
    }
    c.bpp
        .filter(|b| b.is_finite() && *b > 0.0)
        .map_or_else(String::new, |b| format!("{} bpp", figure(b)))
}

/// The JPEG XS the camera box `node` sends (#381): as it says itself, else
/// as its receiver reads it, the lowest quality where it sends in several;
/// `None` for any other node and while neither names its quality now.
pub fn camera_sends<'a>(
    v: &'a dcontroller_api::VideoReport,
    node: &str,
) -> Option<&'a dcontroller_api::VideoConn> {
    let camera = |n: &dcontroller_api::VideoNode| {
        n.kind == "cambox" && !n.away() && n.name.eq_ignore_ascii_case(node)
    };
    if !v.nodes.iter().any(camera) {
        return None;
    }
    let sent = v.connections.iter().filter(|c| {
        c.kind == "jxs" && video_from(c).eq_ignore_ascii_case(node) && !bpp_text(c).is_empty()
    });
    let read = |c: &dcontroller_api::VideoConn| c.direction != "out";
    sent.min_by(|a, b| {
        let lower = a.bpp.partial_cmp(&b.bpp);
        (read(a).cmp(&read(b))).then(lower.unwrap_or(std::cmp::Ordering::Equal))
    })
}

/// The JPEG XS outputs a video node reports with their quality (#245:
/// the strih's program encoder, auto bpp, encode time, frames dropped):
/// an `out` record never draws a line, so its quality is its node's.
pub fn outs_of<'a>(
    v: &'a dcontroller_api::VideoReport,
    node: &str,
) -> Vec<&'a dcontroller_api::VideoConn> {
    v.connections
        .iter()
        .filter(|c| {
            c.direction == "out" && c.node.eq_ignore_ascii_case(node) && quality_state(c).is_some()
        })
        .collect()
}

/// A video node's badge for its outputs' quality (#245), as its capture's
/// (#124): the worst output's (`out 8 bpp`, or its trouble in a few
/// words) and its state; `None` without one.
pub fn out_badge(outs: &[&dcontroller_api::VideoConn]) -> Option<(String, State)> {
    let worst = outs.iter().copied().fold(
        None,
        |w: Option<(&dcontroller_api::VideoConn, State)>, c| {
            let st = quality_state(c).unwrap_or(State::Unknown);
            match w {
                Some((_, ws)) if ws >= st => w,
                _ => Some((c, st)),
            }
        },
    )?;
    let (c, st) = worst;
    let word = if st >= State::Warn {
        quality_short(c)
    } else {
        let bpp = bpp_text(c);
        if bpp.is_empty() {
            st.class().to_owned()
        } else {
            bpp
        }
    };
    Some((format!("out {word}"), st))
}

/// A video connection's frames lost, duplicated and skipped in a window.
pub fn video_window(c: &dcontroller_api::VideoConn, span: Span) -> (u64, u64, u64) {
    match span {
        Span::M5 => (c.lost_5m, c.duplicated_5m, c.skipped_5m),
        Span::H1 => (c.lost_1h, c.duplicated_1h, c.skipped_1h),
        Span::H3 => (c.lost_3h, c.duplicated_3h, c.skipped_3h),
        Span::H6 => (c.lost_6h, c.duplicated_6h, c.skipped_6h),
    }
}

/// The pictures missing from a line's program in a window (#259): lost,
/// taken too late, never arrived.
pub fn video_missing(c: &dcontroller_api::VideoConn, span: Span) -> dcontroller_api::Missing {
    let slot = video_slot(span);
    dcontroller_api::Missing {
        lost: video_window(c, span).0,
        late: c.late[slot],
        nothing: c.nothing[slot],
    }
}

/// What a line misses, as its label says it: each kind it has (never
/// arrived, late, then its lost or damaged ones), so it fits beside its
/// latency; its lost ones as before while that is all.
pub fn missing_words(c: &dcontroller_api::VideoConn, m: dcontroller_api::Missing) -> String {
    if m.late == 0 && m.nothing == 0 {
        return video_loss(c, m.lost);
    }
    [
        (m.nothing > 0).then(|| format!("{} never arrived", num(m.nothing))),
        (m.late > 0).then(|| format!("{} late", num(m.late))),
        (m.lost > 0).then(|| video_loss(c, m.lost)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A video line's frames shown twice and left out, as its label says them.
fn uneven_words(dup: u64, skip: u64) -> String {
    [(dup, "duplicated"), (skip, "skipped")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{} {what}", num(n)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The place of the Map's window `span` in a link's per-window counts.
fn video_slot(span: Span) -> usize {
    Span::ALL.iter().position(|s| *s == span).unwrap_or(0)
}

/// What a JPEG XS link's resend did in the window (#281); `None` while
/// its node publishes none.
pub fn video_resend(
    c: &dcontroller_api::VideoConn,
    span: Span,
) -> Option<dcontroller_api::VideoResend> {
    c.resend.map(|r| r[video_slot(span)])
}

/// A JPEG XS link's lost slices in the window (#281).
pub fn video_slices(c: &dcontroller_api::VideoConn, span: Span) -> u64 {
    c.slices[video_slot(span)]
}

/// What a loss on a video line is: a JPEG XS link's pictures are damaged
/// (shown with a slice of the one before), another link's frames lost.
pub fn video_loss(c: &dcontroller_api::VideoConn, n: u64) -> String {
    let what = if c.kind == "jxs" { "damaged" } else { "lost" };
    format!("{} {what}", num(n))
}

/// Where a video connection comes from: its source, or for an input
/// without a named source the input's name (else its kind).
pub fn video_from(c: &dcontroller_api::VideoConn) -> &str {
    c.from_name()
}

/// The video network into the graph (#124 phase 1): a box per video node
/// that is no Dante device already (one name, one box), a line per video
/// connection its receiver reports (`in`, as a Dante line is the
/// receiver's), coloured by the window as a Dante line. A sender's `out`
/// connection is the same flow seen from the other end, no line of its
/// own; an input without a named source starts at a box named after the
/// input. OBS's Dante audio draws nothing: its loss is the box's second line.
/// A JPEG XS line also takes its quality (#245): its state is the worse of
/// its frames and its node's judgement ([`video_line_state`], whose words
/// are the line's `words`), its Map label adds its bpp (`more`, none while
/// stale) and, while its quality alone makes its state, that trouble in a
/// few words (`trouble`); its hover the node's own line and problems. A
/// node's outputs' quality is its box's badge (`out`, [`out_badge`]).
pub fn with_video(g: &mut Graph, v: &dcontroller_api::VideoReport, span: Span) {
    // A node left out of the Map (#182) draws nothing: no box, no line it
    // sends, receives or reports, no badge.
    let kept = |c: &&dcontroller_api::VideoConn| {
        ![c.node.as_str(), video_from(c), c.sink.as_str()]
            .iter()
            .any(|n| left_out(v, n))
    };
    let at = |g: &Graph, name: &str| {
        g.nodes
            .iter()
            .position(|n| n.kind != NodeKind::Asio && n.name.eq_ignore_ascii_case(name))
    };
    // The boxes and the lines are the API's, which the machines' grouping
    // reads its video boxes off too (#260, #259): a box it did not know
    // would stand outside its machine.
    for name in dcontroller_api::machines::video_boxes(v) {
        if at(g, name).is_some() {
            continue;
        }
        let what = v
            .nodes
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(name))
            .map_or_else(|| "video".to_owned(), |n| format!("video · {}", n.kind));
        g.nodes
            .push(Node::new(name, NodeKind::Video, [what, String::new()]));
    }
    for c in v.drawn() {
        let (Some(from), Some(to)) = (at(g, video_from(c)), at(g, &c.sink)) else {
            continue;
        };
        let (state, words) = video_line_state(c, span);
        let (_, dup, skip) = video_window(c, span);
        let missing = video_missing(c, span);
        let lost = missing.total();
        // Its latency when its node gives one (#213); its bpp after it on
        // the Map's label only (#245).
        let label = c.latency_ms.map_or_else(String::new, trimmed);
        let resend = video_resend(c, span);
        // Then what its resend recovered, while it has a reserve (#281, as
        // a Dante line's, #219) and its window is no old one, as its bpp.
        let saved = resend
            .filter(|_| c.resend_hold_ms.is_some_and(|h| h > 0) && !quality_stale(c))
            .map(|r| format!("\u{21bb} {}", num(r.recovered)));
        let more = [Some(bpp_text(c)), saved]
            .into_iter()
            .flatten()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let slices = match video_slices(c, span) {
            0 => String::new(),
            n => format!(" · {} slices lost", num(n)),
        };
        let resend = resend.map_or_else(String::new, |r| {
            format!(
                " · resend: asked {} packets and {} slices, recovered {} packets, too late {} slices",
                num(r.asked_packets),
                num(r.asked_slices),
                num(r.recovered),
                num(r.too_late)
            )
        });
        // What is wrong: frames lost, else its quality's trouble while the
        // quality alone makes its state (#213: a line in trouble says why).
        // …else its frames shown twice or left out (#345).
        let trouble = if words.is_some() {
            Some(quality_short(c))
        } else {
            (state >= State::Warn).then(|| uneven_words(dup, skip))
        }
        .filter(|_| lost == 0);
        let latency = if label.is_empty() {
            "not measured"
        } else {
            label.as_str()
        };
        // The node's own line for its quality and what it finds wrong.
        let quality: String = c
            .quality_detail
            .iter()
            .chain(&c.quality_problems)
            .map(|t| format!(" · {t}"))
            .collect();
        let quiet = end_off(v, c);
        g.edges.push(Edge {
            senders: Vec::new(),
            source_left: false,
            quiet,
            sel: Sel::Video { id: c.id.clone() },
            from,
            to,
            state,
            label: label.clone(),
            lost: (lost > 0).then(|| missing_words(c, missing)),
            uncarried: 0,
            leg: None,
            words,
            more,
            trouble,
            title: format!(
                "{} → {} · {} {} · latency {latency} · frames {}, duplicated {dup}, skipped {skip}{slices}{resend} in the last {}{quality}",
                video_from(c),
                c.sink,
                c.kind,
                c.sink_input,
                missing_words(c, missing),
                span.words()
            ),
            weight: (lost, u32::try_from(dup + skip).unwrap_or(u32::MAX)),
        });
    }
    // OBS's Dante audio (`dante`) is no video line (owner 5.12: a box named
    // after the input on the Video view is odd); its loss is said on the box.
    for c in v
        .connections
        .iter()
        .filter(|c| c.direction == "in" && c.kind == "dante")
        .filter(kept)
    {
        let (lost, _, _) = video_window(c, span);
        if lost > 0
            && let Some(to) = at(g, &c.sink)
        {
            // `rx_holes`: samples OBS read before their packet came, so
            // silence reached it there (obs `dante-input status`, #279).
            g.nodes[to].lines[1] = format!("Dante audio: {} samples lost", num(lost));
        }
    }
    // A camera's own loss at its capture on its box (#124), a node's
    // outputs' quality too (#245).
    for n in v.nodes.iter().filter(|n| !left_out(v, &n.name)) {
        let out = out_badge(&outs_of(v, &n.name));
        if let Some(b) = g
            .nodes
            .iter_mut()
            .find(|b| b.kind != NodeKind::Asio && b.name.eq_ignore_ascii_case(&n.name))
        {
            if let Some(c) = &n.capture {
                b.capture = Some(capture_badge(c, span));
            }
            if out.is_some() {
                b.out.clone_from(&out);
            }
            b.sends = camera_sends(v, &n.name).map_or_else(String::new, bpp_text);
            // Its PC is off (#345): grey, as a service's, and what it last
            // said of its capture and its outputs is no reading of now.
            b.gone = b.kind == NodeKind::Video && n.gone();
            if n.away() {
                (b.capture, b.out) = (None, None);
            }
        }
    }
    quiet_lines(g);
}

/// A picture nobody measures now (#345, [`Edge::quiet`]): how old its last
/// read is, or that no frame came, is no trouble of the line nor of the
/// camera whose leg it is. What the event needs of it is the event set's
/// (#294).
pub(crate) fn quiet_lines(g: &mut Graph) {
    for e in &mut g.edges {
        if !matches!(e.sel, Sel::Video { .. }) {
            continue;
        }
        e.quiet |= g.nodes[e.from].gone || g.nodes[e.to].gone;
        if e.quiet {
            (e.state, e.weight) = (State::Unknown, (0, 0));
            (e.words, e.trouble, e.lost) = (None, None, None);
            e.label.clear();
            e.more.clear();
            for s in &mut e.senders {
                (s.state, s.words) = (State::Unknown, None);
            }
        }
    }
}

/// Video node `name`'s PC is off (#345): what it last said of its pictures
/// is no reading of now.
pub fn pc_off(v: &dcontroller_api::VideoReport, name: &str) -> bool {
    v.nodes
        .iter()
        .any(|n| n.name.eq_ignore_ascii_case(name) && n.away())
}

/// Nobody measures connection `c` now (#345): the PC that reads it, the one
/// that sends it or the one that receives it is off. Whichever kind of box
/// that end is: a camera that is a Dante device too is no video box.
pub fn end_off(v: &dcontroller_api::VideoReport, c: &dcontroller_api::VideoConn) -> bool {
    [c.node.as_str(), video_from(c), c.sink.as_str()]
        .iter()
        .any(|n| pc_off(v, n))
}

/// `name` is left out of the Map (#182), the case aside.
pub fn left_out(v: &dcontroller_api::VideoReport, name: &str) -> bool {
    v.left_out(name)
}

/// What keeps the video network from being seen (#124): its node list not
/// read, or nodes that do not answer; `None` while every node answers.
/// Without it a switched-off rig would only leave an empty Video view.
pub fn video_trouble(v: &dcontroller_api::VideoReport) -> Option<String> {
    if let Some(e) = &v.discovery_error {
        return Some(format!("video node list not read: {e}"));
    }
    // Only one silent for longer than what passes by itself (#345), and none
    // not asked yet.
    let silent: Vec<&dcontroller_api::VideoNode> = v
        .nodes
        .iter()
        .filter(|n| n.silent())
        // Its PC is off: its box says so, and it is no trouble (#345).
        .filter(|n| !n.gone())
        .filter(|n| !left_out(v, &n.name))
        .collect();
    let first = silent.first()?;
    let names: Vec<&str> = silent.iter().map(|n| n.name.as_str()).collect();
    Some(format!(
        "video node{} not answering: {} ({})",
        if silent.len() == 1 { "" } else { "s" },
        names.join(", "),
        first.error.as_deref().unwrap_or_default()
    ))
}

/// A camera node's frames lost at its capture in a window (#124).
pub fn capture_lost(c: &dcontroller_api::VideoCapture, span: Span) -> u64 {
    match span {
        Span::M5 => c.lost_5m,
        Span::H1 => c.lost_1h,
        Span::H3 => c.lost_3h,
        Span::H6 => c.lost_6h,
    }
}

/// A camera's capture loss as a colour by its rate in the window, lost
/// pictures a minute (#292), by the one rule
/// ([`dcontroller_api::capture_state`]).
pub fn capture_state(c: &dcontroller_api::VideoCapture, span: Span) -> State {
    dcontroller_api::capture_state(
        capture_lost(c, span),
        c.covered_s[video_slot(span)],
        span.secs().unsigned_abs(),
    )
}

/// A camera's box badge: its capture clean, or the frames it lost there,
/// coloured by their rate ([`capture_state`]).
pub fn capture_badge(c: &dcontroller_api::VideoCapture, span: Span) -> (String, State) {
    match capture_lost(c, span) {
        0 => ("capture ok".to_owned(), State::Ok),
        n => (format!("capture {} lost", num(n)), capture_state(c, span)),
    }
}

/// How long a line says that its source left the network, s (#345): from
/// where a restart is over to where it is plainly switched off, which is no
/// trouble.
const LEFT_S: std::ops::RangeInclusive<u64> = 60..=600;
/// What such a line says: whole, and on its label.
pub const SOURCE_LEFT: [&str; 2] = ["source off the network", "source off"];

/// For how long the network has not heard `source`, s, while `ch` still
/// takes from it and gets nothing: [`u64::MAX`] when it never did or hears
/// it on another network (#188). `None` while it is listed or its audio
/// arrives.
fn left(d: &Devices, ch: &dcontroller_api::Channels, source: &str) -> Option<u64> {
    let mut takes = ch
        .rx
        .iter()
        .filter(|r| {
            r.source
                .as_ref()
                .is_some_and(|s| s.device.eq_ignore_ascii_case(source))
        })
        .peekable();
    let is = |x: &dcontroller_api::Device| x.name.eq_ignore_ascii_case(source);
    if takes.peek().is_none() || takes.any(|r| r.receiving()) || d.devices.iter().any(is) {
        return None;
    }
    let here = |a: &&dcontroller_api::Absent| is(&a.device) && a.elsewhere.is_none();
    Some(d.absent.iter().find(here).map_or(u64::MAX, |a| a.ago_s))
}

/// The channels of `ch` subscribed to `source` that do not receive while
/// it is listed (#345): how many, and in words each by its name, one its
/// source has no more as such.
fn deaf(d: &Devices, ch: &dcontroller_api::Channels, source: &str) -> Option<(usize, String)> {
    let from = d
        .devices
        .iter()
        .find(|x| x.name.eq_ignore_ascii_case(source))?;
    let deaf: Vec<&dcontroller_api::Source> = ch
        .rx
        .iter()
        .filter(|r| r.state.is_some() && !r.receiving())
        .filter_map(|r| r.source.as_ref())
        .filter(|s| s.device.eq_ignore_ascii_case(source))
        .collect();
    let gone = |s: &dcontroller_api::Source| {
        from.channels.as_ref().is_some_and(|c| {
            !c.tx.is_empty()
                && !c.tx.iter().any(|t| {
                    t.label.eq_ignore_ascii_case(&s.channel)
                        || format!("{:02}", t.channel) == s.channel
                })
        })
    };
    let (gone, silent): (Vec<_>, Vec<_>) = deaf.iter().partition(|s| gone(s));
    let named = |what: &str, all: &[&dcontroller_api::Source]| {
        let names: Vec<&str> = all.iter().map(|s| s.channel.as_str()).collect();
        (!names.is_empty()).then(|| format!("{what}: {}", names.join(", ")))
    };
    let words: Vec<String> = [
        named("source has no channel", &gone),
        named("not received", &silent),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!deaf.is_empty()).then(|| (deaf.len(), words.join(" · ")))
}

/// The summary of the connection `from` into `to`, the names' case aside.
pub fn summary_of<'a>(links: Option<&'a Links>, from: &str, to: &str) -> Option<&'a LinkSummary> {
    links?
        .links
        .iter()
        .find(|l| l.from.eq_ignore_ascii_case(from) && l.to.eq_ignore_ascii_case(to))
}

/// The graph of `d`'s devices and their connections, with `links`'
/// figures: a box per device (and per source off the network that a listed
/// receiver takes, and per bridge's ASIO side), a line per (source, receiver)
/// pair with a subscription and two per bridge.
pub fn build(d: &Devices, links: Option<&Links>, span: Span) -> Graph {
    let mut g = Graph::default();
    for dev in &d.devices {
        let (tx, rx) = dev
            .channels
            .as_ref()
            .map_or((0, 0), |c| (c.tx.len(), c.rx.len()));
        let what = [dev.manufacturer.clone(), dev.model.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let badge = dev.clock.as_ref().map(|c| {
            if c.grandmaster {
                ("PTP GM".to_owned(), true)
            } else if c.sync == "synchronized" {
                ("clock ok".to_owned(), true)
            } else {
                (format!("clock {}", c.sync), false)
            }
        });
        let (dstack, dstack_off) = crate::dstackver::of(dev);
        g.nodes.push(Node {
            silent: dev.error.is_some(),
            badge,
            tx,
            rx,
            leg_open: crate::leg::open(dev.leg_filter.as_deref()),
            resend_missing: crate::resend::missing(dev.resend_missing.as_deref(), links, &dev.name),
            dstack,
            dstack_off,
            ..Node::new(
                dev.name.clone(),
                NodeKind::Device,
                [what, format!("{tx} TX · {rx} RX")],
            )
        });
    }
    let find = |g: &Graph, name: &str| {
        g.nodes
            .iter()
            .position(|n| n.kind != NodeKind::Asio && n.name.eq_ignore_ascii_case(name))
    };
    // A device that was listed and is not now keeps its box (#122): it was
    // switched off, and the owner still needs to see it and its place.
    let mut gone: Vec<(usize, &dcontroller_api::Device)> = Vec::new();
    for a in &d.absent {
        if find(&g, &a.device.name).is_some() {
            continue;
        }
        let lines = match &a.elsewhere {
            // Heard on another network the box listens on (#188).
            Some(e) => [
                "on another network".to_owned(),
                format!("heard at {}", e.address),
            ],
            None => [
                "not on the network".to_owned(),
                format!("last seen {}", ago_text(a.ago_s)),
            ],
        };
        g.nodes.push(Node {
            tx: a.device.channels.as_ref().map_or(1, |c| c.tx.len()),
            rx: a.device.channels.as_ref().map_or(0, |c| c.rx.len()),
            elsewhere: a.elsewhere.is_some(),
            ..Node::new(a.device.name.clone(), NodeKind::Missing, lines)
        });
        gone.push((g.nodes.len() - 1, &a.device));
    }
    let receivers = d
        .devices
        .iter()
        .enumerate()
        .map(|(i, dev)| (i, dev, false))
        .chain(gone.into_iter().map(|(i, dev)| (i, dev, true)))
        .collect::<Vec<_>>();
    for (to, dev, off) in receivers {
        let Some(ch) = dev.channels.as_ref() else {
            continue;
        };
        // The source devices of this receiver, in channel order, each with
        // its channel count.
        let mut sources: Vec<(String, usize)> = Vec::new();
        for r in &ch.rx {
            let Some(s) = r.source.as_ref() else {
                continue;
            };
            match sources
                .iter_mut()
                .find(|(n, _)| n.eq_ignore_ascii_case(&s.device))
            {
                Some((_, n)) => *n += 1,
                None => sources.push((s.device.clone(), 1)),
            }
        }
        for (source, channels) in sources {
            let from = match find(&g, &source) {
                Some(i) => i,
                // Nobody lists the name and only a receiver that is not on
                // this network asks for it (the source was renamed meanwhile,
                // or both are at the other venue): no device here (#345).
                None if off => continue,
                None => {
                    g.nodes.push(Node {
                        tx: 1,
                        ..Node::new(
                            source.clone(),
                            NodeKind::Missing,
                            ["not on the network".to_owned(), String::new()],
                        )
                    });
                    g.nodes.len() - 1
                }
            };
            // A receiver that is off measures nothing, and none does of a
            // source switched off a while ago (#345: the last hour's figures
            // are no reading of now): the line is its last subscription, not
            // measured.
            let left = if off { None } else { left(d, ch, &source) };
            let source_left = left.is_some_and(|s| LEFT_S.contains(&s));
            let idle = off || left.is_some_and(|s| s > *LEFT_S.end());
            let sum = summary_of(links, &source, &dev.name).filter(|_| !idle);
            let set = dev
                .settings
                .as_ref()
                .and_then(|s| s.latency_active_us.or(s.latency_configured_us));
            let label = sum
                .map(|s| s.latency_us)
                .filter(|&l| l > 0)
                .or(set)
                .map_or_else(String::new, ms_short);
            let chans = if channels == 1 {
                "1 channel".to_owned()
            } else {
                format!("{channels} channels")
            };
            let title = match sum {
                Some(s) => {
                    let f = span.figures(s);
                    format!(
                        "{} → {} · {chans} · latency {} · worst peak {} at latency {} · late packets {} {}",
                        g.nodes[from].name,
                        dev.name,
                        ms(s.latency_us),
                        ms(f.peak_us),
                        ms(f.latency_us),
                        num(f.late),
                        span.late_words(s)
                    )
                }
                None if idle && !off => format!(
                    "{} → {} · {chans} · not measured: {}",
                    g.nodes[from].name, dev.name, SOURCE_LEFT[0]
                ),
                None => format!(
                    "{} → {} · {chans} · not measured: the receiver reports no packet times",
                    g.nodes[from].name, dev.name
                ),
            };
            // Subscribed channels no live flow carries (#163), only while
            // the receiver is listed: red, named on the line and in the hover.
            let bad = if off {
                Vec::new()
            } else {
                crate::carriage::on_link(&dev.carriage, &source)
            };
            let mut title = title;
            for c in &bad {
                title.push_str(&format!(" · {}", c.text()));
            }
            // Subscribed channels that do not receive though their source
            // is on the network (#345): the line says which.
            // On the line's label their count, whole in the strip.
            let deaf = if off || !bad.is_empty() {
                None
            } else if source_left {
                let [words, short] = SOURCE_LEFT.map(str::to_owned);
                Some((short, words))
            } else {
                deaf(d, ch, &source).map(|(n, words)| (format!("{n} not received"), words))
            };
            if let Some((_, words)) = &deaf {
                title.push_str(&format!(" · {words}"));
            }
            // On its label once they colour it (#345).
            let late = sum.map_or(0, |s| span.late(s));
            let coloured = sum.is_some_and(|s| link_state(s, span) >= State::Warn);
            // Its resend link (#219), only while anything can arrive.
            let rs = crate::resend::on_line(
                crate::resend::line_of(links, &source, &dev.name).filter(|_| !idle),
                span,
            );
            if let Some(r) = &rs {
                title.push_str(&r.title);
            }
            let window = sum.map_or_else(String::new, |s| span.late_words(s));
            let text = crate::resend::dress(
                rs.as_ref(),
                label,
                (late, coloured),
                sum.is_some(),
                bad.len(),
                &window,
            );
            let state = if text.trouble {
                State::Bad
            } else {
                sum.map_or(State::Unknown, |s| link_state(s, span))
            };
            let state = if deaf.is_some() {
                state.max(State::Warn)
            } else {
                state
            };
            let short = deaf.as_ref().map(|(short, _)| short.clone());
            let lost = match (text.lost, &short) {
                (Some(lost), Some(short)) => Some(format!("{lost} · {short}")),
                (lost, _) => lost,
            };
            let words = match (text.words, deaf) {
                (Some(w), Some((_, d))) => Some(format!("{w} · {d}")),
                (None, Some((_, d))) if coloured => Some(format!("{} late · {d}", num(late))),
                (None, Some((_, d))) => Some(d),
                (w, None) => w,
            };
            g.edges.push(Edge {
                senders: Vec::new(),
                source_left,
                quiet: false,
                sel: Sel::Link {
                    from: g.nodes[from].name.clone(),
                    to: dev.name.clone(),
                },
                from,
                to,
                state,
                label: text.label,
                lost,
                title,
                weight: sum.filter(|s| !s.late_accepted).map_or((0, 0), |s| {
                    let f = span.figures(s);
                    (f.late, per_mille(f))
                }),
                uncarried: bad.len(),
                leg: None,
                words,
                more: String::new(),
                trouble: short,
            });
        }
    }
    for b in links.map(|l| l.bridges.as_slice()).unwrap_or_default() {
        let Some(dev) = find(&g, &b.device) else {
            continue;
        };
        let name = b.last.asio_name().to_owned();
        g.nodes.push(Node {
            of: Some(dev),
            ..Node::new(
                name.clone(),
                NodeKind::Asio,
                [
                    "the bridge's ASIO side".to_owned(),
                    "not a Dante device".to_owned(),
                ],
            )
        });
        let asio = g.nodes.len() - 1;
        let (to_dante, to_asio) = b
            .last
            .card_us()
            .unwrap_or((b.last.asio_to_dante_us(), b.last.dante_to_asio_us()));
        // To Dante: what the bridge plays out of ASIO (its from-ASIO side).
        let (under_to_asio, under_from_asio) = span.underruns(b);
        for (dante, us, under) in [
            (true, to_dante, under_from_asio),
            (false, to_asio, under_to_asio),
        ] {
            let (a, z) = if dante {
                (name.as_str(), "Dante")
            } else {
                ("Dante", name.as_str())
            };
            g.edges.push(Edge {
                senders: Vec::new(),
                source_left: false,
                quiet: false,
                sel: Sel::Bridge {
                    device: g.nodes[dev].name.clone(),
                    to_dante: dante,
                },
                from: if dante { asio } else { dev },
                to: if dante { dev } else { asio },
                state: if under > 0 { State::Bad } else { State::Ok },
                label: ms_short(us),
                lost: (under > 0).then(|| {
                    format!(
                        "{} underrun{}",
                        num(under),
                        if under == 1 { "" } else { "s" }
                    )
                }),
                title: format!(
                    "{a} → {z} inside {} · held {} · underruns {} in the last {}",
                    g.nodes[dev].name,
                    ms(us),
                    num(under),
                    span.words()
                ),
                weight: (under, 0),
                uncarried: 0,
                leg: None,
                words: None,
                more: String::new(),
                trouble: None,
            });
        }
    }
    for s in &d.same_names {
        if let Some(n) = g
            .nodes
            .iter_mut()
            .find(|n| n.kind != NodeKind::Asio && n.name.eq_ignore_ascii_case(&s.name))
        {
            n.same_name = Some(s.devices.len());
        }
    }
    g
}

/// The connection to show when none is chosen: the worst (most lost, then
/// the peak closest to its latency), the first of equals.
pub fn worst(g: &Graph) -> Option<&Edge> {
    g.edges
        .iter()
        .fold(None, |best: Option<&Edge>, e| match best {
            Some(b) if (b.state, b.weight) >= (e.state, e.weight) => Some(b),
            _ => Some(e),
        })
}

/// Every connection, the worst first (most lost, then the peak closest to
/// its latency), equals in the graph's order.
pub fn worst_first(g: &Graph) -> Vec<&Edge> {
    let mut all: Vec<&Edge> = g.edges.iter().collect();
    all.sort_by_key(|e| std::cmp::Reverse((e.state, e.weight)));
    all
}

/// The edge `sel` names, if the graph has it.
pub fn edge_of<'a>(g: &'a Graph, sel: &Sel) -> Option<&'a Edge> {
    g.edges.iter().find(|e| e.sel.same(sel))
}

/// The device's box `name` names (no ASIO side, no missing source).
pub fn node_of(g: &Graph, name: &str) -> Option<usize> {
    // A device that is not on the network is chosen too (#122): its place
    // and its last lines are shown, and it can be forgotten.
    g.nodes.iter().position(|n| {
        matches!(n.kind, NodeKind::Device | NodeKind::Missing) && n.name.eq_ignore_ascii_case(name)
    })
}

/// The video node's box `name` names (#182): chosen for its card.
pub fn video_node_of(g: &Graph, name: &str) -> Option<usize> {
    g.nodes
        .iter()
        .position(|n| n.kind == NodeKind::Video && n.name.eq_ignore_ascii_case(name))
}

/// A rig service's box (#197), by its id: its own, or the video node's
/// that is the same program (#259).
pub fn service_node_of(g: &Graph, id: &str) -> Option<usize> {
    g.nodes
        .iter()
        .position(|n| n.service().is_some_and(|s| s.eq_ignore_ascii_case(id)))
}

/// Whether the network has what `sel` names.
pub fn has(g: &Graph, sel: &Sel) -> bool {
    match sel {
        Sel::Device { name } => node_of(g, name).is_some() || video_node_of(g, name).is_some(),
        Sel::Service { id } => service_node_of(g, id).is_some(),
        Sel::Asio { device } => asio_node_of(g, device).is_some(),
        Sel::Machine { name } => machine_node_of(g, name).is_some(),
        // A leg to its own box inside a frame (#280): the box stands in its
        // service's view, chosen as its leg.
        Sel::Leg { .. } => {
            edge_of(g, sel).is_some()
                || g.nodes
                    .iter()
                    .any(|n| n.leg.as_ref().is_some_and(|l| l.0.same(sel)))
        }
        _ => edge_of(g, sel).is_some(),
    }
}

/// A device's connections: into it, out of it, and inside it (a bridge's
/// two ways), each in the graph's order.
pub fn edges_of(g: &Graph, node: usize) -> [Vec<&Edge>; 3] {
    // Every line drawn to or from a box, a leg too (#213).
    let drawn = |e: &&Edge| {
        matches!(
            e.sel,
            Sel::Link { .. } | Sel::Video { .. } | Sel::Leg { .. }
        )
    };
    [
        g.edges
            .iter()
            .filter(drawn)
            .filter(|e| e.to == node)
            .collect(),
        g.edges
            .iter()
            .filter(drawn)
            .filter(|e| e.from == node)
            .collect(),
        g.edges
            .iter()
            .filter(|e| matches!(e.sel, Sel::Bridge { .. }) && (e.from == node || e.to == node))
            .collect(),
    ]
}

// ---- layout ----

/// A box's width. One unit of the drawing is one pixel or more on the
/// screen (#345), so this is what the words get.
const BOX_W: f64 = 250.0;
/// A Dante device's box with its name alone.
const BOX_H: f64 = 39.0;
/// Between two columns: room for the lines, their labels and the arcs
/// inside one; a wide page gives more, up to `COL_GAP_MAX`.
const COL_GAP: f64 = 104.0;
const COL_GAP_MAX: f64 = 230.0;
/// The room beside the first and the last column: where a line runs as an
/// arc there, else.
const ARC_ROOM: f64 = 104.0;
const EDGE_ROOM: f64 = 28.0;
/// The most a small view is enlarged on a big screen.
const SCALE_MAX: f64 = 1.1;
/// A line's room on a box's side: one with a label, one without.
const PORT_LABEL: f64 = 15.0;
const PORT_BARE: f64 = 9.0;
const GAP: f64 = 18.0;
/// Room between a bridge and its ASIO side, for the two lines' labels.
const ASIO_GAP: f64 = 72.0;
const TOP: f64 = 46.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn mid_y(&self) -> f64 {
        self.y + self.h / 2.0
    }

    fn hits(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// One line's path and where its label may sit ([`labels`] decides
/// whether it is drawn, #206).
#[derive(Debug, Clone, PartialEq)]
pub struct Geo {
    pub d: String,
    pub spots: labels::Spots,
    /// The first line of those that end in one arrow with it (#345): they
    /// carry one label.
    pub bundle: usize,
    /// Its arrow points right (into a box's left side), else left.
    pub right: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    pub width: f64,
    /// The width it needs at one pixel a unit: a narrower page scrolls.
    pub least: f64,
    pub height: f64,
    pub nodes: Vec<Rect>,
    /// Each node's column: 0 sends, 1 and 2 send and receive, 3 receives;
    /// with places set, its place's column.
    pub cols: Vec<usize>,
    pub edges: Vec<Geo>,
    /// The words over the columns: where each starts, and what it says.
    pub titles: Vec<(f64, String)>,
    /// With places set: each place's frame.
    pub areas: Vec<Rect>,
    /// With places set: "no place set"'s column (`titles`, `areas`), when
    /// a box stands there (a place of the owner's may carry its name).
    pub none: Option<usize>,
}

/// What stands over the devices no place was given to.
pub const NO_PLACE: &str = "no place set";

/// The columns of a map laid out by places.
struct Places {
    /// Each box's place.
    cols: Vec<usize>,
    names: Vec<String>,
    /// "no place set"'s place, when a box stands there.
    none: Option<usize>,
}

/// With places set: each node's column, the columns' names and "no place
/// set"'s column. A place stands where it was first
/// used; a device with no place goes to a last column of its own; an ASIO
/// side stays under its bridge.
fn by_place(g: &Graph) -> Places {
    let of = |i: usize| placed_at(g, i).map(|k| g.places[k].1.as_str());
    let top = |i: usize| g.nodes[i].of.is_none();
    // A place is a column when a box at the top stands in it: a box under
    // another stands in that one's column, whatever place its own name has
    // (#213: a service alone on one view, under its PC on another).
    let mut names: Vec<String> = Vec::new();
    for (_, p) in &g.places {
        if !names.contains(p) && (0..g.nodes.len()).any(|i| top(i) && of(i) == Some(p.as_str())) {
            names.push(p.clone());
        }
    }
    let alone = |i: usize| top(i) && of(i).is_none();
    let none = (0..g.nodes.len()).any(alone).then(|| {
        names.push(NO_PLACE.to_owned());
        names.len() - 1
    });
    let last = names.len().saturating_sub(1);
    let col = |i: usize| {
        of(i)
            .and_then(|p| names.iter().position(|x| x == p))
            .unwrap_or(last)
    };
    // An attached box (an ASIO side, a rig service, a leg's own box, a
    // machine's row) stands with the box it hangs from at the top.
    let cols = (0..g.nodes.len()).map(|i| col(root(g, i))).collect();
    Places { cols, names, none }
}

/// The box `i` hangs from at the top: itself when it is attached to none.
/// A loop in `of` (none is built) stops after as many steps as boxes.
fn root(g: &Graph, mut i: usize) -> usize {
    for _ in 0..g.nodes.len() {
        match g.nodes[i].of {
            Some(up) => i = up,
            None => break,
        }
    }
    i
}

/// Each node's column by its part: only sending (0), only receiving (3),
/// both (1 or 2). A device with no connection goes by what its channels
/// allow. The devices that do both are split into two columns so that as
/// many of the connections among them as can run from one column to the
/// other: a line inside one column is an arc over its boxes, which made a
/// real network (a dozen such devices) unreadable.
fn columns(g: &Graph) -> Vec<usize> {
    // A machine's rows stand in its frame (#260): a line's end counts for
    // the machine, and a line between two of its rows for nothing.
    let at = |i: usize| views::unit(g, i);
    let dante =
        |e: &&Edge| matches!(e.sel, Sel::Link { .. } | Sel::Video { .. }) && at(e.from) != at(e.to);
    let outs = |i: usize| {
        g.edges
            .iter()
            .filter(dante)
            .filter(|e| at(e.from) == i)
            .count()
    };
    let ins = |i: usize| {
        g.edges
            .iter()
            .filter(dante)
            .filter(|e| at(e.to) == i)
            .count()
    };
    let mut cols: Vec<usize> = g
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| match (outs(i) > 0, ins(i) > 0) {
            (true, false) => 0,
            (false, true) => 3,
            // The more it sends than it takes, the further left.
            (true, true) => {
                if outs(i) >= ins(i) {
                    1
                } else {
                    2
                }
            }
            (false, false) => match (n.tx > 0, n.rx > 0) {
                (true, false) => 0,
                (false, true) => 3,
                _ => 1,
            },
        })
        .collect();
    // Moves a middle device to the other middle column while that leaves
    // fewer connections inside a column; each move strictly lowers that
    // count, so this ends.
    let inside = |cols: &[usize], i: usize| -> isize {
        g.edges
            .iter()
            .filter(dante)
            .filter_map(|e| match (at(e.from) == i, at(e.to) == i) {
                (true, false) => Some(at(e.to)),
                (false, true) => Some(at(e.from)),
                _ => None,
            })
            .filter(|&o| matches!(cols[o], 1 | 2))
            .map(|o| if cols[o] == cols[i] { 1 } else { -1 })
            .sum()
    };
    loop {
        let mut moved = false;
        for i in 0..g.nodes.len() {
            if g.nodes[i].of.is_some() || !matches!(cols[i], 1 | 2) {
                continue;
            }
            if inside(&cols, i) > 0 {
                cols[i] = 3 - cols[i];
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    for i in 0..g.nodes.len() {
        if g.nodes[i].of.is_some() {
            cols[i] = cols[root(g, i)];
        }
    }
    cols
}

/// A box's side a line leaves or enters by.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

/// The sides line `e` leaves and enters by, with each box's column
/// (`cols`), where each column starts (`xs`) and the boxes' rects; `None`
/// for a line that keeps to no side (a bridge's way straight down to its
/// ASIO side). Across two columns: out of the facing sides. Inside one: an
/// arc at the right going down, at the left going up.
fn sides_of(g: &Graph, e: &Edge, cols: &[usize], rects: &[Rect]) -> Option<(Side, Side)> {
    // A bridge that is a machine's row (#260): its ASIO side stands under
    // the frame, so its two ways run as arcs at the frame's sides (a
    // straight line would cross the rows below it): into Dante on the left,
    // out of it on the right.
    if let Sel::Bridge { to_dante, .. } = e.sel {
        let device = if to_dante { e.to } else { e.from };
        return machine_of(g, device).map(|_| {
            if to_dante {
                (Side::Left, Side::Left)
            } else {
                (Side::Right, Side::Right)
            }
        });
    }
    // A leg to a part of its service inside its frame (#280): no line,
    // no port on a side.
    if !subcols::across(e) || machines::rows::hidden_leg(g, e) {
        return None;
    }
    Some(match cols[e.from].cmp(&cols[e.to]) {
        std::cmp::Ordering::Less => (Side::Right, Side::Left),
        std::cmp::Ordering::Greater => (Side::Left, Side::Right),
        std::cmp::Ordering::Equal if rects[e.from].y < rects[e.to].y => (Side::Right, Side::Right),
        std::cmp::Ordering::Equal => (Side::Left, Side::Left),
    })
}

fn label_width(e: &Edge, chosen: bool) -> f64 {
    // " · " between the latency (and bpp) and what is wrong, when there
    // are both.
    let shown = e.shown(chosen);
    let words = match e.wrong() {
        Some(wrong) if shown.is_empty() => wrong.to_owned(),
        Some(wrong) => format!("{shown} · {wrong}"),
        None => shown,
    };
    words_width(&words)
}

/// How wide a label saying `words` is.
fn words_width(words: &str) -> f64 {
    text::width(words, text::SMALL_PX) + 14.0
}

/// How wide the label of a line in trouble is without its words (#345:
/// where the whole one has no room, the strip says them); `None` for a line
/// whose label says one thing only.
fn short_width(e: &Edge) -> Option<f64> {
    let shown = e.shown(false);
    (!shown.is_empty() && e.wrong().is_some()).then(|| words_width(&shown))
}

/// Which lines end in one arrow at a receiver (#345), per line the first
/// line of its group: the Dante lines of one state and one latency into one
/// side of one box. They are one thing to say, so they carry one label; a
/// line in trouble always stands alone.
fn bundles(g: &Graph, sides: &[Option<(Side, Side)>]) -> Vec<usize> {
    let key = |k: usize| {
        let e = &g.edges[k];
        let one = matches!(e.sel, Sel::Link { .. })
            && e.from != e.to
            && e.wrong().is_none()
            && matches!(e.state, State::Ok | State::Unknown);
        one.then(|| (e.to, sides[k].map(|s| s.1), e.state, e.shown(false)))
    };
    (0..g.edges.len())
        .map(|k| {
            let mine = key(k);
            (0..k)
                .find(|&j| mine.is_some() && key(j) == mine)
                .unwrap_or(k)
        })
        .collect()
}

/// How the lines share box `node`'s side `side`, top to bottom: each port
/// with its lines and its room. The lines leaving a box leave by one port;
/// those coming in end by their bundle, each with room for its label.
/// Ordered by where they head, so none crosses another at the box.
fn ports(
    g: &Graph,
    sides: &[Option<(Side, Side)>],
    bundle: &[usize],
    (node, side): (usize, Side),
    toward: &dyn Fn(usize) -> f64,
) -> Vec<(Vec<usize>, f64)> {
    let mut out: Vec<usize> = Vec::new();
    let mut into: Vec<(usize, Vec<usize>)> = Vec::new();
    for (k, e) in g.edges.iter().enumerate() {
        let Some((a, z)) = sides[k] else { continue };
        if e.from == node && a == side {
            out.push(k);
        }
        if e.to == node && z == side {
            match into.iter_mut().find(|(b, _)| *b == bundle[k]) {
                Some((_, ks)) => ks.push(k),
                None => into.push((bundle[k], vec![k])),
            }
        }
    }
    let mut all: Vec<(Vec<usize>, f64)> = into
        .into_iter()
        .map(|(b, ks)| {
            let room = if g.edges[b].has_text() {
                PORT_LABEL
            } else {
                PORT_BARE
            };
            (ks, room)
        })
        .collect();
    if !out.is_empty() {
        all.push((out, PORT_BARE));
    }
    let mean = |ks: &[usize]| ks.iter().map(|&k| toward(k)).sum::<f64>() / ks.len() as f64;
    all.sort_by(|a, b| {
        mean(&a.0)
            .total_cmp(&mean(&b.0))
            .then_with(|| a.0.cmp(&b.0))
    });
    all
}

/// [`layout_in`] on the narrowest page.
#[cfg(test)]
pub fn layout(g: &Graph) -> Placed {
    layout_in(g, 0.0)
}

/// The layout for a page `room` wide with `high` of its window free for
/// the Map (#345): one unit is one pixel or more, never less. The columns
/// spread over the width; a small view on a big screen is enlarged while
/// it still fits the window whole.
pub fn fit(g: &Graph, room: f64, high: f64) -> Placed {
    let least = layout_in(g, 0.0);
    let scale = (room / least.width)
        .min(high / least.height)
        .clamp(1.0, SCALE_MAX);
    Placed {
        least: least.width,
        ..layout_in(g, room / scale)
    }
}

/// Where everything sits, at least `room` wide: the boxes in their columns
/// (the places, with "no place set" in sub-columns by its own lines, or the
/// four columns of who sends and receives), each ordered to keep its lines
/// short, a bridge's ASIO side right under it; the lines as curves between
/// the columns (straight through a gap of their own past a sub-column), as
/// arcs inside one, as a loop for a device subscribed to itself; the places
/// each line's label may take, best first (which labels are drawn is
/// [`labels::of`]'s, #206).
pub fn layout_in(g: &Graph, room: f64) -> Placed {
    // A place anywhere on the rig: every view stands by places, a box with
    // none in "no place set" (#213). Only a rig with no place at all is
    // laid out by who sends and who receives.
    let placed = !g.places.is_empty() && !g.nodes.is_empty();
    let Places { cols, names, none } = if placed {
        by_place(g)
    } else {
        Places {
            cols: columns(g),
            names: Vec::new(),
            none: None,
        }
    };
    let places = if placed { names.len() } else { 4 };
    // "no place set" in sub-columns by its own lines (#213, `subcols`).
    let grid = subcols::Grid::of(g, &cols, places, none);
    let lcols = &grid.cols;
    // The columns' starts: the gaps between them take what the page gives,
    // the rest stands beside them.
    let beside = |c: usize| {
        let arc = |e: &Edge| {
            lcols[e.from] == c
                && lcols[e.to] == c
                && !machines::rows::hidden_leg(g, e)
                && (e.from == e.to || subcols::across(e) || machine_of(g, e.from).is_some())
        };
        if g.edges.iter().any(arc) {
            ARC_ROOM
        } else {
            EDGE_ROOM
        }
    };
    let (left, right) = (beside(0), beside(grid.count - 1));
    let boxes_w = grid.count as f64 * BOX_W;
    let gaps = (grid.count - 1) as f64;
    let gap = if gaps > 0.0 {
        ((room - left - right - boxes_w) / gaps).clamp(COL_GAP, COL_GAP_MAX)
    } else {
        COL_GAP
    };
    let used = left + right + boxes_w + gaps * gap;
    let width = used.max(room);
    let lxs: Vec<f64> = (0..grid.count)
        .map(|c| (width - used) / 2.0 + left + c as f64 * (BOX_W + gap))
        .collect();
    let lower = |i: usize| g.nodes[i].name.to_lowercase();
    // A column's order: its devices (an ASIO side follows its bridge), in
    // "no place set" every box heading a stack of its own, and the gaps.
    let mut boxes: Vec<Vec<usize>> = vec![Vec::new(); grid.count];
    for i in 0..g.nodes.len() {
        if grid.sub.head[i] {
            boxes[lcols[i]].push(i);
        }
    }
    // With places: a place's devices stand as the owner put them (the
    // order `places` came in); only "no place set" is ordered by the map.
    let rank = |i: usize| placed_at(g, i).unwrap_or(usize::MAX);
    let mut order: Vec<Vec<Slot>> = boxes
        .into_iter()
        .map(|mut col| {
            col.sort_by_key(|&i| (rank(i), lower(i)));
            col.into_iter().map(Slot::Box).collect()
        })
        .collect();
    for (k, &(_, c)) in grid.gaps.iter().enumerate() {
        order[c].push(Slot::Gap(k));
    }
    // The boxes attached to a box, in the graph's order: its ASIO side (with
    // room for the bridge's two lines), then its rig services (#197), each
    // followed by its legs' own boxes (#198).
    let attached = |i: usize| -> Vec<usize> {
        let mut a: Vec<usize> = (0..g.nodes.len())
            .filter(|&k| g.nodes[k].of == Some(i) && !grid.sub.head[k])
            .collect();
        a.sort_by_key(|&k| g.nodes[k].kind != NodeKind::Asio);
        a
    };
    // The room each box needs for the lines at its sides (#345). Which side
    // a line inside one column takes hangs on which of its ends is drawn
    // lower, not known yet: the more of all at the left and all at the
    // right.
    let least: Vec<f64> = {
        let flat = vec![Rect::default(); g.nodes.len()];
        let room = |arcs: Side| -> Vec<f64> {
            let sides: Vec<_> = g
                .edges
                .iter()
                .map(|e| {
                    let s = sides_of(g, e, lcols, &flat)?;
                    let inside = matches!(e.sel, Sel::Bridge { .. });
                    Some(if !inside && lcols[e.from] == lcols[e.to] {
                        (arcs, arcs)
                    } else {
                        s
                    })
                })
                .collect();
            let bundle = bundles(g, &sides);
            let need = |node: usize, side: Side| -> f64 {
                ports(g, &sides, &bundle, (node, side), &|_| 0.0)
                    .iter()
                    .map(|p| p.1)
                    .sum()
            };
            (0..g.nodes.len())
                .map(|i| need(i, Side::Left).max(need(i, Side::Right)))
                .collect()
        };
        room(Side::Left)
            .into_iter()
            .zip(room(Side::Right))
            .map(|(a, b)| a.max(b))
            .collect()
    };
    // The boxes and each gap's height, column by column from the top.
    let place = |order: &[Vec<Slot>]| -> (Vec<Rect>, Vec<f64>, f64) {
        let mut rects = vec![
            Rect {
                x: 0.0,
                y: 0.0,
                w: BOX_W,
                h: BOX_H
            };
            g.nodes.len()
        ];
        let mut gy = vec![0.0f64; grid.gaps.len()];
        let mut heights = vec![0.0f64; order.len()];
        for (c, col) in order.iter().enumerate() {
            let mut y = 0.0;
            for slot in col {
                let i = match *slot {
                    Slot::Box(i) => i,
                    Slot::Gap(k) => {
                        gy[k] = y + subcols::GAP_H / 2.0;
                        y += subcols::GAP_H + GAP;
                        continue;
                    }
                };
                // The box, then what hangs from it, depth first.
                let mut todo = vec![i];
                while let Some(k) = todo.pop() {
                    if g.nodes[k].kind == NodeKind::Machine {
                        // A machine (#260): its frame, a row per part
                        // (each part keeps a rect of its own, so its lines
                        // end at its row); what hangs from a row (a
                        // bridge's ASIO side, a leg's own box) stands under
                        // the frame, in the rows' order.
                        // Its rows and their parts (#280) stand inside it,
                        // a leg's own box too.
                        let (frame, each) =
                            machines::frame(g, k, (lxs[c], y), BOX_W, &|i| least[i]);
                        rects[k] = frame;
                        for &(row, r) in &each {
                            rects[row] = r;
                        }
                        y += frame.h + GAP;
                        for &(row, _) in each.iter().rev() {
                            todo.extend(
                                attached(row)
                                    .into_iter()
                                    .filter(|&a| machines::rows::framed(g, a).is_none())
                                    .rev(),
                            );
                        }
                        continue;
                    }
                    if g.nodes[k].kind == NodeKind::Asio {
                        y += ASIO_GAP - GAP;
                    }
                    let h = boxes::height(g, k, BOX_W).max(least[k] + 8.0);
                    rects[k] = Rect {
                        x: lxs[c],
                        y,
                        w: BOX_W,
                        h,
                    };
                    y += h + GAP;
                    todo.extend(attached(k).into_iter().rev());
                }
            }
            heights[c] = (y - GAP).max(0.0);
        }
        let tallest = heights.iter().copied().fold(BOX_H, f64::max);
        for r in &mut rects {
            r.y += TOP;
        }
        for y in &mut gy {
            *y += TOP;
        }
        (rects, gy, TOP + tallest + 24.0)
    };
    let (mut rects, mut gy, mut height) = place(&order);
    // Each column in turn by the mean height of its devices' partners in
    // the other columns, over every kind of line (#213): connected devices
    // end up at the same height. A gap goes by its line's two ends. With
    // places only the sub-columns of "no place set" are ordered so.
    let turns: Vec<usize> = match grid.none {
        Some(c) => (c..grid.count).collect(),
        None if placed => Vec::new(),
        None => vec![1, 2, 0, 3],
    };
    for _ in 0..3 {
        for &c in &turns {
            let key = |s: Slot| -> f64 {
                let partners: Vec<f64> = match s {
                    Slot::Gap(k) => {
                        let e = &g.edges[grid.gaps[k].0];
                        vec![rects[e.from].mid_y(), rects[e.to].mid_y()]
                    }
                    // A machine's lines are its rows' (#260).
                    Slot::Box(i) => g
                        .edges
                        .iter()
                        .filter(|e| subcols::across(e))
                        .filter_map(|e| {
                            match (views::unit(g, e.from) == i, views::unit(g, e.to) == i) {
                                (true, false) => Some(e.to),
                                (false, true) => Some(e.from),
                                _ => None,
                            }
                        })
                        .filter(|&o| lcols[o] != c)
                        .map(|o| rects[o].mid_y())
                        .collect(),
                };
                match (s, partners.is_empty()) {
                    (Slot::Box(i), true) => rects[i].mid_y(),
                    _ => partners.iter().sum::<f64>() / partners.len() as f64,
                }
            };
            let name = |s: Slot| match s {
                Slot::Box(i) => lower(i),
                Slot::Gap(_) => String::new(),
            };
            let mut keyed: Vec<(f64, String, Slot)> =
                order[c].iter().map(|&s| (key(s), name(s), s)).collect();
            keyed.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            order[c] = keyed.into_iter().map(|k| k.2).collect();
            (rects, gy, height) = place(&order);
        }
    }
    // The sides a line leaves and enters by, and the lines that end in one.
    let sides: Vec<Option<(Side, Side)>> = g
        .edges
        .iter()
        .map(|e| sides_of(g, e, lcols, &rects))
        .collect();
    let bundle = bundles(g, &sides);
    let passed = passes(g, &grid, &rects, &gy);
    // Where line `k` heads from `node`: where it passes the column nearest
    // to it (#213), else its other end.
    let toward = |k: usize, node: usize| -> f64 {
        let e = &g.edges[k];
        let other = if e.from == node { e.to } else { e.from };
        passed[k]
            .iter()
            .min_by_key(|(c, _)| c.abs_diff(lcols[node]))
            .map_or_else(|| rects[other].mid_y(), |&(_, y)| y)
    };
    // A line's height on a box's side: its port's, the ports in the middle
    // of the side.
    let port = |node: usize, side: Side, edge: usize| -> f64 {
        let all = ports(g, &sides, &bundle, (node, side), &|k| toward(k, node));
        let sum: f64 = all.iter().map(|p| p.1).sum();
        // Every port the same share more than it needs.
        let more = ((rects[node].h - sum) / (all.len() + 1) as f64).max(0.0);
        let mut y = rects[node].y;
        for (ks, room) in &all {
            y += more;
            // Out and in may share a box's side: the end meant is `node`'s.
            if ks.contains(&edge) {
                return y + room / 2.0;
            }
            y += room;
        }
        rects[node].mid_y()
    };
    // Per line: its path, the places its label may sit, the label's width.
    let mut edges: Vec<Geo> = Vec::with_capacity(g.edges.len());
    for (k, e) in g.edges.iter().enumerate() {
        let (a, z) = (rects[e.from], rects[e.to]);
        // The path, and where a label `lw` wide may sit, best first.
        let way = |lw: f64| -> (String, Vec<(f64, f64)>) {
            if let (Sel::Bridge { to_dante, .. }, None) = (&e.sel, sides[k]) {
                paths::bridge(a, z, *to_dante)
            } else if e.from == e.to {
                paths::self_loop(a, lw)
            } else {
                let (sa, sz) = sides[k].unwrap_or((Side::Right, Side::Left));
                let x1 = if sa == Side::Right { a.x + a.w } else { a.x };
                let x2 = if sz == Side::Right { z.x + z.w } else { z.x };
                let (y1, y2) = (port(e.from, sa, k), port(e.to, sz, k));
                if sa == sz {
                    // Inside one column: an arc out of the side and back,
                    // its label beside the boxes.
                    let (d, mut spots) = paths::arc((x1, y1), (x2, y2), sa == Side::Right);
                    let out = (lw / 2.0 + 14.0) * if sa == Side::Right { 1.0 } else { -1.0 };
                    let at = spots.iter().map(|&(x, y)| {
                        let off = x - x1;
                        (x1 + if off.abs() < out.abs() { out } else { off }, y)
                    });
                    spots = at.collect();
                    (d, spots)
                } else {
                    // Across: straight between the boxes of each column it
                    // passes, in the way it runs (#213, #345).
                    let mut via = passed[k].clone();
                    if sa == Side::Left {
                        via.reverse();
                    }
                    let mut points = vec![(x1, y1)];
                    for (c, y) in via {
                        let (l, r) = (lxs[c], lxs[c] + BOX_W);
                        let (into, out) = if sa == Side::Right { (l, r) } else { (r, l) };
                        points.extend([(into, y), (out, y)]);
                    }
                    points.push((x2, y2));
                    let (d, mut spots) = paths::through(&points);
                    // First beside its receiver's arrow (#345): the latency
                    // is the receiver's, and the labels stand in a column.
                    let off = (lw / 2.0 + 16.0) * if sz == Side::Left { -1.0 } else { 1.0 };
                    spots.insert(0, (x2 + off, y2));
                    (d, spots)
                }
            }
        };
        let lw = label_width(e, false);
        let (d, spots) = way(lw);
        // A line with no text (a rig service's leg, #206) has no place for
        // a label, even in trouble.
        let spots = if !e.has_text() { Vec::new() } else { spots };
        let short = short_width(e).map(|w| {
            Box::new(labels::Spots {
                at: way(w).1,
                w,
                short: None,
            })
        });
        edges.push(Geo {
            d,
            spots: labels::Spots {
                at: spots,
                w: lw,
                short,
            },
            bundle: bundle[k],
            right: points_right(e, sides[k]),
        });
    }
    let (titles, areas) = if placed {
        heads(names, &lxs, &grid, height)
    } else {
        (sides_titles(&cols, &lxs), Vec::new())
    };
    Placed {
        least: width,
        width,
        height,
        nodes: rects,
        cols,
        edges,
        titles,
        areas,
        none: grid.none,
    }
}

/// Whether line `e`'s arrow points right (#345, owner 25.12.2026: the two
/// ways are told apart by their shade): into a box's left side. A leg with
/// its arrow at its start alone points into that end's side.
fn points_right(e: &Edge, sides: Option<(Side, Side)>) -> bool {
    let Some((a, z)) = sides else {
        return true;
    };
    match &e.leg {
        Some(l) if l.arrows == (true, false) => a == Side::Left,
        _ => z == Side::Left,
    }
}

/// How many shades the lines of one way have.
pub const SHADES: usize = 5;

/// Each line's shade class (#345): its way's letter and its sender's
/// number, so that a bunch of lines is not one colour and the lines of one
/// sender are; the senders of a column take the shades in turn.
fn shades(g: &Graph, p: &Placed) -> Vec<String> {
    let mut from: Vec<usize> = g.edges.iter().map(|e| e.from).collect();
    from.sort_by(|&a, &b| {
        let at = |i: usize| (p.cols[i], p.nodes[i].y);
        at(a)
            .0
            .cmp(&at(b).0)
            .then(at(a).1.total_cmp(&at(b).1))
            .then(a.cmp(&b))
    });
    from.dedup();
    g.edges
        .iter()
        .zip(&p.edges)
        .map(|(e, geo)| {
            let k = from.iter().position(|&i| i == e.from).unwrap_or(0) % SHADES;
            format!("{}{k}", if geo.right { 'r' } else { 'l' })
        })
        .collect()
}

/// How far apart two lines pass between the same two boxes.
const PASS_STEP: f64 = 4.0;

/// Where each line passes the columns between its two ends, per line
/// (column, height) from the left: the gap it keeps in a sub-column of "no
/// place set" (`gy`, [`subcols::Grid::gaps`]), and in any other column the
/// room between two boxes (or under the last) nearest to its straight way
/// (#345): a line behind a box reads as that box's.
fn passes(g: &Graph, grid: &subcols::Grid, rects: &[Rect], gy: &[f64]) -> Vec<Vec<(usize, f64)>> {
    let mut out: Vec<Vec<(usize, f64)>> = (0..g.edges.len())
        .map(|k| {
            grid.gaps_of(k)
                .into_iter()
                .map(|(c, i)| (c, gy[i]))
                .collect()
        })
        .collect();
    for c in 0..grid.count {
        // The column's boxes top to bottom: a machine by its frame.
        let mut col: Vec<&Rect> = (0..g.nodes.len())
            .filter(|&i| {
                grid.cols[i] == c
                    && machine_of(g, i).is_none()
                    && machines::rows::framed(g, i).is_none()
            })
            .map(|i| &rects[i])
            .collect();
        col.sort_by(|a, b| a.y.total_cmp(&b.y));
        let Some(last) = col.last() else {
            continue;
        };
        let rooms: Vec<f64> = col
            .windows(2)
            .map(|w| (w[0].y + w[0].h + w[1].y) / 2.0)
            .chain([last.y + last.h + GAP / 2.0])
            .collect();
        // Each line's room: the nearest to its straight way.
        let mut through: Vec<(usize, usize, f64)> = Vec::new();
        for (k, e) in g.edges.iter().enumerate() {
            let (a, z) = (grid.cols[e.from], grid.cols[e.to]);
            let kept = out[k].iter().any(|p| p.0 == c);
            if !subcols::across(e) || machines::rows::hidden_leg(g, e) || kept {
                continue;
            }
            if c <= a.min(z) || c >= a.max(z) {
                continue;
            }
            let t = (c as f64 - a as f64) / (z as f64 - a as f64);
            let (y1, y2) = (rects[e.from].mid_y(), rects[e.to].mid_y());
            let way = y1 + (y2 - y1) * t;
            let near = (0..rooms.len())
                .min_by(|&i, &j| (rooms[i] - way).abs().total_cmp(&(rooms[j] - way).abs()))
                .unwrap_or(0);
            through.push((near, k, way));
        }
        for (r, room) in rooms.iter().enumerate() {
            let mut mine: Vec<&(usize, usize, f64)> = through.iter().filter(|x| x.0 == r).collect();
            mine.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.cmp(&b.1)));
            let step = PASS_STEP.min((GAP - 4.0) / mine.len().max(1) as f64);
            for (n, &&(_, k, _)) in mine.iter().enumerate() {
                let off = (n as f64 - (mine.len() - 1) as f64 / 2.0) * step;
                out[k].push((c, room + off));
            }
        }
    }
    for p in &mut out {
        p.sort_by_key(|x| x.0);
    }
    out
}

/// With places: each place's title over its column and its area, "no
/// place set"'s holding every sub-column.
fn heads(
    names: Vec<String>,
    xs: &[f64],
    grid: &subcols::Grid,
    height: f64,
) -> (Vec<(f64, String)>, Vec<Rect>) {
    let titles = names
        .into_iter()
        .enumerate()
        .map(|(c, n)| (xs[c] - 8.0, n))
        .collect();
    let areas = (0..xs.len() - grid.deepest)
        .map(|c| {
            let last = if Some(c) == grid.none {
                c + grid.deepest
            } else {
                c
            };
            Rect {
                x: xs[c] - 20.0,
                y: 4.0,
                w: xs[last] - xs[c] + BOX_W + 40.0,
                h: height - 8.0,
            }
        })
        .collect();
    (titles, areas)
}

/// With no place: the titles of the columns in use; the two middle columns
/// share one, over the first in use.
fn sides_titles(cols: &[usize], xs: &[f64]) -> Vec<(f64, String)> {
    let middle = if cols.contains(&1) { 1 } else { 2 };
    [
        "sends",
        "sends and receives",
        "sends and receives",
        "receives",
    ]
    .iter()
    .enumerate()
    .filter(|(i, _)| cols.contains(i) && (!matches!(i, 1 | 2) || *i == middle))
    .map(|(i, t)| (xs[i], (*t).to_owned()))
    .collect()
}

// ---- drawing ----

/// `text` safe inside SVG text and attributes.
pub fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// More connections than this and the lines are drawn thinner. A line
/// keeps its latency where it fits (#206, owner 7.12.2026: trouble first,
/// then the box pointed at or chosen); "Problems only" dims the good ones.
pub const QUIET_OVER: usize = 12;

/// The schema as SVG: a box per node (`data-node`), a line per connection
/// (`data-edge`: its hash), `chosen` standing out with its two ends.
#[cfg(test)]
pub fn svg(g: &Graph, p: &Placed, chosen: Option<&Sel>) -> String {
    svg_with(g, p, chosen, &Show::default())
}

/// A line's arrows, and for a rig service's leg (#198) its class and data:
/// drawn like every line, an arrow per way, its kind only as data (#206).
fn marks(e: &Edge, shade: &str) -> (&'static str, String, String) {
    let class = match e.state {
        State::Ok => shade,
        s => s.class(),
    };
    let end = format!(r#" marker-end="url(#map-arrow-{class})""#);
    match &e.leg {
        None => ("", String::new(), end),
        Some(l) => {
            let dir = match dcontroller_api::service::way(l.arrows) {
                "" => "none",
                w => w,
            };
            let (at_start, at_end) = l.arrows;
            let start = if at_start {
                format!(r#" marker-start="url(#map-arrow-start-{class})""#)
            } else {
                String::new()
            };
            (
                " leg",
                format!(r#" data-kind="{}" data-direction="{dir}""#, esc(&l.kind)),
                format!("{start}{}", if at_end { end.as_str() } else { "" }),
            )
        }
    }
}

/// The schema with what the owner switched on: only the problems bright,
/// a device looked for marked.
pub fn svg_with(g: &Graph, p: &Placed, chosen: Option<&Sel>, show: &Show) -> String {
    let good = |e: &Edge| matches!(e.state, State::Ok | State::Unknown);
    let on = |e: &Edge| chosen.is_some_and(|c| c.same(&e.sel));
    // A chosen box of any kind (#213): marked, its lines brought forward,
    // the rest stepped back.
    let device = chosen_box(g, chosen);
    let dense = g.edges.len() > QUIET_OVER;
    // The box pointed at: its lines come forward (#206); a machine's
    // head brings the lines of all its rows (#260).
    let at = show
        .hover
        .as_deref()
        .map_or_else(Vec::new, |h| views::pointed(g, h));
    let hover = show.hover.as_deref().filter(|_| !at.is_empty());
    let pointed = |e: &Edge| at.contains(&e.from) || at.contains(&e.to);
    // The labels that fit, trouble first (#206).
    let kept = labels::of(g, p, chosen, hover, show.line.as_deref());
    let mut s = format!(
        r#"<svg class="map{}{}{}{}{}{}" style="min-width:{:.0}px" viewBox="0 0 {:.0} {:.0}" role="img" aria-label="Devices and their connections">"#,
        if chosen.is_some() { " has-sel" } else { "" },
        if device.is_some() { " has-device" } else { "" },
        if dense { " dense" } else { "" },
        if show.problems { " problems" } else { "" },
        if hover.is_some() { " focus-on" } else { "" },
        if g.nodes.iter().any(|n| n.shown_hidden) {
            " shows-hidden"
        } else {
            ""
        },
        p.least,
        p.width,
        p.height
    );
    s.push_str("<defs>");
    // A good line's arrow has its shade.
    let shaded = (0..SHADES).flat_map(|k| [format!("r{k}"), format!("l{k}")]);
    let arrows = ["ok", "warn", "bad", "unknown"].map(str::to_owned);
    for c in arrows.into_iter().chain(shaded) {
        s.push_str(&format!(
            r#"<marker id="map-arrow-{c}" class="arrow {c}" viewBox="0 0 10 10" refX="9" refY="5" markerUnits="userSpaceOnUse" markerWidth="11" markerHeight="11" orient="auto"><path d="M0,0 L10,5 L0,10 z"/></marker>"#
        ));
        // A leg coming to its service (#198): the arrow at the line's start.
        s.push_str(&format!(
            r#"<marker id="map-arrow-start-{c}" class="arrow {c}" viewBox="0 0 10 10" refX="9" refY="5" markerUnits="userSpaceOnUse" markerWidth="11" markerHeight="11" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z"/></marker>"#
        ));
    }
    s.push_str("</defs>");
    // A place's name as the page's script reads it off an area or a box
    // (`drag.rs`): empty for "no place set".
    let place_at = |col: usize| {
        p.titles
            .get(col)
            .map(|(_, n)| n.as_str())
            .filter(|_| !p.areas.is_empty() && Some(col) != p.none)
            .unwrap_or("")
    };
    for (c, r) in p.areas.iter().enumerate() {
        s.push_str(&format!(
            r#"<rect class="area" data-testid="map-area" data-place="{}" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="14"/>"#,
            esc(place_at(c)),
            r.x,
            r.y,
            r.w,
            r.h
        ));
    }
    for (c, (x, title)) in p.titles.iter().enumerate() {
        // A place's title is its handle: dragged, it moves the place among
        // the places (`drag.rs`).
        let handle = match place_at(c) {
            "" => String::new(),
            name => format!(r#" data-place="{}""#, esc(name)),
        };
        s.push_str(&format!(
            r#"<text class="col-title"{handle} x="{x}" y="22">{}</text>"#,
            esc(title)
        ));
    }
    // A chosen machine's lines are its rows' (#260).
    let holds = |d: usize, x: usize| x == d || machine_of(g, x) == Some(d);
    let of = |e: &Edge| device.is_some_and(|d| holds(d, e.from) || holds(d, e.to));
    let mut ends: Vec<usize> = g
        .edges
        .iter()
        .filter(|e| on(e) || of(e))
        .flat_map(|e| [e.from, e.to])
        .collect();
    // A frame stays bright with a row that does, a chosen machine's rows
    // with it, a chosen row's frame with it.
    let with: Vec<usize> = (0..g.nodes.len())
        .filter(|&i| {
            ends.iter().any(|&x| machine_of(g, x) == Some(i))
                || device
                    .is_some_and(|d| machine_of(g, d) == Some(i) || machine_of(g, i) == Some(d))
        })
        .collect();
    ends.extend(with);
    // The chosen line last: on top of the others.
    let mut order: Vec<usize> = (0..g.edges.len()).collect();
    order.sort_by_key(|&k| on(&g.edges[k]));
    // The kept labels, one layer over every line and under every box
    // (#206): a label inside its own line lay under every later line.
    let mut lbls = String::new();
    let shades = shades(g, p);
    let say = labels::say(g, chosen, hover, show.line.as_deref());
    for k in order {
        let (e, geo) = (&g.edges[k], &p.edges[k]);
        // A leg to a part of its service inside its frame (#280): the
        // part is a row under it, no line.
        if machines::rows::hidden_leg(g, e) {
            continue;
        }
        let class = e.state.class();
        let (from, to) = (&g.nodes[e.from].name, &g.nodes[e.to].name);
        let hash = esc(&e.sel.hash());
        // The line's look, its label's too: its state, chosen, of the
        // chosen device, its box pointed at, stepped back, itself pointed
        // at (or its label).
        // A good line's shade: amber, red and grey have none.
        let shade = match e.state {
            State::Ok => format!(" {}", shades[k]),
            _ => String::new(),
        };
        let look = format!(
            "{class}{shade}{}{}{}{}{}{}",
            if g.nodes[e.from].shown_hidden || g.nodes[e.to].shown_hidden {
                " was-hidden"
            } else {
                ""
            },
            if on(e) { " sel" } else { "" },
            if of(e) { " of" } else { "" },
            if pointed(e) { " focus" } else { "" },
            if show.problems && good(e) {
                " quiet"
            } else {
                ""
            },
            if show.line.as_deref().is_some_and(|l| esc(l) == hash) {
                " hov"
            } else {
                ""
            },
        );
        // Its label, when it fits (#206).
        if let Some(l) = kept[k] {
            lbls.push_str(&labels::svg(e, &l, &look, &hash, say[k]));
        }
        let (leg, leg_attrs, arrows) = marks(e, &shades[k]);
        // Every kind of line drawn alike (#213): its state is its look.
        s.push_str(&format!(
            r#"<g class="edge {look}{leg}" data-testid="map-edge" data-edge="{}" data-from="{}" data-to="{}" data-state="{class}"{leg_attrs}><path class="line" d="{}"{arrows}/><path class="hit" data-group="{}" d="{}"><title>{}</title></path></g>"#,
            hash,
            esc(from),
            esc(to),
            geo.d,
            geo.bundle,
            geo.d,
            esc(&e.title),
        ));
    }
    s.push_str(&lbls);
    let marks = boxes::Marks {
        states: (0..g.nodes.len())
            .map(|i| machines::rows::shown_state(g, i))
            .collect(),
        chosen: device,
        ends,
        problems: show.problems,
        find: &show.find,
    };
    for i in 0..g.nodes.len() {
        s.push_str(&boxes::svg(g, p, i, place_at(p.cols[i]), &marks));
    }
    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_video_node_left_out_draws_nothing_and_raises_nothing() {
        use dcontroller_api::{VideoCapture, VideoConn, VideoNode, VideoReport};
        // Owner 5.12: cam2 has another role, not the editing rig, yet it
        // stood on the Map with its errors.
        let conn = |id: &str, source: &str, lost_1h| VideoConn {
            id: id.into(),
            node: "strih".into(),
            source: source.into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            lost_1h,
            ..VideoConn::default()
        };
        let node = |name: &str, error: Option<&str>| VideoNode {
            name: name.into(),
            kind: "cambox".into(),
            error: error.map(Into::into),
            capture: Some(VideoCapture {
                lost_1h: 5,
                ..VideoCapture::default()
            }),
            ..VideoNode::default()
        };
        let mut v = VideoReport {
            nodes: vec![node("cam2", Some("No route to host")), node("cam3", None)],
            connections: vec![
                conn("a", "cam2", 9),
                conn("b", "cam3", 0),
                // cam2's own outputs, reported by cam2.
                VideoConn {
                    node: "cam2".into(),
                    ..conn("c", "cam2", 0)
                },
            ],
            ..VideoReport::default()
        };
        assert!(video_trouble(&v).unwrap().contains("cam2"));
        v.left_out = vec!["CAM2".into()];
        let mut g = Graph::default();
        with_video(&mut g, &v, Span::H1);
        let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["cam3", "strih"]);
        assert_eq!(g.edges.len(), 1);
        assert!(matches!(&g.edges[0].sel, Sel::Video { id } if id == "b"));
        assert!(testkit::wrong(&g).is_empty());
        assert_eq!(video_trouble(&v), None);
        assert!(left_out(&v, "cam2") && !left_out(&v, "cam3"));
    }

    #[test]
    fn an_obs_boxs_dante_audio_is_no_video_line_and_its_loss_is_on_the_box() {
        use dcontroller_api::{VideoConn, VideoReport};
        // Owner 5.12: a "dante-input" box and line on the Video view is
        // odd and unclear; OBS's Dante audio is no video connection.
        let conn = |id: &str, kind: &str, input: &str, lost_1h| VideoConn {
            id: id.into(),
            node: "strih".into(),
            sink: "strih".into(),
            sink_input: input.into(),
            kind: kind.into(),
            direction: "in".into(),
            lost_1h,
            ..VideoConn::default()
        };
        let v = VideoReport {
            connections: vec![
                conn("d", "dante", "dante-input", 40768),
                conn("n", "ndi", "CG-obs", 0),
            ],
            ..VideoReport::default()
        };
        let mut g = Graph::default();
        with_video(&mut g, &v, Span::H1);
        let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["CG-obs", "strih"]);
        assert_eq!(g.edges.len(), 1);
        assert!(matches!(&g.edges[0].sel, Sel::Video { id } if id == "n"));
        assert_eq!(g.nodes[1].lines[1], "Dante audio: 40 768 samples lost");
        // No loss: nothing said.
        let v = VideoReport {
            connections: vec![conn("d", "dante", "dante-input", 0)],
            ..VideoReport::default()
        };
        let mut g = Graph::default();
        with_video(&mut g, &v, Span::H1);
        assert!(g.nodes.is_empty() && g.edges.is_empty());
    }

    #[test]
    fn the_audio_and_the_video_layer_each_keep_their_own_connections() {
        use dcontroller_api::{VideoConn, VideoReport};
        let mut g = build(&net(), None, Span::H1);
        let audio_edges = g.edges.len();
        let audio_nodes: Vec<String> = g.nodes.iter().map(|n| n.name.clone()).collect();
        assert!(audio_edges > 0);
        // A camera into a Dante device's PC, and one into a video-only box.
        let first = g
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Device)
            .unwrap()
            .name
            .clone();
        let conn = |id: &str, source: &str, sink: &str| VideoConn {
            id: id.into(),
            node: "strih".into(),
            source: source.into(),
            sink: sink.into(),
            kind: "jxs".into(),
            direction: "in".into(),
            ..VideoConn::default()
        };
        let v = VideoReport {
            connections: vec![conn("a", "cam1", &first), conn("b", "cam2", "strih")],
            ..VideoReport::default()
        };
        with_video(&mut g, &v, Span::H1);
        g.places = vec![(first.clone(), "FOH".into())];

        let a = only(&g, Layer::Audio);
        assert_eq!(a.edges.len(), audio_edges);
        assert!(a.edges.iter().all(|e| !matches!(e.sel, Sel::Video { .. })));
        let names: Vec<String> = a.nodes.iter().map(|n| n.name.clone()).collect();
        assert_eq!(names, audio_nodes);
        // A bridge's ASIO side still points at its bridge.
        for n in a.nodes.iter().filter(|n| n.kind == NodeKind::Asio) {
            assert_eq!(a.nodes[n.of.unwrap()].kind, NodeKind::Device);
        }

        let v = only(&g, Layer::Video);
        let mut names: Vec<&str> = v.nodes.iter().map(|n| n.name.as_str()).collect();
        names.sort_unstable();
        let mut want = vec!["cam1", "cam2", "strih", first.as_str()];
        want.sort_unstable();
        assert_eq!(names, want);
        let ends: Vec<(&str, &str)> = v
            .edges
            .iter()
            .map(|e| (v.nodes[e.from].name.as_str(), v.nodes[e.to].name.as_str()))
            .collect();
        assert_eq!(ends, [("cam1", first.as_str()), ("cam2", "strih")]);
        assert_eq!(v.places, g.places);
        assert_eq!(
            Layer::of(&Sel::Video { id: "a".into() }),
            Some(Layer::Video)
        );
        assert_eq!(
            Layer::of(&Sel::Link {
                from: "x".into(),
                to: "y".into()
            }),
            Some(Layer::Audio)
        );
        assert_eq!(Layer::of(&Sel::Device { name: "x".into() }), None);
    }

    #[test]
    fn a_video_line_is_the_receivers_view_and_an_unnamed_source_is_named_by_its_input() {
        use dcontroller_api::{VideoConn, VideoReport};
        let mut g = build(&net(), None, Span::H1);
        let conn = |id: &str, source: &str, sink: &str, input: &str, dir: &str| VideoConn {
            id: id.into(),
            node: "strih".into(),
            source: source.into(),
            sink: sink.into(),
            sink_input: input.into(),
            kind: "jxs".into(),
            direction: dir.into(),
            latency_ms: Some(36.0),
            ..VideoConn::default()
        };
        let v = VideoReport {
            connections: vec![
                conn("in", "cam2", "strih", "JXS cam2 src", "in"),
                // The same flow as the camera sends it, and the camera's NDI.
                conn("cam-out", "cam2", "10.0.0.2:7002", "", "out"),
                conn("ndi-out", "cam2", "", "", "out"),
                // An input without a named source (the CG over NDI).
                conn("cg", "", "strih", "CG-obs", "in"),
            ],
            ..VideoReport::default()
        };
        let before = g.nodes.len();
        with_video(&mut g, &v, Span::H1);
        let names: Vec<&str> = g.nodes[before..].iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["cam2", "strih", "CG-obs"]);
        let ids: Vec<String> = g
            .edges
            .iter()
            .filter_map(|e| match &e.sel {
                Sel::Video { id } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, ["in", "cg"]);
    }

    #[test]
    fn a_camera_says_the_quality_it_sends() {
        use dcontroller_api::{VideoConn, VideoNode, VideoReport};
        let node = |name: &str, kind: &str| VideoNode {
            name: name.into(),
            kind: kind.into(),
            ..VideoNode::default()
        };
        let conn = |node: &str, direction: &str, bpp: f64| VideoConn {
            node: node.into(),
            source: "cam2".into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: direction.into(),
            bpp: Some(bpp),
            ..VideoConn::default()
        };
        let mut v = VideoReport {
            nodes: vec![node("cam2", "cambox"), node("strih", "obs")],
            connections: vec![conn("strih", "in", 6.0), conn("cam2", "out", 8.0)],
            ..VideoReport::default()
        };
        let says = |v: &VideoReport, name: &str| camera_sends(v, name).map(bpp_text);
        // As it says itself; as the strih reads it when it does not.
        assert_eq!(says(&v, "CAM2").as_deref(), Some("8 bpp"));
        v.connections[1].bpp = None;
        assert_eq!(says(&v, "cam2").as_deref(), Some("6 bpp"));
        // An old window is no reading of now.
        v.connections[0].quality_problems = vec!["no window line yet".into()];
        assert_eq!(says(&v, "cam2"), None);
        v.connections[0].quality_problems.clear();
        // An NDI output has none, a strih is no camera.
        v.connections[0].kind = "ndi".into();
        assert_eq!(says(&v, "cam2"), None);
        v.connections[0] = conn("strih", "in", 6.0);
        v.nodes[0].kind = "obs".into();
        assert_eq!(says(&v, "cam2"), None);
        // Each camera its own; one that sends in two says the lower.
        v.nodes[0].kind = "cambox".into();
        v.nodes.insert(0, node("cam1", "cambox"));
        let of = |source: &str, bpp: f64| VideoConn {
            source: source.into(),
            ..conn(source, "out", bpp)
        };
        let two = VideoReport {
            connections: vec![of("cam1", 4.0), of("cam2", 8.0), of("cam2", 6.0)],
            ..v.clone()
        };
        assert_eq!(says(&two, "cam1").as_deref(), Some("4 bpp"));
        assert_eq!(says(&two, "cam2").as_deref(), Some("6 bpp"));
        v.nodes.remove(0);
        // On its box on the Map, and gone with its PC.
        let on_the_map = |v: &VideoReport| {
            let mut g = Graph::default();
            with_video(&mut g, v, Span::M5);
            let cam = g.nodes.iter().find(|n| n.name == "cam2").expect("cam2");
            cam.sends.clone()
        };
        assert_eq!(on_the_map(&v), "6 bpp");
        v.nodes[0].error = Some("No route to host (os error 113)".into());
        assert!(v.nodes[0].away());
        assert_eq!(on_the_map(&v), "");
    }

    #[test]
    fn an_unread_node_list_or_a_silent_video_node_is_named() {
        use dcontroller_api::{VideoNode, VideoReport};
        let node = |name: &str, error: Option<&str>| VideoNode {
            name: name.into(),
            kind: "cambox".into(),
            error: error.map(str::to_owned),
            ..VideoNode::default()
        };
        let mut v = VideoReport {
            nodes: vec![node("cam1", None), node("cam2", None)],
            ..VideoReport::default()
        };
        assert_eq!(video_trouble(&v), None);
        v.nodes[0].error = Some("not asked yet".into());
        assert_eq!(video_trouble(&v), None);
        v.nodes[0].error = None;
        // No video configured: nothing to say.
        assert_eq!(video_trouble(&VideoReport::default()), None);
        v.nodes[1].error = Some("HTTP 404".into());
        assert_eq!(
            video_trouble(&v).unwrap(),
            "video node not answering: cam2 (HTTP 404)"
        );
        v.nodes[0].error = Some("no route".into());
        assert_eq!(
            video_trouble(&v).unwrap(),
            "video nodes not answering: cam1, cam2 (no route)"
        );
        v.discovery_error = Some("No route to host".into());
        assert_eq!(
            video_trouble(&v).unwrap(),
            "video node list not read: No route to host"
        );
    }

    #[test]
    fn a_name_two_devices_answer_under_is_said_in_red_on_its_box() {
        let mut d = net();
        d.same_names = vec![dcontroller_api::SameName {
            name: "DESK".into(),
            devices: vec![Default::default(), Default::default(), Default::default()],
        }];
        let g = build(&d, None, Span::H1);
        let desk = g.nodes.iter().find(|n| n.name == "desk").unwrap();
        assert_eq!(desk.same_name, Some(3));
        assert!(
            g.nodes
                .iter()
                .filter(|n| n.name != "desk")
                .all(|n| n.same_name.is_none())
        );
        let out = svg(&g, &layout(&g), None);
        assert_eq!(
            out.matches(r#"data-testid="map-node-same-name""#).count(),
            1,
            "{out}"
        );
        assert!(testkit::says(&out, "same name: 3 devices"), "{out}");
        assert!(out.contains("<title>desk (same name: 3 devices)"), "{out}");
        // Without the warning no box says it.
        let g = build(&net(), None, Span::H1);
        assert!(!svg(&g, &layout(&g), None).contains("same name"));
    }

    #[test]
    fn a_cameras_capture_loss_is_coloured_by_its_rate_a_minute() {
        // Owner 18.12.2026 (#292): up to 1 a minute no colour, above 1
        // amber, 3 and more red; the same rate in every range.
        let c = |n: u64| dcontroller_api::VideoCapture {
            lost_5m: n,
            lost_1h: n,
            lost_3h: n,
            lost_6h: n,
            covered_s: [0; 4],
        };
        for (span, ok, warn, bad) in [
            (Span::M5, 5, 6, 15),
            (Span::H1, 60, 61, 180),
            (Span::H6, 360, 361, 1080),
        ] {
            assert_eq!(capture_state(&c(0), span), State::Ok, "{span:?}");
            assert_eq!(capture_state(&c(ok), span), State::Ok, "{span:?} {ok}");
            assert_eq!(
                capture_state(&c(warn), span),
                State::Warn,
                "{span:?} {warn}"
            );
            assert_eq!(
                capture_state(&c(bad - 1), span),
                State::Warn,
                "{span:?} {}",
                bad - 1
            );
            assert_eq!(capture_state(&c(bad), span), State::Bad, "{span:?} {bad}");
        }
        assert_eq!(
            capture_badge(&c(5), Span::M5),
            ("capture 5 lost".to_owned(), State::Ok)
        );
        assert_eq!(
            capture_badge(&c(0), Span::M5),
            ("capture ok".to_owned(), State::Ok)
        );
        // A camera read for one minute only (a fresh box or camera): its
        // rate is over that minute, never the whole range (review 4 of PR
        // #291); less than a minute counts as one.
        let short = |n: u64, covered: u64| dcontroller_api::VideoCapture {
            covered_s: [covered; 4],
            ..c(n)
        };
        assert_eq!(capture_state(&short(10, 60), Span::M5), State::Bad);
        assert_eq!(capture_state(&short(2, 60), Span::M5), State::Warn);
        assert_eq!(capture_state(&short(1, 20), Span::M5), State::Ok);
        assert_eq!(
            capture_state(&short(6, 600), Span::M5),
            State::Ok,
            "its reads' loss over its reads' time: 0.6 a minute (review 9 of PR #291)"
        );
        // Each range by what it read (review 5 of PR #291).
        let windows = dcontroller_api::VideoCapture {
            covered_s: [60, 3600, 10_800, 21_600],
            ..c(10)
        };
        assert_eq!(capture_state(&windows, Span::M5), State::Bad);
        assert_eq!(capture_state(&windows, Span::H1), State::Ok);
    }

    #[test]
    fn a_picture_that_never_arrived_or_came_late_is_red_on_its_line_said_apart() {
        // SNV 19.12.2026 06:03: cam2's line, 193 pictures never arrived in
        // one read and none lost: a 6 s freeze in the program (#259).
        let c = dcontroller_api::VideoConn {
            id: "jxs:strih-snv:JXS cam2 src".into(),
            node: "strih-snv".into(),
            source: "cam2".into(),
            sink: "strih-snv".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(70.0),
            nothing: [193, 193, 193, 193],
            ..Default::default()
        };
        assert_eq!(video_state(&c, Span::M5), State::Bad);
        let late = dcontroller_api::VideoConn {
            nothing: [0; 4],
            late: [13, 13, 13, 13],
            ..c.clone()
        };
        assert_eq!(video_state(&late, Span::H1), State::Bad);
        let mut g = build(&net(), None, Span::M5);
        let v = dcontroller_api::VideoReport {
            nodes: ["cam2", "strih-snv"]
                .map(|n| dcontroller_api::VideoNode {
                    name: n.into(),
                    kind: "obs".into(),
                    ..Default::default()
                })
                .to_vec(),
            connections: vec![c],
            ..Default::default()
        };
        with_video(&mut g, &v, Span::M5);
        let e = g
            .edges
            .iter()
            .find(|e| matches!(&e.sel, Sel::Video { .. }))
            .unwrap();
        assert_eq!(e.state, State::Bad);
        // The label says the kinds it has, the alarm all three.
        assert_eq!(e.lost.as_deref(), Some("193 never arrived"));
        let both = dcontroller_api::VideoConn {
            lost_5m: 30,
            late: [7, 7, 7, 7],
            ..Default::default()
        };
        assert_eq!(
            missing_words(&both, video_missing(&both, Span::M5)),
            "7 late · 30 lost"
        );
    }

    #[test]
    fn a_video_lines_duplicated_frames_are_coloured_by_their_rate_a_minute() {
        // The same fault as a picture lost at the capture, seen at the
        // receiver, so the owner's rule of 18.12.2026 (#292) holds here
        // too: up to 1 a minute no colour. PP's event of 20.12.2026: cam4
        // 3 duplicated in 5 minutes, nothing lost, its line was amber.
        let c = |dup: u64, skip: u64| dcontroller_api::VideoConn {
            latency_ms: Some(70.0),
            duplicated_5m: dup,
            duplicated_1h: dup,
            duplicated_6h: dup,
            skipped_5m: skip,
            skipped_1h: skip,
            skipped_6h: skip,
            ..Default::default()
        };
        for (span, ok, warn) in [(Span::M5, 5, 6), (Span::H1, 60, 61), (Span::H6, 360, 361)] {
            assert_eq!(video_state(&c(0, 0), span), State::Ok, "{span:?}");
            assert_eq!(video_state(&c(ok, 0), span), State::Ok, "{span:?} {ok}");
            assert_eq!(video_state(&c(warn, 0), span), State::Warn, "{span:?}");
            // Duplicated and skipped count together.
            assert_eq!(video_state(&c(ok, 1), span), State::Warn, "{span:?}");
            // Never red: no picture is lost.
            assert_eq!(video_state(&c(100 * warn, 0), span), State::Warn);
        }
        // The panel's tiles ask it with the chart's own range: any length,
        // a range under a minute (or none yet) counted as one.
        for (n, secs, state) in [
            (1, 0, State::Ok),
            (2, 0, State::Warn),
            (1, 59, State::Ok),
            (2, 119, State::Warn),
            (2, 120, State::Ok),
            (u64::MAX, 300, State::Warn),
        ] {
            assert_eq!(unlost_state(n, secs), state, "{n} in {secs} s");
        }
        // A lost frame is red at once, and no latency stays not measured.
        let lost = dcontroller_api::VideoConn {
            lost_5m: 1,
            ..c(3, 0)
        };
        assert_eq!(video_state(&lost, Span::M5), State::Bad);
        let unmeasured = dcontroller_api::VideoConn {
            latency_ms: None,
            ..c(3, 0)
        };
        assert_eq!(video_state(&unmeasured, Span::M5), State::Unknown);
        // The amber line says why (#345).
        let graph_of = |c: &dcontroller_api::VideoConn| {
            let mut g = Graph::default();
            let v = dcontroller_api::VideoReport {
                nodes: ["cam", "strih"]
                    .map(|n| dcontroller_api::VideoNode {
                        name: n.into(),
                        ..Default::default()
                    })
                    .to_vec(),
                connections: vec![dcontroller_api::VideoConn {
                    id: "x".into(),
                    node: "strih".into(),
                    source: "cam".into(),
                    sink: "strih".into(),
                    direction: "in".into(),
                    kind: "ndi".into(),
                    ..c.clone()
                }],
                ..Default::default()
            };
            with_video(&mut g, &v, Span::M5);
            g
        };
        assert_eq!(uneven_words(230, 0), "230 duplicated");
        assert_eq!(uneven_words(230, 4), "230 duplicated · 4 skipped");
        let g = graph_of(&c(230, 4));
        assert_eq!(g.edges[0].state, State::Warn);
        assert_eq!(
            g.edges[0].trouble.as_deref(),
            Some("230 duplicated · 4 skipped")
        );
        assert!(graph_of(&c(3, 0)).edges[0].trouble.is_none());
    }

    #[test]
    fn a_cameras_capture_loss_is_its_boxs_badge_and_a_line_in_the_strip() {
        use dcontroller_api::{VideoCapture, VideoConn, VideoNode, VideoReport};
        let mut g = build(&net(), None, Span::H1);
        let node = |name: &str, kind: &str, capture| VideoNode {
            name: name.into(),
            kind: kind.into(),
            capture,
            ..VideoNode::default()
        };
        let lost = |m5, h1| VideoCapture {
            lost_5m: m5,
            lost_1h: h1,
            lost_3h: h1,
            lost_6h: h1,
            covered_s: [0; 4],
        };
        let conn = |id: &str, source: &str| VideoConn {
            id: id.into(),
            node: "strih".into(),
            source: source.into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(36.0),
            ..VideoConn::default()
        };
        let v = VideoReport {
            nodes: vec![
                node("cam2", "cambox", Some(lost(0, 1200))),
                node("cam3", "cambox", Some(lost(0, 0))),
                node("cam9", "cambox", Some(lost(8, 8))),
                node("strih", "obs", None),
            ],
            connections: vec![conn("a", "cam2"), conn("b", "cam3")],
            ..VideoReport::default()
        };
        with_video(&mut g, &v, Span::H1);
        let badge = |name: &str| {
            g.nodes
                .iter()
                .find(|n| n.name == name)
                .and_then(|n| n.capture.clone())
        };
        assert_eq!(
            badge("cam2"),
            Some(("capture 1 200 lost".to_owned(), State::Bad))
        );
        assert_eq!(badge("cam3"), Some(("capture ok".to_owned(), State::Ok)));
        // An OBS box counts no capture: no badge.
        assert_eq!(badge("strih"), None);
        // A camera nothing shows has no box.
        assert!(g.nodes.iter().all(|n| n.name != "cam9"));
        // By the rate (#292): 20 a minute is red in the hour.
        assert!(testkit::wrong(&g).contains(&(
            "cam2".to_owned(),
            "capture 1 200 lost".to_owned(),
            State::Bad
        )));
        // In 5 minutes cam2 lost nothing: its badge says so.
        let mut g5 = build(&net(), None, Span::M5);
        with_video(&mut g5, &v, Span::M5);
        let b = g5.nodes.iter().find(|n| n.name == "cam2").unwrap();
        assert_eq!(b.capture, Some(("capture ok".to_owned(), State::Ok)));
        // A box that already has its clock's badge (a Dante device of the
        // same name) keeps both, each in its own place.
        let mut gd = build(&net(), None, Span::H1);
        let d = gd
            .nodes
            .iter()
            .position(|n| n.kind == NodeKind::Device)
            .unwrap();
        gd.nodes[d].badge = Some(("leader".to_owned(), true));
        let dev = gd.nodes[d].name.clone();
        let both = VideoReport {
            nodes: vec![node(&dev, "cambox", Some(lost(2, 2)))],
            ..VideoReport::default()
        };
        with_video(&mut gd, &both, Span::H1);
        let n = gd.nodes.iter().find(|n| n.name == dev).unwrap();
        assert!(n.badge.is_some());
        // 2 in the hour: said, no colour (#292).
        assert_eq!(n.capture, Some(("capture 2 lost".to_owned(), State::Ok)));
        let out = svg(&gd, &layout(&gd), None);
        assert!(!out.contains("map-node-capture"), "{out}");
        // A loss that is a trouble is a line of its box (#345).
        let out = svg(&g, &layout(&g), None);
        assert!(testkit::says(&out, "capture 1 200 lost"), "{out}");
    }

    #[test]
    fn video_connections_are_lines_of_their_own_kind_coloured_by_frames_lost() {
        use dcontroller_api::{VideoConn, VideoNode, VideoReport};
        let mut g = build(&net(), None, Span::H1);
        let dante = g
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Device)
            .unwrap()
            .name
            .clone();
        let conn = |id: &str, source: &str, sink: &str| VideoConn {
            id: id.into(),
            node: sink.into(),
            source: source.into(),
            sink: sink.into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(41.0),
            ..VideoConn::default()
        };
        let v = VideoReport {
            nodes: vec![VideoNode {
                name: "cam3".into(),
                kind: "cambox".into(),
                ..VideoNode::default()
            }],
            connections: vec![
                VideoConn {
                    lost_1h: 2,
                    lost_6h: 5,
                    ..conn("a", "cam3", "strih")
                },
                VideoConn {
                    duplicated_1h: 61,
                    ..conn("b", "cam3", &dante.to_lowercase())
                },
                VideoConn {
                    lost_6h: 4,
                    ..conn("c", "cam4", "strih")
                },
            ],
            ..VideoReport::default()
        };
        let before = g.nodes.len();
        with_video(&mut g, &v, Span::H1);
        // cam3, strih and cam4 are new boxes; the Dante device stays one box.
        assert_eq!(g.nodes.len(), before + 3);
        let cam3 = g.nodes.iter().find(|n| n.name == "cam3").unwrap();
        assert_eq!(
            (cam3.kind, cam3.lines[0].as_str()),
            (NodeKind::Video, "video · cambox")
        );
        let e = |id: &str| {
            g.edges
                .iter()
                .find(|e| e.sel == Sel::Video { id: id.into() })
                .unwrap()
        };
        assert_eq!(
            (e("a").state, e("a").label.as_str(), e("a").lost.as_deref()),
            (State::Bad, "41 ms", Some("2 damaged"))
        );
        assert_eq!(e("b").state, State::Warn);
        assert_eq!(g.nodes[e("b").to].kind, NodeKind::Device);
        // Lost hours ago only: green in the hour, red in the 6 h window.
        assert_eq!(e("c").state, State::Ok);
        let mut day = build(&net(), None, Span::H6);
        with_video(&mut day, &v, Span::H6);
        assert_eq!(
            day.edges
                .iter()
                .find(|e| e.sel == Sel::Video { id: "c".into() })
                .unwrap()
                .state,
            State::Bad
        );
        // Its hash names it, and it counts with the rig's connections.
        assert_eq!(
            Sel::from_hash(&e("a").sel.hash()),
            Some(Sel::Video { id: "a".into() })
        );
        assert_eq!(
            Sel::from_hash("#map/video/jxs%3Acam3-%3Estrih"),
            Some(Sel::Video {
                id: "jxs:cam3->strih".into()
            })
        );
        // Both are the rig's problems, in words.
        let wrong = testkit::wrong(&g);
        assert_eq!(
            wrong[0],
            (
                "cam3 → strih".to_owned(),
                "2 damaged".to_owned(),
                State::Bad
            )
        );
        assert_eq!(wrong.iter().filter(|w| w.2 == State::Warn).count(), 1);
        let s = svg(&g, &layout(&g), None);
        // A video line is drawn like every line (#213): no look of its kind.
        assert!(!s.contains(r#" video" data-testid="map-edge""#));
        assert!(s.contains(r#"class="node video"#));
    }

    #[test]
    fn a_jpeg_xs_line_says_what_its_resend_recovered_and_its_damaged_pictures() {
        use dcontroller_api::{VideoConn, VideoReport, VideoResend};
        let r = |recovered, too_late| VideoResend {
            asked_packets: 20,
            asked_slices: 5,
            recovered,
            too_late,
        };
        let on = VideoConn {
            id: "jxs:a".into(),
            node: "stream".into(),
            source: "strih".into(),
            sink: "stream".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(163.0),
            bpp: Some(8.0),
            lost_5m: 14,
            slices: [401, 500, 500, 500],
            resend_hold_ms: Some(70),
            resend: Some([r(1280, 7), r(9000, 8), r(9000, 8), r(9000, 8)]),
            ..VideoConn::default()
        };
        let edge = |c: VideoConn, span| {
            let mut g = Graph::default();
            let v = VideoReport {
                connections: vec![c],
                ..VideoReport::default()
            };
            with_video(&mut g, &v, span);
            g.edges.remove(0)
        };
        let e = edge(on.clone(), Span::M5);
        assert_eq!(e.shown(true), "163 ms · 8 bpp · \u{21bb} 1 280");
        // At rest its label is its latency alone (#345).
        assert_eq!(e.shown(false), "163 ms");
        assert_eq!(e.lost.as_deref(), Some("14 damaged"));
        assert_eq!(e.state, State::Bad);
        assert!(
            e.title.contains(
                "resend: asked 20 packets and 5 slices, recovered 1 280 packets, too late 7 slices"
            ),
            "{}",
            e.title
        );
        assert!(e.title.contains("401 slices lost"), "{}", e.title);
        // It follows the Map's window.
        let hour = edge(on.clone(), Span::H1);
        assert_eq!(hour.shown(true), "163 ms · 8 bpp · \u{21bb} 9 000");
        // Slices alone are no damaged picture.
        assert_eq!((hour.lost, hour.state), (None, State::Ok));
        // No window of its node's: no mark, as no bpp.
        let stale = edge(
            VideoConn {
                quality_problems: vec!["no window line yet".into()],
                ..on.clone()
            },
            Span::M5,
        );
        assert_eq!(stale.shown(true), "163 ms");
        // No reserve: no mark. Not published: neither mark nor words.
        let off = edge(
            VideoConn {
                resend_hold_ms: Some(0),
                ..on.clone()
            },
            Span::M5,
        );
        assert_eq!(off.shown(true), "163 ms · 8 bpp");
        let old = edge(
            VideoConn {
                resend_hold_ms: None,
                resend: None,
                ..on
            },
            Span::M5,
        );
        assert_eq!(old.shown(true), "163 ms · 8 bpp");
        assert!(!old.title.contains("resend"), "{}", old.title);
    }

    #[test]
    fn a_jpeg_xs_line_takes_its_quality_the_worse_state_its_bpp_and_its_node_line() {
        use dcontroller_api::{VideoConn, VideoReport};
        // camera-box issue 1589's fields (#245), as its
        // bundle_state_video.py writes them on strih-snv.
        let conn = |id: &str, source: &str, health: Option<&str>, problems: &[&str]| VideoConn {
            id: id.into(),
            node: "strih".into(),
            source: source.into(),
            sink: "strih".into(),
            sink_input: format!("JXS {source} src"),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(36.0),
            bpp: Some(4.0),
            fps: Some(30.0),
            quality_detail: health.map(|_| "4 bpp (cap 4) · 30.0 fps · lost 0/5 s".to_owned()),
            quality_health: health.map(str::to_owned),
            quality_problems: problems.iter().map(|p| (*p).to_owned()).collect(),
            ..VideoConn::default()
        };
        let lost = |c: VideoConn| VideoConn { lost_5m: 3, ..c };
        let dup = |c: VideoConn| VideoConn {
            duplicated_5m: 6,
            ..c
        };
        let span = Span::M5;
        let st = |c: &VideoConn| video_line_state(c, span);
        // The worse of the frames and the quality; the quality's words
        // (said as now: a 5 s reading) only when it is what makes the state.
        assert_eq!(st(&conn("a", "c", Some("ok"), &[])), (State::Ok, None));
        assert_eq!(
            st(&lost(conn("a", "c", Some("ok"), &[]))),
            (State::Bad, None)
        );
        assert_eq!(
            st(&conn("a", "c", Some("warn"), &["25.0 fps, below 27"])),
            (
                State::Warn,
                Some("quality now: 25.0 fps, below 27".to_owned())
            )
        );
        assert_eq!(
            st(&lost(conn("a", "c", Some("warn"), &["25.0 fps, below 27"]))),
            (State::Bad, None)
        );
        // Frames lost and a bad quality: the frames' words (a `>=` would
        // give the quality's).
        assert_eq!(
            st(&lost(conn(
                "a",
                "c",
                Some("bad"),
                &["no frames in the last 5 s window"]
            ))),
            (State::Bad, None)
        );
        assert_eq!(
            st(&dup(conn(
                "a",
                "c",
                Some("bad"),
                &["no window line for 31 s"]
            ))),
            (
                State::Bad,
                Some("quality now: no window line for 31 s".to_owned())
            )
        );
        assert_eq!(
            st(&dup(conn("a", "c", Some("warn"), &[]))),
            (State::Warn, None)
        );
        assert_eq!(
            st(&conn("a", "c", Some("bad"), &[])),
            (State::Bad, Some("quality now: bad".to_owned()))
        );
        // No quality (another link, an older node, a word it does not
        // know): the frames alone, as before.
        assert_eq!(st(&dup(conn("a", "c", None, &[]))), (State::Warn, None));
        assert_eq!(st(&conn("a", "c", Some("later"), &[])), (State::Ok, None));
        // A node that judges an unmeasured line ok: camera-box measured its
        // window, so green.
        let unmeasured = VideoConn {
            latency_ms: None,
            ..conn("a", "c", Some("ok"), &[])
        };
        assert_eq!(st(&unmeasured), (State::Ok, None));

        // Its bpp: a finite number above 0, none while its window is stale.
        let bpp = |b: Option<f64>, problems: &[&str]| {
            bpp_text(&VideoConn {
                bpp: b,
                ..conn("a", "c", Some("ok"), problems)
            })
        };
        assert_eq!(bpp(Some(4.0), &[]), "4 bpp");
        assert_eq!(bpp(Some(3.25), &[]), "3.25 bpp");
        for b in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert_eq!(bpp(b, &[]), "", "{b:?}");
        }
        for stale in [
            "no window line for 31 s",
            "no window line yet",
            "not read for 45 s",
        ] {
            assert_eq!(bpp(Some(4.0), &[stale]), "", "{stale}");
        }
        assert_eq!(
            bpp(Some(4.0), &["no frames in the last 5 s window"]),
            "4 bpp"
        );
        // Its trouble in a few words.
        let short = |problems: &[&str]| {
            quality_short(&VideoConn {
                fps: Some(25.0),
                ..conn("a", "c", Some("warn"), problems)
            })
        };
        assert_eq!(
            short(&["25.0 fps, below 27", "3 slices lost in the last 5 s window"]),
            "25 fps"
        );
        assert_eq!(
            short(&["3 slices lost in the last 5 s window"]),
            "3 slices lost"
        );
        assert_eq!(short(&["no frames in the last 5 s window"]), "no frames");
        assert_eq!(
            short(&["no window line for 31 s"]),
            "no window line for 31 s"
        );
        assert_eq!(short(&[]), "quality warn");

        let no_window = VideoConn {
            bpp: None,
            fps: None,
            latency_ms: None,
            quality_detail: Some("no window yet (cap 4)".into()),
            ..conn("nowin", "cam6", Some("bad"), &["no window line yet"])
        };
        let v = VideoReport {
            connections: vec![
                conn("ok", "cam1", Some("ok"), &[]),
                VideoConn {
                    bpp: Some(4.5),
                    fps: Some(25.0),
                    ..conn("warn", "cam2", Some("warn"), &["25.0 fps, below 27"])
                },
                lost(conn(
                    "lost",
                    "cam3",
                    Some("warn"),
                    &["3 slices lost in the last 5 s window"],
                )),
                VideoConn {
                    bpp: None,
                    ..conn("old", "cam4", None, &[])
                },
                VideoConn {
                    latency_ms: None,
                    ..conn(
                        "nolat",
                        "cam5",
                        Some("bad"),
                        &["no frames in the last 5 s window"],
                    )
                },
                no_window,
                VideoConn {
                    bpp: Some(0.0),
                    ..conn("zero", "cam7", Some("ok"), &[])
                },
            ],
            ..VideoReport::default()
        };
        let mut g = Graph::default();
        with_video(&mut g, &v, span);
        let e = |id: &str| {
            g.edges
                .iter()
                .find(|e| e.sel == Sel::Video { id: id.into() })
                .unwrap()
        };
        // The label (latency only, for the Links table), the bpp the Map's
        // label adds, what is wrong: frames lost, else the quality's
        // trouble while it makes the state.
        let look = |id: &str| {
            let e = e(id);
            (e.state, e.label.as_str(), e.more.as_str(), e.wrong())
        };
        assert_eq!(look("ok"), (State::Ok, "36 ms", "4 bpp", None));
        assert_eq!(
            look("warn"),
            (State::Warn, "36 ms", "4.5 bpp", Some("25 fps"))
        );
        assert_eq!(
            look("lost"),
            (State::Bad, "36 ms", "4 bpp", Some("3 damaged"))
        );
        assert_eq!(look("old"), (State::Ok, "36 ms", "", None));
        assert_eq!(look("nolat"), (State::Bad, "", "4 bpp", Some("no frames")));
        assert_eq!(
            look("nowin"),
            (State::Bad, "", "", Some("no window line yet"))
        );
        assert_eq!(look("zero"), (State::Ok, "36 ms", "", None));
        assert_eq!(
            (e("lost").lost.as_deref(), e("lost").trouble.as_deref()),
            (Some("3 damaged"), None)
        );
        assert_eq!(e("warn").shown(true), "36 ms · 4.5 bpp");
        assert_eq!(e("nolat").shown(false), "4 bpp");
        assert!(e("nowin").has_text() && e("nowin").shown(true).is_empty());
        assert_eq!(
            e("warn").words.as_deref(),
            Some("quality now: 25.0 fps, below 27")
        );
        // Its hover carries the node's own line and its problems.
        assert!(
            e("warn").title.ends_with(
                "in the last 5 minutes · 4 bpp (cap 4) · 30.0 fps · lost 0/5 s · 25.0 fps, below 27"
            ),
            "{}",
            e("warn").title
        );
        assert!(e("old").title.ends_with("in the last 5 minutes"));
        assert!(e("nolat").title.contains("latency not measured"));
        assert!(
            e("nowin")
                .title
                .ends_with(" · no window yet (cap 4) · no window line yet")
        );
        // The rig's problems: one line lost frames, three have their state
        // from their quality, in its words, the worst first.
        let wrong = testkit::wrong(&g);
        let line = |name: &str| {
            wrong
                .iter()
                .find(|w| w.0 == name)
                .map(|w| (w.1.as_str(), w.2))
        };
        assert_eq!(line("cam3 → strih"), Some(("3 damaged", State::Bad)));
        assert_eq!(
            line("cam5 → strih"),
            Some(("quality now: no frames in the last 5 s window", State::Bad))
        );
        assert_eq!(
            line("cam2 → strih"),
            Some(("quality now: 25.0 fps, below 27", State::Warn))
        );
        assert_eq!(wrong.last().map(|w| w.0.as_str()), Some("cam2 → strih"));
        // The drawing's labels, their receiver pointed at: the latency, the
        // quality's trouble in its state's colour, frames lost in red.
        let show = Show {
            hover: Some("strih".into()),
            ..Show::default()
        };
        let s = svg_with(&g, &layout(&g), None, &show);
        assert!(
            s.contains(r#">36 ms<tspan class="trouble warn"> · 25 fps</tspan><"#),
            "{s}"
        );
        assert!(
            s.contains(r#">36 ms<tspan class="lost"> · 3 damaged</tspan><"#),
            "{s}"
        );
        assert!(
            s.contains(r#"><tspan class="trouble bad">no window line yet</tspan><"#),
            "{s}"
        );
    }

    #[test]
    fn a_video_nodes_outputs_quality_is_its_boxs_badge_and_its_own_state() {
        use dcontroller_api::{VideoConn, VideoNode, VideoReport};
        // The strih's program output as camera-box writes it (#245): an
        // `out` record, `sink` the node itself, no `source`.
        let out = |id: &str, health: &str, problems: &[&str]| VideoConn {
            id: format!("jxs:strih:{id}"),
            node: "strih".into(),
            sink: "strih".into(),
            sink_input: id.into(),
            kind: "jxs".into(),
            direction: "out".into(),
            bpp: Some(8.0),
            fps: Some(25.0),
            quality_detail: Some(
                "8 bpp (auto) · 25.0 fps · encode 28.2/33.4 ms · dropped 0/5 s".into(),
            ),
            quality_health: Some(health.into()),
            quality_problems: problems.iter().map(|p| (*p).to_owned()).collect(),
            ..VideoConn::default()
        };
        let input = VideoConn {
            id: "jxs:strih:JXS cam1 src".into(),
            node: "strih".into(),
            source: "cam1".into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            latency_ms: Some(36.0),
            ..VideoConn::default()
        };
        let with = |outs: Vec<VideoConn>| {
            let mut connections = vec![input.clone()];
            connections.extend(outs);
            let v = VideoReport {
                nodes: vec![VideoNode {
                    name: "strih".into(),
                    kind: "obs".into(),
                    ..VideoNode::default()
                }],
                connections,
                ..VideoReport::default()
            };
            let mut g = Graph::default();
            with_video(&mut g, &v, Span::M5);
            // An output draws no line and no box of its own.
            assert_eq!(g.edges.len(), 1);
            assert_eq!(g.nodes.len(), 2);
            let i = video_node_of(&g, "strih").unwrap();
            (
                g.nodes[i].out.clone(),
                node_state(&g, i),
                outs_of(&v, "strih").len(),
                g,
            )
        };
        let (badge, state, n, g) = with(vec![out("camera-box JPEG XS program", "ok", &[])]);
        assert_eq!(badge, Some(("out 8 bpp".to_owned(), State::Ok)));
        assert_eq!(state, (State::Ok, "ok".to_owned()));
        assert_eq!(n, 1);
        let s = svg(&g, &layout(&g), None);
        // Fine: its panel's figure, no word on its box (#345).
        assert!(!s.contains("out 8 bpp"), "{s}");
        // The worst output: its trouble in a few words, the box warn.
        let (badge, state, n, g) = with(vec![
            out("camera-box JPEG XS program", "ok", &[]),
            out("program 2", "warn", &["25.0 fps, below 27"]),
        ]);
        assert_eq!(badge, Some(("out 25 fps".to_owned(), State::Warn)));
        assert_eq!(state, (State::Warn, "out 25 fps".to_owned()));
        assert_eq!(n, 2);
        let s = svg(&g, &layout(&g), None);
        assert!(
            s.contains(r#"class="sub warn" data-testid="map-node-out""#),
            "{s}"
        );
        assert!(testkit::says(&s, "out 25 fps"), "{s}");
        assert!(s.contains(r#"class="node video warn"#), "{s}");
        // A silent node's output: bad, its bpp no longer said.
        let (badge, state, _, _) = with(vec![out(
            "camera-box JPEG XS program",
            "bad",
            &["not read for 45 s"],
        )]);
        assert_eq!(
            badge,
            Some(("out not read for 45 s".to_owned(), State::Bad))
        );
        assert_eq!(state.0, State::Bad);
        // An output that carries no quality (a cambox's, bpp alone): none.
        let bare = VideoConn {
            quality_health: None,
            quality_detail: None,
            ..out("x", "ok", &[])
        };
        let (badge, state, n, _) = with(vec![bare.clone()]);
        assert_eq!((badge, state.0, n), (None, State::Ok, 0));

        // Its name: its input's, else its id, else "Encoder".
        let named = |input: &str, id: &str| {
            encoder_name(&VideoConn {
                sink_input: input.into(),
                id: id.into(),
                ..VideoConn::default()
            })
        };
        assert_eq!(
            named("camera-box JPEG XS program", "jxs:strih:x"),
            "camera-box JPEG XS program"
        );
        assert_eq!(named("", "jxs:strih:program"), "jxs:strih:program");
        assert_eq!(named(" ", ""), "Encoder");
    }

    #[test]

    fn a_devices_box_carries_its_own_dsync_clock() {
        use dcontroller_api::{ClockNode, Clocks, Follower};
        let mut g = build(&net(), None, Span::H1);
        let name = g
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Device)
            .unwrap()
            .name
            .clone();
        let locked = ClockNode {
            device: name.to_uppercase(),
            ready: true,
            source: "follower".into(),
            follower: Some(Follower {
                locked: true,
                settled: true,
                ..Follower::default()
            }),
            ..ClockNode::default()
        };
        with_dsync(
            &mut g,
            &Clocks {
                nodes: vec![locked.clone()],
                ..Clocks::default()
            },
        );
        let n = g.nodes.iter().find(|n| n.name == name).unwrap();
        assert_eq!(n.dsync, Some(("dsync locked".to_owned(), State::Ok)));
        assert!(
            g.nodes
                .iter()
                .filter(|n| n.name != name)
                .all(|n| n.dsync.is_none())
        );
        let s = svg(&g, &layout(&g), None);
        // Fine: no word on its box (#345).
        assert!(!s.contains("dsync locked"), "{s}");
        let lost = ClockNode {
            ready: false,
            ..locked
        };
        with_dsync(
            &mut g,
            &Clocks {
                nodes: vec![lost],
                ..Clocks::default()
            },
        );
        let n = g.nodes.iter().find(|n| n.name == name).unwrap();
        assert_eq!(n.dsync, Some(("dsync no time".to_owned(), State::Bad)));
    }

    /// A device's dsync clock follower, ready, locked to PTP.
    fn follower(device: &str, settled: bool, holdover: bool) -> dcontroller_api::ClockNode {
        dcontroller_api::ClockNode {
            device: device.into(),
            ready: true,
            source: "follower".into(),
            follower: Some(dcontroller_api::Follower {
                locked: true,
                settled,
                holdover,
                ..dcontroller_api::Follower::default()
            }),
            ..dcontroller_api::ClockNode::default()
        }
    }

    #[test]
    fn a_locked_clock_still_settling_is_fine_and_one_without_ptp_is_amber() {
        // SNV 17.12.2026 15:59 (#277): mbc and the FOH PC had just started,
        // their clocks locked and settling, and the Map turned them red and
        // green in turn.
        let d = Devices {
            devices: vec![testkit::dev("mbc", 2, &[]), testkit::dev("band", 2, &[])],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::default());
        with_dsync(
            &mut g,
            &dcontroller_api::Clocks {
                nodes: vec![follower("mbc", false, false), follower("band", true, true)],
                ..dcontroller_api::Clocks::default()
            },
        );
        let state = |n: &str| node_state(&g, node_of(&g, n).unwrap()).0;
        assert_eq!(state("mbc"), State::Ok);
        // On its own, no PTP heard: it plays on, amber, never red.
        assert_eq!(state("band"), State::Warn);
    }

    #[test]
    fn a_clock_on_the_pcs_service_never_says_no_ptp() {
        // #277 review: its service's trouble is not "no PTP heard".
        let d = Devices {
            devices: vec![
                testkit::dev("stopped", 2, &[]),
                testkit::dev("loose", 2, &[]),
            ],
            ..Devices::default()
        };
        let node = |device: &str, poll: &str| dcontroller_api::ClockNode {
            device: device.into(),
            ready: true,
            source: "service".into(),
            service: Some(dcontroller_api::ServicePoll {
                poll: poll.into(),
                locked: false,
                ..dcontroller_api::ServicePoll::default()
            }),
            ..dcontroller_api::ClockNode::default()
        };
        // After an anchor dstack calls each of them a holdover: the same
        // words once it lasts.
        for (poll, word, state) in [
            ("no reply", "dsync not answering", "bad"),
            ("not locked", "dsync not locked", "warn"),
            ("step near", "dsync not ready", "warn"),
        ] {
            let mut n = node("pc", poll);
            n.service.as_mut().unwrap().holdover = true;
            n.service.as_mut().unwrap().locked = poll != "not locked";
            n.unwell_ms = Some(60_000);
            assert_eq!((n.word(), n.health().0), (word, state), "{poll}");
        }
        let mut g = build(&d, None, Span::default());
        with_dsync(
            &mut g,
            &dcontroller_api::Clocks {
                nodes: vec![node("stopped", "no reply"), node("loose", "usable")],
                ..dcontroller_api::Clocks::default()
            },
        );
        let said = |n: &str| node_state(&g, node_of(&g, n).unwrap());
        assert_eq!(
            said("stopped"),
            (State::Bad, "dsync not answering".to_owned())
        );
        assert_eq!(said("loose"), (State::Bad, "dsync not locked".to_owned()));
    }

    #[test]
    fn a_device_on_its_rig_pin_is_fine_whatever_dstack_released_since() {
        // SNV 17.12.2026 (#277): OBS runs the dstack its rig pin names
        // (0.6.298) while dstack's latest release was 0.6.305.
        let d: Devices = serde_json::from_value(serde_json::json!({
            "enabled": true, "interface": null, "error": null,
            "dstack_latest": {"version": "0.6.305", "from": "release"},
            "devices": [
                {"name": "on-pin", "address": "10.0.0.1:4440", "dstack": "0.6.298", "dstack_pin": "0.6.298"},
                {"name": "no-pin", "address": "10.0.0.2:4440", "dstack": "0.6.301"},
            ],
        }))
        .unwrap();
        let g = build(&d, None, Span::default());
        for n in ["on-pin", "no-pin"] {
            assert_eq!(node_state(&g, node_of(&g, n).unwrap()).0, State::Ok, "{n}");
        }
    }

    #[test]
    fn an_old_pages_link_lands_on_the_map() {
        assert_eq!(moved("#overview").as_deref(), Some("#map"));
        assert_eq!(moved("#devices").as_deref(), Some("#map/devices"));
        assert_eq!(moved("#devices/").as_deref(), Some("#map/devices"));
        assert_eq!(
            moved("#devices/DESK%20A").as_deref(),
            Some("#map/device/DESK%20A")
        );
        assert_eq!(moved("#latency/amp").as_deref(), Some("#map/device/amp"));
        assert_eq!(moved("#devices/%zz").as_deref(), Some("#map/devices"));
        for kept in ["#map", "#routing", "#map/device/a", "", "#changes/a"] {
            assert_eq!(moved(kept), None, "{kept}");
        }
        assert_eq!(tab_of("#map/devices"), Some("devices"));
        assert_eq!(tab_of("#map/links"), Some("links"));
        assert_eq!(tab_of("#map/schema"), Some("schema"));
        // The bare Map is the drawing (#221); a choice keeps what shows.
        assert_eq!(tab_of("#map"), Some("schema"));
        assert_eq!(tab_of("#map/device/a"), None);
        // A tab's hash chooses nothing.
        assert_eq!(Sel::from_hash("#map/devices"), None);
    }

    use super::testkit::{dev, sum};
    use super::*;
    use dcontroller_api::{BridgePoint, BridgeSummary, Clock, Source};

    #[test]
    fn a_line_with_resend_on_shows_its_recovered_and_its_missing_as_trouble() {
        use dcontroller_api::resend::ResendLine;
        let d = Devices {
            devices: vec![dev("mbc", 2, &[]), dev("obs", 0, &[Some("mbc")])],
            ..Devices::default()
        };
        let line = |on: bool, missing: u64| ResendLine {
            from: "MBC".into(),
            to: "obs".into(),
            on,
            state: "granted".into(),
            recovered: [10, 1280, 1300, 1300],
            missing: [0, missing, missing, missing],
            ..ResendLine::default()
        };
        let links = |l: Option<ResendLine>| Links {
            links: vec![sum("mbc", "obs", 13_000, 3100, 0, 0)],
            resend: l.into_iter().collect(),
            ..Links::default()
        };
        // Off by default: the line as before.
        let g = build(&d, Some(&links(None)), Span::H1);
        let e = &g.edges[0];
        assert_eq!(
            (e.label.as_str(), e.state, e.words.as_ref()),
            ("13 ms", State::Ok, None)
        );
        // On: the recovered in the window next to the latency, the words.
        let g = build(&d, Some(&links(Some(line(true, 0)))), Span::H1);
        let e = &g.edges[0];
        assert_eq!(e.label, "13 ms · \u{21bb} 1 280");
        assert_eq!((e.state, e.lost.as_deref()), (State::Ok, None));
        assert_eq!(e.words.as_deref(), Some("no late packets · resend on"));
        assert!(
            e.title
                .ends_with(" · resend on · recovered 1 280, still missing 0 in the last hour"),
            "{}",
            e.title
        );
        assert!(!e.title.contains(" of "));
        // Still missing: trouble, said on the line and in the words.
        let g = build(&d, Some(&links(Some(line(true, 4)))), Span::H1);
        let e = &g.edges[0];
        assert_eq!(
            (e.state, e.lost.as_deref()),
            (State::Bad, Some("4 missing"))
        );
        assert_eq!(
            e.words.as_deref(),
            Some("no late packets · 4 still missing in the last hour · resend on")
        );
        // Off with counts from before: no ↻, the counts still said.
        let g = build(&d, Some(&links(Some(line(false, 4)))), Span::H1);
        let e = &g.edges[0];
        assert_eq!((e.label.as_str(), e.state), ("13 ms", State::Bad));
    }

    #[test]
    fn a_link_with_a_channel_no_live_flow_carries_is_red_and_named() {
        // #163: the receiver says connected, the flow to it has the slot empty.
        let mut d = net();
        let amp = d.devices.iter_mut().find(|x| x.name == "amp").unwrap();
        amp.carriage = vec![dcontroller_api::Carriage {
            rx_channel: 2,
            rx_label: "02".into(),
            source: Source {
                channel: "01".into(),
                device: "desk".into(),
            },
            tx_channel: Some(1),
            flow: Some("slot 1 unicast -,2 -> 10.0.0.5:4321".into()),
            state: "empty-slot".into(),
            flagged: true,
            note: None,
        }];
        let g = build(&d, None, Span::H1);
        let e = edge(&g, "desk", "amp");
        assert_eq!(e.state, State::Bad);
        assert_eq!(e.lost.as_deref(), Some("1 not carried"));
        assert!(
            e.title
                .contains("2 · 02 ← desk 1 · 01: not carried, an empty slot in slot 1 unicast -,2"),
            "{}",
            e.title
        );
        assert_eq!(e.uncarried, 1);
        // Another link of the same receiver stays as it was.
        assert_eq!(edge(&g, "player", "desk").uncarried, 0);
        assert_eq!(
            testkit::wrong(&g),
            [(
                "desk → amp".to_owned(),
                "1 not carried".to_owned(),
                State::Bad
            )]
        );
        // Not yet confirmed: nothing.
        let amp = d.devices.iter_mut().find(|x| x.name == "amp").unwrap();
        amp.carriage[0].flagged = false;
        let g = build(&d, None, Span::H1);
        assert_eq!(edge(&g, "desk", "amp").state, State::Unknown);
    }

    fn net() -> Devices {
        Devices {
            devices: vec![
                dev("amp", 0, &[Some("desk"), Some("desk")]),
                dev("bridge", 2, &[Some("player"), Some("PLAYER")]),
                dev("desk", 4, &[Some("player"), Some("stage"), None]),
                dev("idle", 2, &[None]),
                dev("player", 2, &[]),
                dev("stage", 4, &[Some("desk"), Some("gone")]),
                dev("stream", 0, &[Some("bridge")]),
            ],
            ..Devices::default()
        }
    }

    fn links() -> Links {
        Links {
            now: 0,
            links: vec![
                sum("Player", "bridge", 8360, 13_280, 67_004, 131_870),
                sum("player", "desk", 1000, 410, 0, 0),
                sum("desk", "amp", 1000, 950, 0, 0),
                sum("bridge", "stream", 13_040, 4100, 0, 2),
            ],
            bridges: vec![BridgeSummary {
                device: "BRIDGE".into(),
                last: BridgePoint {
                    card_asio_to_dante_us: Some(7300),
                    card_dante_to_asio_us: Some(7500),
                    driver: Some("SoundGrid".into()),
                    ..BridgePoint::default()
                },
                to_asio_underruns_1h: 2,
                from_asio_underruns_1h: 0,
                to_asio_underruns_5m: 0,
                from_asio_underruns_5m: 0,
                to_asio_underruns_3h: 3,
                from_asio_underruns_3h: 0,
                to_asio_underruns_6h: 5,
                from_asio_underruns_6h: 1,
            }],
            ..Links::default()
        }
    }

    #[test]
    fn a_bridges_underruns_and_its_lines_follow_the_window() {
        let b = &links().bridges[0];
        assert_eq!(Span::M5.underruns(b), (0, 0));
        assert_eq!(Span::H1.underruns(b), (2, 0));
        assert_eq!(Span::H3.underruns(b), (3, 0));
        assert_eq!(Span::H6.underruns(b), (5, 1));
        let g = build(&net(), Some(&links()), Span::H6);
        let into = g
            .edges
            .iter()
            .find(|e| {
                matches!(
                    e.sel,
                    Sel::Bridge {
                        to_dante: false,
                        ..
                    }
                )
            })
            .unwrap();
        assert_eq!(into.lost.as_deref(), Some("5 underruns"));
        assert!(
            into.title.ends_with("underruns 5 in the last 6 hours"),
            "{}",
            into.title
        );
        let g = build(&net(), Some(&links()), Span::H3);
        let into = g
            .edges
            .iter()
            .find(|e| {
                matches!(
                    e.sel,
                    Sel::Bridge {
                        to_dante: false,
                        ..
                    }
                )
            })
            .unwrap();
        assert_eq!(into.lost.as_deref(), Some("3 underruns"));
    }

    #[test]
    fn a_lines_hover_and_late_seconds_follow_the_window() {
        let mut l = sum("player", "desk", 1000, 410, 4, 9);
        (l.late_s_5m, l.late_s_1h, l.late_s_3h, l.late_s_6h) = (1, 2, 3, 7);
        l.late_5m = 1;
        l.late_3h = 6;
        (l.peak_5m_us, l.latency_5m_us) = (200, 1000);
        (l.peak_3h_us, l.latency_3h_us) = (600, 1000);
        (l.peak_6h_us, l.latency_6h_us) = (1800, 2000);
        // Each window its own figures: a row and a hover never mix two.
        let got: Vec<(u32, u32, u64, u64)> = Span::ALL
            .iter()
            .map(|s| {
                let f = s.figures(&l);
                (f.peak_us, f.latency_us, f.late_s, f.late)
            })
            .collect();
        assert_eq!(
            got,
            [
                (200, 1000, 1, 1),
                (410, 1000, 2, 4),
                (600, 1000, 3, 6),
                (1800, 2000, 7, 9)
            ]
        );
        let links = Links {
            links: vec![l],
            ..Links::default()
        };
        let g = build(&net(), Some(&links), Span::H6);
        let e = edge(&g, "player", "desk");
        assert!(
            e.title.ends_with("late packets 9 in the last 6 hours"),
            "{}",
            e.title
        );
        let g = build(&net(), Some(&links), Span::H1);
        let e = edge(&g, "player", "desk");
        assert!(
            e.title.ends_with("late packets 4 in the last hour"),
            "{}",
            e.title
        );
    }

    fn edge<'a>(g: &'a Graph, from: &str, to: &str) -> &'a Edge {
        g.edges
            .iter()
            .find(|e| g.nodes[e.from].name == from && g.nodes[e.to].name == to)
            .unwrap_or_else(|| panic!("no edge {from} → {to}"))
    }

    #[test]
    fn a_choice_and_its_hash_name_each_other() {
        let l = Sel::Link {
            from: "desk a/b".into(),
            to: "amp-1".into(),
        };
        assert_eq!(l.hash(), "#map/link/desk%20a%2Fb/amp-1");
        assert_eq!(Sel::from_hash(&l.hash()), Some(l.clone()));
        let b = Sel::Bridge {
            device: "dsg".into(),
            to_dante: false,
        };
        assert_eq!(b.hash(), "#map/bridge/dsg/to-asio");
        assert_eq!(Sel::from_hash(&b.hash()), Some(b.clone()));
        assert_eq!(l.device(), Some("amp-1"));
        assert_eq!(b.device(), Some("dsg"));
        let d = Sel::Device {
            name: "stage rack".into(),
        };
        assert_eq!(d.hash(), "#map/device/stage%20rack");
        assert_eq!(Sel::from_hash(&d.hash()), Some(d.clone()));
        assert_eq!(d.device(), Some("stage rack"));
        assert!(d.same(&Sel::Device {
            name: "STAGE RACK".into()
        }));
        assert!(!d.same(&l));
        assert_eq!(Sel::from_hash("#map/device/a/b"), None);
        for bad in [
            "#map",
            "#map/link/a",
            "#map/bridge/a/up",
            "#map/link/a/b/c",
            "#map/link/%zz/b",
            "#devices/a",
        ] {
            assert_eq!(Sel::from_hash(bad), None, "{bad}");
        }
        assert!(l.same(&Sel::Link {
            from: "DESK A/B".into(),
            to: "Amp-1".into()
        }));
        assert!(!l.same(&b));
        assert_eq!(decode(&encode("zvuk ô→")).as_deref(), Some("zvuk ô→"));
    }

    #[test]
    fn a_switched_off_device_keeps_its_box_and_its_last_lines() {
        // #122: the PCs of a site were switched off and their boxes went
        // from the map. A receiver nothing subscribes to left no trace.
        let mut d = net();
        let mut off = dev("obs-pc", 0, &[Some("player"), Some("player")]);
        off.manufacturer = Some("OBS".into());
        d.absent = vec![dcontroller_api::Absent {
            device: off,
            last_seen: 1000,
            ago_s: 2 * 3600 + 60,
            elsewhere: None,
        }];
        let g = build(&d, Some(&links()), Span::H1);
        let i = node_of(&g, "obs-pc").expect("its box stays");
        assert_eq!(g.nodes[i].kind, NodeKind::Missing);
        assert_eq!(
            g.nodes[i].lines,
            [
                "not on the network".to_owned(),
                "last seen 2 h ago".to_owned()
            ]
        );
        // Its last subscriptions, one line per source, not measured.
        let e = edge(&g, "player", "obs-pc");
        assert_eq!(e.state, State::Unknown);
        assert!(e.title.contains("2 channels"));
        // Heard on another network instead (#188, 6.12: the choir's AVIO
        // played from the LAN while the Map said it was gone).
        d.absent[0].elsewhere = Some(dcontroller_api::Elsewhere {
            address: "10.77.9.167".into(),
            interface: "enp2s0".into(),
        });
        let g = build(&d, Some(&links()), Span::H1);
        let i = node_of(&g, "obs-pc").unwrap();
        assert_eq!(
            g.nodes[i].lines,
            [
                "on another network".to_owned(),
                "heard at 10.77.9.167".to_owned()
            ]
        );
        d.absent[0].elsewhere = None;
        // A source it subscribed to that is gone too is one box, not two.
        d.absent[0].device = dev("obs-pc", 0, &[Some("gone")]);
        let g = build(&d, None, Span::H1);
        assert_eq!(g.nodes.iter().filter(|n| n.name == "gone").count(), 1);
        // A name only a switched-off receiver still asks for is no device of
        // the rig: no box and no line (owner, 25.12.2026: "neviem co tam robi
        // toto foh-abl-yamaha-accelerator", a card renamed while the
        // listening PC in another room was off).
        d.absent[0].device = dev("obs-pc", 0, &[Some("old-card"), Some("player")]);
        let g = build(&d, None, Span::H1);
        assert!(node_of(&g, "old-card").is_none());
        let pc = node_of(&g, "obs-pc").unwrap();
        assert_eq!(g.edges.iter().filter(|e| e.to == pc).count(), 1);
        // The same for a receiver that is on at the other venue (#188).
        d.absent[0].elsewhere = Some(dcontroller_api::Elsewhere {
            address: "10.77.9.20".into(),
            interface: "enp2s0".into(),
        });
        let g = build(&d, None, Span::H1);
        assert!(node_of(&g, "obs-pc").is_some_and(|i| g.nodes[i].elsewhere));
        assert!(node_of(&g, "old-card").is_none());
        d.absent[0].elsewhere = None;
        // A receiver that is on and asks for it waits for a sound: it stays.
        d.devices.push(dev("listener", 0, &[Some("old-card")]));
        let g = build(&d, None, Span::H1);
        assert!(node_of(&g, "old-card").is_some());
        let pc = node_of(&g, "obs-pc").unwrap();
        assert_eq!(g.edges.iter().filter(|e| e.to == pc).count(), 2);
        d.devices.pop();
        // An absent device that is listed again is the listed one.
        d.absent[0].device.name = "player".into();
        let g = build(&d, None, Span::H1);
        let p = node_of(&g, "player").unwrap();
        assert_eq!(g.nodes[p].kind, NodeKind::Device);
        assert_eq!(g.nodes.iter().filter(|n| n.name == "player").count(), 1);
        assert_eq!(ago_text(59), "just now");
        assert_eq!(ago_text(5 * 60), "5 min ago");
        assert_eq!(ago_text(3 * 86_400), "3 days ago");
        for s in [0, 59, 60, 3599, 3600, 7260, 86_399, 86_400, 200_000] {
            assert_eq!(ago_text(ago_step(s)), ago_text(s), "{s}");
        }
    }

    #[test]
    fn the_graph_has_a_line_per_subscribed_pair_with_its_figures() {
        let l = links();
        let g = build(&net(), Some(&l), Span::H1);
        // 7 devices, the source that is gone, the bridge's ASIO side.
        assert_eq!(g.nodes.len(), 9);
        assert_eq!(g.nodes[7].name, "gone");
        assert_eq!(g.nodes[7].kind, NodeKind::Missing);
        assert_eq!(g.nodes[8].name, "SoundGrid");
        assert_eq!(g.nodes[8].of, Some(1));
        // Two channels from one source are one line, the names' case aside.
        let bad = edge(&g, "player", "bridge");
        assert_eq!(bad.state, State::Bad);
        assert_eq!(bad.label, "8.36 ms");
        assert_eq!(bad.lost.as_deref(), Some("67 004 late"));
        assert!(bad.title.contains("2 channels"));
        assert_eq!(edge(&g, "player", "desk").state, State::Ok);
        // A peak at 95 % of the latency with no late packet is green: the
        // headroom is a figure, never a colour (owner, 7.12.2026, #206);
        // late packets earlier than the hour are no colour in the hour
        // (#142)...
        assert_eq!(edge(&g, "desk", "amp").state, State::Ok);
        assert_eq!(edge(&g, "bridge", "stream").state, State::Ok);
        // ...and two in the 6 h window, which counts them (#200), are the
        // hover's: up to one a minute is no colour and no word (#345).
        let day = build(&net(), Some(&l), Span::H6);
        let e = edge(&day, "bridge", "stream");
        assert_eq!((e.state, e.lost.as_deref()), (State::Ok, None));
        assert!(e.title.contains("late packets 2"), "{}", e.title);
        // Not recorded: no figures, the line is still there.
        let unknown = edge(&g, "desk", "stage");
        assert_eq!(unknown.state, State::Unknown);
        // No latency known: no label, never a dash (#213).
        assert_eq!(unknown.label, "");
        assert_eq!(edge(&g, "gone", "stage").state, State::Unknown);
        // The bridge's two delays, named by its driver.
        let up = edge(&g, "SoundGrid", "bridge");
        assert_eq!(
            up.sel,
            Sel::Bridge {
                device: "bridge".into(),
                to_dante: true
            }
        );
        assert_eq!((up.label.as_str(), up.state), ("7.3 ms", State::Ok));
        let down = edge(&g, "bridge", "SoundGrid");
        assert_eq!((down.label.as_str(), down.state), ("7.5 ms", State::Bad));
        assert_eq!(down.lost.as_deref(), Some("2 underruns"));
        assert_eq!(g.edges.len(), 9);
        // All of them, the worst first; and the network's hour in one line.
        let order: Vec<State> = worst_first(&g).iter().map(|e| e.state).collect();
        assert!(order.windows(2).all(|w| w[0] >= w[1]), "{order:?}");
        assert_eq!(worst_first(&g)[0].sel, bad.sel);
        assert_eq!(worst_first(&g).len(), g.edges.len());
        let wrong = testkit::wrong(&g);
        assert_eq!(
            wrong[0],
            (
                "player → bridge".to_owned(),
                "67 004 late".to_owned(),
                State::Bad
            )
        );
        assert!(wrong.iter().any(|w| w.1 == "2 underruns"), "{wrong:?}");
        assert!(testkit::wrong(&Graph::default()).is_empty());
        // The worst shows when nothing is chosen.
        assert_eq!(worst(&g).map(|e| &e.sel), Some(&bad.sel));
        assert!(
            edge_of(
                &g,
                &Sel::Link {
                    from: "PLAYER".into(),
                    to: "Bridge".into()
                }
            )
            .is_some()
        );
        // Without summaries every line is unknown; no bridge side.
        let plain = build(&net(), None, Span::H1);
        assert_eq!(plain.nodes.len(), 8);
        assert!(plain.edges.iter().all(|e| e.state == State::Unknown));
        assert_eq!(worst(&Graph::default()), None);
    }

    #[test]
    fn devices_sit_in_columns_by_their_part_with_no_overlap() {
        let l = links();
        let g = build(&net(), Some(&l), Span::H1);
        let p = layout(&g);
        let col = |name: &str| p.cols[g.nodes.iter().position(|n| n.name == name).unwrap()];
        assert_eq!(col("player"), 0);
        assert_eq!(col("gone"), 0);
        // Sending and receiving: one of the two middle columns.
        for name in ["desk", "stage", "bridge"] {
            assert!(matches!(col(name), 1 | 2), "{name} in the middle");
        }
        assert_eq!(col("SoundGrid"), col("bridge"));
        assert_eq!(col("amp"), 3);
        assert_eq!(col("stream"), 3);
        // Not connected: by its channels (TX and RX: the middle).
        assert_eq!(col("idle"), 1);
        for (i, a) in p.nodes.iter().enumerate() {
            assert!(a.y >= TOP && a.y + a.h <= p.height, "{i} inside");
            for b in &p.nodes[i + 1..] {
                assert!(!a.hits(b), "boxes overlap");
            }
        }
        // The ASIO side sits right under its bridge.
        let (b, a) = (p.nodes[1], p.nodes[8]);
        assert_eq!(a.x, b.x);
        assert_eq!(a.y, b.y + b.h + ASIO_GAP);
        // Every line pointed at has its label (#206), on the canvas and
        // off the boxes; one whose latency is not known has none (#213: no
        // "–").
        for (k, e) in g.edges.iter().enumerate() {
            let line = e.sel.hash();
            let kept = labels::of(&g, &p, None, None, Some(&line));
            let text = !e.label.is_empty() || e.lost.is_some();
            assert_eq!(kept[k].is_some(), text, "{line}");
            for l in kept.iter().flatten() {
                assert!(l.x >= 0.0 && l.x + l.w <= p.width, "{line} on canvas");
                assert!(l.y >= 0.0 && l.y + l.h <= p.height, "{line} on canvas");
                assert!(!p.nodes.iter().any(|n| n.hits(l)), "{line} on a box");
            }
        }
        // The same network lays out the same way every time.
        assert_eq!(layout(&g), p);
    }

    #[test]
    fn problems_only_dims_the_good_lines_and_the_calm_devices() {
        // 14 receivers of one source: more lines than a schema can label.
        let mut devices = vec![dev("src", 2, &[])];
        for i in 0..14 {
            devices.push(dev(&format!("rx{i:02}"), 0, &[Some("src")]));
        }
        let d = Devices {
            devices,
            ..Devices::default()
        };
        let l = Links {
            links: vec![
                sum("src", "rx00", 1000, 2000, 500, 500),
                sum("src", "rx01", 1000, 100, 0, 0),
            ],
            ..Links::default()
        };
        let g = build(&d, Some(&l), Span::H1);
        assert_eq!(g.edges.len(), 14);
        let s = svg(&g, &layout(&g), None);
        assert!(s.starts_with(r#"<svg class="map dense" "#));
        // Every line is drawn whole until the owner asks for the problems.
        assert!(!s.contains(" quiet") && !s.contains(" calm") && !s.contains(" hit"));
        let show = Show {
            problems: true,
            find: "RX0".to_lowercase(),
            ..Show::default()
        };
        let s = svg_with(&g, &layout(&g), None, &show);
        assert!(s.starts_with(r#"<svg class="map dense problems" "#));
        assert!(s.contains(r#"class="edge bad" data-testid"#));
        assert_eq!(s.matches(r#"class="edge ok r0 quiet""#).count(), 1);
        assert_eq!(s.matches(r#"class="edge unknown quiet""#).count(), 12);
        // The source and the receiver losing audio stay; 13 devices are calm.
        assert_eq!(s.matches(" calm").count(), 13);
        // rx00 to rx09 carry the name looked for.
        assert_eq!(s.matches(" hit\"").count(), 10);
    }

    #[test]
    fn with_places_set_the_devices_stand_in_their_places() {
        let d = Devices {
            devices: vec![
                dev("rack", 2, &[]),
                dev("desk", 2, &[Some("rack")]),
                dev("amp", 0, &[Some("desk")]),
                dev("spare", 0, &[]),
            ],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::H1);
        // No place set: the columns of who sends and who receives.
        let p = layout(&g);
        assert!(p.areas.is_empty());
        assert_eq!(p.titles[0].1, "sends");
        // A place anywhere on the rig, even of a device not in this view:
        // laid out by places, every box here in "no place set" (#213).
        g.places = vec![("gone".into(), "Attic".into())];
        let titles: Vec<String> = layout(&g).titles.into_iter().map(|t| t.1).collect();
        assert_eq!(titles, [NO_PLACE]);
        g.places = vec![
            ("desk".into(), "FOH".into()),
            ("rack".into(), "Stage".into()),
            ("amp".into(), "FOH".into()),
            ("gone".into(), "Attic".into()),
        ];
        let p = layout(&g);
        let titles: Vec<&str> = p.titles.iter().map(|t| t.1.as_str()).collect();
        // The places as first used; no area for a place with no device.
        assert_eq!(titles, ["FOH", "Stage", NO_PLACE]);
        let col = |name: &str| p.cols[g.nodes.iter().position(|n| n.name == name).unwrap()];
        assert_eq!(
            (col("desk"), col("amp"), col("rack"), col("spare")),
            (0, 0, 1, 2)
        );
        assert_eq!(p.areas.len(), 3);
        for (i, r) in p.nodes.iter().enumerate() {
            let a = p.areas[p.cols[i]];
            assert!(
                r.x >= a.x && r.x + r.w <= a.x + a.w && r.y >= a.y && r.y + r.h <= a.y + a.h,
                "{} inside its place",
                g.nodes[i].name
            );
        }
        // Every line pointed at has its label (#206), on the canvas; one
        // whose latency is not known has none (#213).
        for (k, e) in g.edges.iter().enumerate() {
            let line = e.sel.hash();
            let l = labels::of(&g, &p, None, None, Some(&line))[k];
            if e.label.is_empty() && e.lost.is_none() {
                assert!(l.is_none(), "{line}");
                continue;
            }
            let l = l.expect("a line pointed at says its latency");
            assert!(l.x >= 0.0 && l.x + l.w <= p.width);
        }
        // Inside a place the devices stand as the owner put them.
        let y = |p: &Placed, name: &str| {
            p.nodes[g.nodes.iter().position(|n| n.name == name).unwrap()].y
        };
        assert!(y(&p, "desk") < y(&p, "amp"));
        let mut turned = g.clone();
        turned.places.swap(0, 2);
        let t = layout(&turned);
        assert!(y(&t, "amp") < y(&t, "desk"));
        let s = svg(&g, &p, None);
        // The script that drags reads the place off an area and a box.
        assert!(s.contains(r#"data-testid="map-area" data-place="FOH""#));
        assert!(s.contains(r#"data-testid="map-area" data-place="""#));
        assert!(s.contains(r#"data-node="amp" data-place="FOH""#));
        assert!(s.contains(r#"data-node="spare" data-place="""#));
        // A place's title is the handle to move it; "no place set" has none.
        assert!(s.contains(r#"<text class="col-title" data-place="Stage""#));
        assert!(s.contains(r#"<text class="col-title" x="#));
        assert_eq!(s.matches(r#"data-testid="map-area""#).count(), 3);
        assert!(s.contains(">Stage</text>") && s.contains(">no place set</text>"));
        assert!(s.contains(&format!(r#"viewBox="0 0 {:.0} "#, p.width)));
    }

    #[test]
    fn one_late_packet_in_a_short_zoom_is_no_colour() {
        // A chart zoomed to 20 s around it: 1 in 20 s is not 3 a minute.
        assert_eq!(late_state(1, false, 20), State::Ok);
        assert_eq!(late_state(2, false, 20), State::Warn);
        assert_eq!(late_state(3, false, 20), State::Bad);
        assert_eq!(late_state(1, false, 0), State::Ok);
        assert_eq!(late_state(5, false, 300), State::Ok);
        assert_eq!(late_state(6, false, 300), State::Warn);
        assert_eq!(late_state(9999, true, 20), State::Ok);
    }

    #[test]
    fn the_map_window_is_the_charts_range_and_opens_on_5_minutes() {
        // #200: one choice, four windows, each the length of a chart range.
        assert_eq!(Span::ALL.map(Span::label), ["5 min", "1 h", "3 h", "6 h"]);
        assert_eq!(
            Span::ALL.map(Span::secs),
            crate::hist::RANGES.map(|(_, s)| s)
        );
        assert_eq!(
            Span::ALL.map(Span::label),
            crate::hist::RANGES.map(|(l, _)| l)
        );
        for s in Span::ALL {
            assert_eq!(Span::of_secs(s.secs()), s);
        }
        // The Map opens on the last 5 minutes (#235), and a range no longer
        // offered (24 h, 7 d, 30 d, 1 y) or none is that window too.
        assert_eq!(Span::default(), Span::M5);
        for gone in [24 * 3600, 7 * 86_400, 30 * 86_400, 365 * 86_400, 0, -5] {
            assert_eq!(Span::of_secs(gone), Span::M5, "{gone}");
        }
        assert_eq!(Span::default().secs(), crate::hist::DEFAULT_RANGE);
        // 6 hours count what 3 hours leave out; a server without 6 h
        // figures still shows the 3 h ones.
        let mut l = sum("pc", "desk", 5000, 900, 0, 0);
        l.late_3h = 2;
        assert_eq!(Span::H6.late(&l), 2);
        l.late_6h = 9;
        (l.peak_6h_us, l.latency_6h_us) = (4800, 5000);
        assert_eq!((Span::H6.late(&l), Span::H6.peak(&l)), (9, (4800, 5000)));
        assert_eq!(Span::H6.words(), "6 hours");
    }

    #[test]
    fn a_dante_links_colour_is_its_late_packets_rate_never_its_headroom() {
        // A rig, 7.12.2026 (#206): a wireless mic receiver into the IEM mixer, a peak of
        // 625 µs at a 666 µs latency (94 %), no late packet in any window.
        // The owner: amber that scares while it plays fine is useless.
        let mut l = sum("wireless-rx", "iem-mixer", 666, 625, 0, 0);
        (l.peak_5m_us, l.latency_5m_us) = (625, 666);
        (l.peak_3h_us, l.latency_3h_us) = (625, 666);
        (l.peak_6h_us, l.latency_6h_us) = (625, 666);
        for span in Span::ALL {
            assert_eq!(link_state(&l, span), State::Ok, "{span:?}");
        }
        // Even a peak at the latency itself is no colour.
        (l.peak_us, l.peak_6h_us) = (666, 666);
        assert_eq!(link_state(&l, Span::H1), State::Ok);
        assert_eq!(link_state(&l, Span::H6), State::Ok);
        // Late packets by their rate, whatever the peak (#345): up to one a
        // minute no colour, then amber, from three a minute red.
        (l.peak_us, l.latency_us) = (100, 666);
        for (late, want) in [
            (1, State::Ok),
            (60, State::Ok),
            (61, State::Warn),
            (179, State::Warn),
            (180, State::Bad),
        ] {
            l.late_1h = late;
            assert_eq!(link_state(&l, Span::H1), want, "{late} in the hour");
        }
        // On the Map: a green line whose hover still names the headroom.
        let d = Devices {
            devices: vec![
                dev("wireless-rx", 1, &[]),
                dev("iem-mixer", 0, &[Some("wireless-rx")]),
            ],
            ..Devices::default()
        };
        let calm = sum("wireless-rx", "iem-mixer", 666, 625, 0, 0);
        let links = Links {
            links: vec![calm],
            ..Links::default()
        };
        let g = build(&d, Some(&links), Span::H1);
        let e = edge(&g, "wireless-rx", "iem-mixer");
        assert_eq!((e.state, e.lost.as_deref()), (State::Ok, None));
        assert!(
            e.title
                .contains(&format!("worst peak {} at latency {}", ms(625), ms(666))),
            "{}",
            e.title
        );
        // Close to the latency is no problem of the rig's.
        assert!(testkit::wrong(&g).is_empty());
    }

    #[test]
    fn the_five_minute_window_shows_what_is_wrong_now() {
        // Late packets within the hour, none in the last 5 minutes: the PC
        // was restarted and is fine again.
        let mut l = sum("pc", "desk", 5000, 32_000, 2041, 2041);
        assert_eq!(link_state(&l, Span::H1), State::Bad);
        // Nothing came in the 5 minutes at all: not the hour's peak.
        assert_eq!(Span::M5.peak(&l), (0, 5000));
        assert_eq!(link_state(&l, Span::M5), State::Ok);
        // Packets came, well inside the latency.
        (l.peak_5m_us, l.latency_5m_us) = (900, 5000);
        assert_eq!(link_state(&l, Span::M5), State::Ok);
        // Late again a minute ago: red in both.
        l.late_5m = 30;
        assert_eq!(link_state(&l, Span::M5), State::Bad);
        assert_eq!(Span::M5.late(&l), 30);
        assert_eq!((Span::M5.label(), Span::M5.words()), ("5 min", "5 minutes"));
        assert_eq!(Span::ALL[0], Span::M5);
        // A bridge: its underruns of the hour do not colour the 5 minutes.
        let d = Devices {
            devices: vec![dev("BRIDGE", 2, &[])],
            ..Devices::default()
        };
        let bridge = |g: &Graph| {
            g.edges
                .iter()
                .find(|e| {
                    matches!(
                        e.sel,
                        Sel::Bridge {
                            to_dante: false,
                            ..
                        }
                    )
                })
                .map(|e| e.state)
        };
        assert_eq!(
            bridge(&build(&d, Some(&links()), Span::H1)),
            Some(State::Bad)
        );
        assert_eq!(
            bridge(&build(&d, Some(&links()), Span::M5)),
            Some(State::Ok)
        );
    }

    #[test]
    fn the_strip_and_the_worst_first_count_late_packets_in_the_window() {
        // #235: the Map opens on 5 min. The strip's words and the
        // worst-first order speak of the window shown, as the line's own
        // label does, never of the hour.
        let d = Devices {
            devices: vec![
                dev("desk", 1, &[Some("pc"), Some("player")]),
                dev("pc", 1, &[]),
                dev("player", 1, &[]),
            ],
            ..Devices::default()
        };
        let mut pc = sum("pc", "desk", 5000, 900, 500, 500);
        pc.late_5m = 3;
        let mut player = sum("player", "desk", 5000, 900, 9, 9);
        player.late_5m = 7;
        let links = Links {
            links: vec![pc, player],
            ..Links::default()
        };
        let lines = |span| -> Vec<(String, String)> {
            testkit::wrong(&build(&d, Some(&links), span))
                .into_iter()
                .map(|w| (w.0, w.1))
                .collect()
        };
        let named = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|&(n, w)| (n.to_owned(), w.to_owned()))
                .collect()
        };
        // 7 late in 5 minutes are amber: more than one a minute.
        assert_eq!(lines(Span::M5), named(&[("player → desk", "7 late")]));
        assert_eq!(lines(Span::H1), named(&[("pc → desk", "500 late")]));
    }

    #[test]
    fn a_line_carries_its_latency_without_trailing_zeros() {
        assert_eq!(ms_short(5000), "5 ms");
        assert_eq!(ms_short(250), "0.25 ms");
        assert_eq!(ms_short(8360), "8.36 ms");
        assert_eq!(ms_short(10_000), "10 ms");
        assert_eq!(ms_short(1500), "1.5 ms");
    }

    #[test]
    fn devices_that_feed_each_other_sit_in_the_two_middle_columns_not_one() {
        // #142: a real network has a dozen devices that send and receive,
        // feeding each other; in one column every such line was an arc
        // over the boxes. Two mixers feeding each other and a recorder
        // that both feed (and that sends on) go across, not inside.
        let d = Devices {
            devices: vec![
                dev("src", 2, &[]),
                dev("mix-a", 2, &[Some("src"), Some("mix-b")]),
                dev("mix-b", 2, &[Some("mix-a"), Some("src")]),
                dev("rec", 2, &[Some("mix-a")]),
                dev("amp", 0, &[Some("rec"), Some("mix-b")]),
            ],
            ..Devices::default()
        };
        let g = build(&d, None, Span::H1);
        let p = layout(&g);
        let col = |name: &str| p.cols[g.nodes.iter().position(|n| n.name == name).unwrap()];
        assert_eq!((col("src"), col("amp")), (0, 3));
        assert_ne!(col("mix-a"), col("mix-b"));
        assert_ne!(col("mix-a"), col("rec"));
        // No connection between two devices in one column: no arc.
        let same = g
            .edges
            .iter()
            .filter(|e| e.from != e.to && p.cols[e.from] == p.cols[e.to])
            .count();
        assert_eq!(same, 0);
        // Its boxes and labels keep off one another.
        for (i, a) in p.nodes.iter().enumerate() {
            for b in &p.nodes[i + 1..] {
                assert!(!a.hits(b), "boxes overlap");
            }
        }
    }

    #[test]
    fn a_device_subscribed_to_itself_is_a_loop_on_its_box() {
        let mut solo = dev("solo", 2, &[Some("solo")]);
        // Its latency known (#213: a line with none has no label).
        solo.settings = Some(dcontroller_api::Settings {
            latency_active_us: Some(1000),
            ..dcontroller_api::Settings::default()
        });
        let d = Devices {
            devices: vec![solo],
            ..Devices::default()
        };
        let g = build(&d, None, Span::H1);
        assert_eq!((g.nodes.len(), g.edges.len()), (1, 1));
        let p = layout(&g);
        assert_eq!(p.cols, [1]);
        assert!(p.edges[0].d.starts_with('M') && p.edges[0].d.contains('C'));
        let kept = labels::of(&g, &p, None, Some("solo"), None);
        assert!(!p.nodes[0].hits(&kept[0].expect("its label fits")));
    }

    #[test]
    fn the_drawing_names_every_box_and_line_and_escapes_names() {
        let mut d = net();
        d.devices[0].name = "amp<1>&\"x\"".into();
        d.devices[4].clock = Some(Clock {
            grandmaster: true,
            ..Clock::default()
        });
        d.devices[2].clock = Some(Clock {
            sync: "none".into(),
            ..Clock::default()
        });
        let l = links();
        let g = build(&d, Some(&l), Span::H1);
        // A page wide enough for a trouble label's words (#345).
        let p = fit(&g, 1900.0, 100.0);
        let chosen = Sel::Link {
            from: "player".into(),
            to: "bridge".into(),
        };
        let s = svg(&g, &p, Some(&chosen));
        assert!(s.starts_with(r#"<svg class="map has-sel""#));
        assert_eq!(s.matches(r#"data-testid="map-node""#).count(), 9);
        assert_eq!(s.matches(r#"data-testid="map-edge""#).count(), 9);
        assert!(s.contains(r#"data-node="amp&lt;1&gt;&amp;&quot;x&quot;""#));
        assert!(!s.contains("amp<1>"));
        assert!(s.contains(r##"class="edge bad sel" data-testid="map-edge" data-edge="#map/link/player/bridge" data-from="player" data-to="bridge" data-state="bad""##));
        assert!(s.contains(r#"<tspan class="lost"> · 67 004 late</tspan>"#));
        // The device the Dante clock comes from, one that lost it.
        assert!(testkit::says(&s, "clock"), "{s}");
        assert!(s.contains(r#"class="sub bad" data-testid="map-node-clock""#));
        assert_eq!(s.matches(" rel\"").count(), 2);
        assert!(s.contains(r#"class="node asio""#));
        assert!(s.contains(r#"class="node missing""#));
        // A chosen device: its box, its connections and their other ends.
        let dv = svg(
            &g,
            &p,
            Some(&Sel::Device {
                name: "BRIDGE".into(),
            }),
        );
        assert!(dv.starts_with(r#"<svg class="map has-sel has-device""#));
        assert!(dv.contains(r#"class="node sel" data-testid="map-node" data-node="bridge""#));
        // player in, stream out, and its two ways to the ASIO side.
        // Counted on the lines: their labels carry the look too (#206).
        assert_eq!(
            dv.matches(r#" of" data-testid="map-edge""#).count() + dv.matches(" of ").count(),
            4
        );
        assert_eq!(
            dv.matches(r#"class="node rel""#).count()
                + dv.matches(r#"class="node asio rel""#).count(),
            3
        );
        assert!(has(
            &g,
            &Sel::Device {
                name: "Bridge".into()
            }
        ));
        assert!(!has(
            &g,
            &Sel::Device {
                name: "SoundGrid".into()
            }
        ));
        // A device not on the network is chosen too (#122): its place, its
        // last lines, and the way to forget it.
        assert!(has(
            &g,
            &Sel::Device {
                name: "gone".into()
            }
        ));
        assert!(has(&g, &chosen));
        let [ins, outs, inside] = edges_of(&g, node_of(&g, "bridge").unwrap());
        assert_eq!((ins.len(), outs.len(), inside.len()), (1, 1, 2));
        // Nothing chosen: nothing stands out.
        assert!(svg(&g, &p, None).starts_with(r#"<svg class="map" "#));
        // A small network shows every line's number.
        assert!(!s.contains(" quiet"));
        assert_eq!(num(1_234_567), "1 234 567");
        assert_eq!(num(12), "12");
    }

    #[test]
    fn a_device_off_its_pinned_dstack_is_no_trouble_of_the_map() {
        // #277: `dstack` against `dstack_pin`. Its panel and the Network
        // page say it; the rig plays, so the Map has no colour (#345).
        let mut old = testkit::dev("listen", 0, &[Some("desk")]);
        old.dstack = Some("0.6.280".into());
        old.dstack_pin = Some("0.6.299".into());
        let mut new = testkit::dev("desk", 2, &[]);
        new.dstack = Some("0.6.299".into());
        new.dstack_pin = Some("0.6.299".into());
        let d = Devices {
            devices: vec![new, old, testkit::dev("ptp", 2, &[])],
            ..Devices::default()
        };
        let g = build(&d, None, Span::default());
        let at = |n: &str| node_of(&g, n).unwrap();
        assert_eq!(node_state(&g, at("listen")).0, State::Ok);
        assert_eq!(
            g.nodes[at("listen")].dstack_off.as_deref(),
            Some("dstack 0.6.280, pinned 0.6.299")
        );
        assert_eq!(node_state(&g, at("desk")).0, State::Ok);
        assert_eq!(node_state(&g, at("ptp")).0, State::Ok);
        assert_eq!(g.nodes[at("desk")].dstack.as_deref(), Some("0.6.299"));
        assert_eq!(g.nodes[at("ptp")].dstack, None);
        assert!(testkit::wrong(&g).is_empty());
    }

    #[test]
    fn an_open_dante_leg_is_its_box_and_its_machines_trouble() {
        // #272 (dstack v0.6.298): `leg_filter` "open" is a bad of the box's
        // own; "unknown" is no trouble (its panel says it).
        let mut open = testkit::dev("listen", 0, &[Some("desk")]);
        open.leg_filter = Some("open".into());
        let mut unknown = testkit::dev("player", 2, &[]);
        unknown.leg_filter = Some("unknown".into());
        let d = Devices {
            devices: vec![testkit::dev("desk", 2, &[]), open, unknown],
            ..Devices::default()
        };
        let g = build(&d, None, Span::default());
        let at = |n: &str| node_of(&g, n).unwrap();
        assert_eq!(
            node_state(&g, at("listen")),
            (State::Bad, crate::leg::OPEN.to_owned())
        );
        assert!(in_trouble(&g, at("listen")));
        assert_eq!(node_state(&g, at("player")).0, State::Ok);
        assert!(!in_trouble(&g, at("player")));
        assert_eq!(node_state(&g, at("desk")).0, State::Ok);
        // In a machine (#280, mockup v1 approved 17.12.2026) the open leg
        // is the machine's own note, amber: "Dante firewall · off" with its
        // reason at the frame's foot; its device's row stays as it is.
        let mut g = testkit::machine_rig();
        let row = node_of(&g, "bridge").unwrap();
        g.nodes[row].leg_open = true;
        let m = views::machine_node_of(&g, "daw").unwrap();
        let (state, words) = node_state(&g, m);
        assert_eq!(state, State::Warn);
        assert_eq!(words, crate::leg::OPEN);
        assert_eq!(machines::rows::row_state(&g, row).0, State::Ok);
        let a = only(&g, Layer::Audio);
        let s = svg(&a, &layout(&a), None);
        assert!(s.contains(r#"data-testid="map-machine-note""#), "{s}");
        assert!(
            s.contains(
                "Dante firewall off: other programs' traffic can reach the Dante network</title>"
            ),
            "{s}"
        );
        assert!(
            s.contains(r#"<g class="node row" data-testid="map-node" data-node="bridge""#),
            "{s}"
        );
        assert!(
            s.contains(r#"<g class="node machine warn" data-testid="map-node" data-node="daw""#),
            "{s}"
        );
    }
}
