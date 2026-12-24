//! The routing matrix model: which RX channels take which TX channels, at
//! device or channel level, from the server's device list. Pure, so it is
//! tested on the host.

use dcontroller_api::{Device, Devices, Links, RxChannel, chan};

use crate::map::{self, State};

/// A transmitter: a device with TX channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tx {
    pub device: String,
    pub channels: Vec<String>,
    /// The channel numbers, in the order of `channels`.
    pub numbers: Vec<u16>,
}

/// A receiver: a device with RX channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rx {
    pub device: String,
    pub channels: Vec<RxChannel>,
}

/// The matrix: transmitters as columns, receivers as rows, both in the
/// server's order (by name).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    pub tx: Vec<Tx>,
    pub rx: Vec<Rx>,
}

/// What a cross-point shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// No subscription.
    Empty,
    /// `n` subscriptions, all receiving.
    Ok(usize),
    /// `n` subscriptions, `bad` of them not receiving, none failing.
    Warn { n: usize, bad: usize },
    /// `n` subscriptions, `bad` of them not receiving, at least one of
    /// those an error Dante reports (such as no free flow): the alarm.
    Err { n: usize, bad: usize },
}

impl Cell {
    pub fn count(self) -> usize {
        match self {
            Cell::Empty => 0,
            Cell::Ok(n) | Cell::Warn { n, .. } | Cell::Err { n, .. } => n,
        }
    }

    /// The CSS class.
    pub fn class(self) -> &'static str {
        match self {
            Cell::Empty => "cell",
            Cell::Ok(_) => "cell ok",
            Cell::Warn { .. } => "cell warn",
            Cell::Err { .. } => "cell err",
        }
    }
}

/// What a connection's late packets in the window come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Late {
    None,
    /// Too few for a colour.
    Few,
    /// Any number of them, accepted for its sender (#351).
    Accepted,
    /// Enough to colour the line, amber or red.
    Many(State),
}

impl Late {
    pub fn of(l: &dcontroller_api::LinkSummary, span: map::Span) -> Late {
        match map::link_state(l, span) {
            s if s >= State::Warn => Late::Many(s),
            _ if span.late(l) == 0 => Late::None,
            _ if l.late_accepted => Late::Accepted,
            _ => Late::Few,
        }
    }

    /// The connection's state, as its line on the Map has it.
    pub fn state(self) -> State {
        match self {
            Late::Many(s) => s,
            Late::None | Late::Few | Late::Accepted => State::Ok,
        }
    }
}

/// A connection's late packets per (source device, receiver), names in
/// lower case: all the routing page takes from the connections' summaries,
/// so it is redrawn when a state changes and not on every read.
pub type LinkStates = Vec<(String, String, Late)>;

/// Every connection's state from `links`.
pub fn link_states(links: Option<&Links>, span: map::Span) -> LinkStates {
    let mut v: LinkStates = links
        .map(|l| {
            l.links
                .iter()
                .map(|l| {
                    (
                        l.from.to_lowercase(),
                        l.to.to_lowercase(),
                        Late::of(l, span),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The state of the connection `from` into `to`; `None`: not measured.
pub fn link_of(states: &LinkStates, from: &str, to: &str) -> Option<Late> {
    let (from, to) = (from.to_lowercase(), to.to_lowercase());
    states
        .iter()
        .find(|(f, t, _)| *f == from && *t == to)
        .map(|(_, _, s)| *s)
}

/// A device cross-point's CSS class and its words: the worse of what the
/// receiver reports now and of the connection's state as the Map names it
/// (one vocabulary on both pages, #123).
/// `span` is the Map's window the state is taken over (#123).
pub fn point(cell: Cell, link: Option<Late>, span: map::Span) -> (&'static str, String) {
    let now = match cell {
        Cell::Empty => return (cell.class(), String::new()),
        Cell::Ok(1) => "1 subscription, receiving".to_owned(),
        Cell::Ok(n) => format!("{n} subscriptions, all receiving"),
        Cell::Warn { n: 1, .. } | Cell::Err { n: 1, .. } => {
            "1 subscription, not receiving".to_owned()
        }
        Cell::Warn { n, bad } | Cell::Err { n, bad } => {
            format!("{bad} of {n} subscriptions not receiving")
        }
    };
    let late = format!("late packets in the last {}", span.words());
    let (rank, past) = match link {
        Some(Late::Many(State::Bad)) => (2, late),
        Some(Late::Many(_)) => (1, late),
        Some(Late::Accepted) => (0, format!("{late}, accepted")),
        Some(Late::Few) => (0, format!("few {late}")),
        Some(Late::None) => (0, "no late packets".to_owned()),
        None => (0, "latency not measured".to_owned()),
    };
    let own = match cell {
        Cell::Err { .. } => 2,
        Cell::Warn { .. } => 1,
        _ => 0,
    };
    let class = match own.max(rank) {
        2 => "cell err",
        1 => "cell warn",
        _ => "cell ok",
    };
    (
        class,
        format!("{now} · {past} · click: this connection on the Map"),
    )
}

/// Dante compares device and channel names case aside.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Grid {
    /// The grid of the devices whose channels are read.
    pub fn of(d: &Devices) -> Grid {
        let read = || {
            d.devices
                .iter()
                .filter_map(|dev: &Device| dev.channels.as_ref().map(|c| (dev, c)))
        };
        Grid {
            tx: read()
                .filter(|(_, c)| !c.tx.is_empty())
                .map(|(dev, c)| Tx {
                    device: dev.name.clone(),
                    channels: c.tx.iter().map(|t| t.label.clone()).collect(),
                    numbers: c.tx.iter().map(|t| t.channel).collect(),
                })
                .collect(),
            rx: read()
                .filter(|(_, c)| !c.rx.is_empty())
                .map(|(dev, c)| Rx {
                    device: dev.name.clone(),
                    channels: c.rx.clone(),
                })
                .collect(),
        }
    }
}

/// What the Routing page's search leaves of the grid (#176).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub grid: Grid,
    /// Devices shown open because some of their channels answer the search
    /// (only those channels are left in `grid`).
    pub open_tx: Vec<String>,
    pub open_rx: Vec<String>,
}

impl Grid {
    /// The devices and channels answering search `q` (see [`chan::matches`]):
    /// a device whose name holds `q` stays whole; else only its channels
    /// that answer, and it shows open; a device with neither goes. An empty
    /// search keeps everything as it is.
    pub fn find(&self, q: &str) -> Found {
        let q = q.trim();
        if q.is_empty() {
            return Found {
                grid: self.clone(),
                ..Found::default()
            };
        }
        // Digits name a device only as a whole word of its name (`dsg 1`),
        // never every name holding the digit; text is any part of it.
        let lq = q.to_lowercase();
        let digits = q.bytes().all(|b| b.is_ascii_digit());
        let named = |d: &str| {
            if digits {
                d.split(|c: char| !c.is_alphanumeric()).any(|w| w == q)
            } else {
                d.to_lowercase().contains(&lq)
            }
        };
        let mut f = Found::default();
        for t in &self.tx {
            if named(&t.device) {
                f.grid.tx.push(t.clone());
                continue;
            }
            let keep: Vec<usize> = (0..t.channels.len())
                .filter(|&i| chan::matches(q, t.numbers[i], &t.channels[i]))
                .collect();
            if !keep.is_empty() {
                f.open_tx.push(t.device.clone());
                f.grid.tx.push(Tx {
                    device: t.device.clone(),
                    channels: keep.iter().map(|&i| t.channels[i].clone()).collect(),
                    numbers: keep.iter().map(|&i| t.numbers[i]).collect(),
                });
            }
        }
        for r in &self.rx {
            if named(&r.device) {
                f.grid.rx.push(r.clone());
                continue;
            }
            let keep: Vec<RxChannel> = r
                .channels
                .iter()
                .filter(|c| chan::matches(q, c.channel, &c.label))
                .cloned()
                .collect();
            if !keep.is_empty() {
                f.open_rx.push(r.device.clone());
                f.grid.rx.push(Rx {
                    device: r.device.clone(),
                    channels: keep,
                });
            }
        }
        // A side with no answer stays whole and as the user left it: a
        // search for a source still shows every receiver to route it to.
        // Neither side answering leaves the grid empty.
        match (f.grid.tx.is_empty(), f.grid.rx.is_empty()) {
            (true, false) => f.grid.tx = self.tx.clone(),
            (false, true) => f.grid.rx = self.rx.clone(),
            _ => {}
        }
        f
    }
}

/// The cross-point of `rx` channels (a whole device, or one channel) and
/// transmitter `tx_device`, all its channels (`tx_channel` `None`) or one.
pub fn cell<'a>(
    rx: impl IntoIterator<Item = &'a RxChannel>,
    tx_device: &str,
    tx_channel: Option<&str>,
) -> Cell {
    let (mut n, mut bad, mut failing) = (0, 0, 0);
    for r in rx {
        let Some(s) = &r.source else { continue };
        if !same(&s.device, tx_device) {
            continue;
        }
        if tx_channel.is_some_and(|c| !same(&s.channel, c)) {
            continue;
        }
        n += 1;
        if !r.receiving() {
            bad += 1;
        }
        if r.state.as_deref() == Some("error") {
            failing += 1;
        }
    }
    match (n, bad, failing) {
        (0, _, _) => Cell::Empty,
        (n, 0, _) => Cell::Ok(n),
        (n, bad, 0) => Cell::Warn { n, bad },
        (n, bad, _) => Cell::Err { n, bad },
    }
}

/// A CSS attribute value in double quotes.
fn quoted(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The CSS that lights the hovered cross-point's row and column, with the
/// names on both axes: the cells sharing its `data-rx` or `data-tx`, and the
/// RX and TX headers of that channel and of its device. `rx`/`tx` are the
/// cell's `data-rx`/`data-tx` (`device` or `device/channel`).
pub fn crosshair(rx: &str, tx: &str) -> String {
    let dev = |k: &str| k.split_once('/').map_or(k, |(d, _)| d).to_owned();
    let mut sel = vec![
        format!("table.matrix td.cell[data-rx={}]", quoted(rx)),
        format!("table.matrix td.cell[data-tx={}]", quoted(tx)),
        format!(
            "table.matrix th[data-testid=\"rx-device\"][data-name={}]",
            quoted(&dev(rx))
        ),
        format!(
            "table.matrix th[data-testid=\"tx-device\"][data-name={}]",
            quoted(&dev(tx))
        ),
    ];
    if rx.contains('/') {
        sel.push(format!(
            "table.matrix th[data-testid=\"rx-channel-head\"][data-name={}]",
            quoted(rx)
        ));
    }
    if tx.contains('/') {
        sel.push(format!(
            "table.matrix th[data-testid=\"tx-channel-head\"][data-name={}]",
            quoted(tx)
        ));
    }
    format!(
        "{} {{ background-image: linear-gradient(var(--hl), var(--hl)); }}",
        sel.join(", ")
    )
}

/// What RX channel `r` takes, as `(TX device lower case, TX channel
/// number)` from the grid, when its source is a transmitter in it.
pub fn source_of(grid: &Grid, r: &RxChannel) -> Option<(String, u16)> {
    let s = r.source.as_ref()?;
    let t = grid.tx.iter().find(|t| same(&t.device, &s.device))?;
    let i = t.channels.iter().position(|c| same(c, &s.channel))?;
    Some((t.device.to_ascii_lowercase(), t.numbers[i]))
}

/// The RX channels (as `device n · label`) whose subscription names TX
/// channel `tx_channel` of `tx_device`: what a rename of that channel
/// leaves unresolved (a device's rename carries its receivers, #164).
pub fn affected(d: &Devices, tx_device: &str, tx_channel: &str) -> Vec<String> {
    d.devices
        .iter()
        .filter_map(|dev| dev.channels.as_ref().map(|c| (dev, c)))
        .flat_map(|(dev, c)| {
            c.rx.iter().filter_map(move |r| {
                let s = r.source.as_ref()?;
                let hit = same(&s.device, tx_device) && same(&s.channel, tx_channel);
                hit.then(|| chan::on(&dev.name, r.channel, &r.label))
            })
        })
        .collect()
}

/// Subscriptions of `rx` to devices that are not transmitters in the grid
/// (offline, or not read yet): (RX channel `n · label`, source text, its
/// number not known: `device ? · label`).
pub fn elsewhere(grid: &Grid, rx: &Rx) -> Vec<(String, String)> {
    rx.channels
        .iter()
        .filter_map(|r| {
            let s = r.source.as_ref()?;
            let known = grid.tx.iter().any(|t| {
                same(&t.device, &s.device) && t.channels.iter().any(|c| same(c, &s.channel))
            });
            (!known).then(|| {
                (
                    chan::channel(r.channel, &r.label),
                    chan::unnumbered(&s.device, &s.channel),
                )
            })
        })
        .collect()
}

/// A subscription that is not receiving: which RX channel, from where,
/// and Dante's status for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// `device n · label` of the RX channel.
    pub rx: String,
    /// `device n · label` it asks for (`?` for a number not known).
    pub source: String,
    /// Dante's status text, such as "No more unicast flows (Tx)".
    pub status: String,
    pub kind: Kind,
}

/// Why a subscription does not receive, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Dante reports an error, such as no free flow on the transmitter:
    /// the alarm.
    Failing,
    /// The source device is on the network, but the channel is not found
    /// or the flow is not up yet.
    Unresolved,
    /// The source device is not on the network (switched off, on
    /// purpose or not): no error.
    Offline,
}

impl Kind {
    pub fn class(self) -> &'static str {
        match self {
            Kind::Failing => "problem err",
            Kind::Unresolved => "problem warn",
            Kind::Offline => "problem off",
        }
    }
}

/// A receiver's count for its row header: (failing, unresolved) among its
/// subscriptions; a source that is off the network counts in neither.
pub fn trouble(d: &Devices, rx: &Rx) -> (usize, usize) {
    let online = |name: &str| d.devices.iter().any(|x| same(&x.name, name));
    rx.channels
        .iter()
        .filter(|r| r.source.is_some() && !r.receiving())
        .fold((0, 0), |(f, u), r| {
            if r.state.as_deref() == Some("error") {
                (f + 1, u)
            } else if r.source.as_ref().is_some_and(|s| online(&s.device)) {
                (f, u + 1)
            } else {
                (f, u)
            }
        })
}

/// The one-line count of [`problems`]: (failing, unresolved, offline).
pub fn tally(p: &[Problem]) -> (usize, usize, usize) {
    let n = |k| p.iter().filter(|x| x.kind == k).count();
    (n(Kind::Failing), n(Kind::Unresolved), n(Kind::Offline))
}

/// Every subscription of the read devices that is not receiving, worst
/// kind first, then by receiver in the server's order.
pub fn problems(d: &Devices) -> Vec<Problem> {
    let online = |name: &str| d.devices.iter().any(|x| same(&x.name, name));
    let ix = chan::Index::of(d);
    let ix = &ix;
    let mut out: Vec<Problem> = d
        .devices
        .iter()
        .filter_map(|dev| dev.channels.as_ref().map(|c| (dev, c)))
        .flat_map(|(dev, c)| {
            c.rx.iter().filter_map(move |r| {
                let s = r.source.as_ref()?;
                (!r.receiving()).then(|| Problem {
                    rx: chan::on(&dev.name, r.channel, &r.label),
                    source: ix.source(s),
                    status: r.status.clone().unwrap_or_else(|| "no status".into()),
                    kind: if r.state.as_deref() == Some("error") {
                        Kind::Failing
                    } else if online(&s.device) {
                        Kind::Unresolved
                    } else {
                        Kind::Offline
                    },
                })
            })
        })
        .collect();
    out.sort_by_key(|p| p.kind);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_routing_point_names_the_window_the_map_colours_by() {
        // #123: the state follows the Map's window, so its words do too.
        let (class, words) = point(Cell::Ok(1), Some(Late::Many(State::Bad)), map::Span::H6);
        assert_eq!(class, "cell err");
        assert!(
            words.contains("late packets in the last 6 hours"),
            "{words}"
        );
        let (_, words) = point(Cell::Ok(1), Some(Late::Many(State::Bad)), map::Span::H1);
        assert!(words.contains("late packets in the last hour"), "{words}");
    }

    use super::*;
    use dcontroller_api::{Channels, LinkSummary, Source, TxChannel};

    #[test]
    fn a_device_cross_point_takes_the_worse_of_now_and_the_connections_last_hour() {
        let link = |from: &str, to: &str, late_1h, late_6h| LinkSummary {
            from: from.into(),
            to: to.into(),
            latency_us: 4000,
            peak_us: 800,
            late_1h,
            late_6h,
            ..LinkSummary::default()
        };
        let links = Links {
            links: vec![
                link("Desk", "amp", 1200, 1200),
                link("desk", "rec", 0, 3000),
                link("desk", "pa", 0, 0),
            ],
            ..Links::default()
        };
        let states = link_states(Some(&links), map::Span::H1);
        // Names compare case aside, as Dante's do.
        assert_eq!(
            link_of(&states, "DESK", "Amp"),
            Some(Late::Many(State::Bad))
        );
        // Late earlier than the hour is no colour in the hour (#142).
        assert_eq!(link_of(&states, "desk", "rec"), Some(Late::None));
        let day = link_states(Some(&links), map::Span::H6);
        assert_eq!(link_of(&day, "desk", "rec"), Some(Late::Many(State::Bad)));
        assert_eq!(link_of(&states, "desk", "pa"), Some(Late::None));
        assert_eq!(link_of(&states, "desk", "none"), None);
        assert!(link_states(None, map::Span::H1).is_empty());

        // All receiving now, late packets in the last hour: red, in words.
        assert_eq!(
            point(Cell::Ok(2), Some(Late::Many(State::Bad)), map::Span::H1),
            (
                "cell err",
                "2 subscriptions, all receiving · late packets in the last hour · click: this connection on the Map"
                    .to_owned()
            )
        );
        // Amber as on the Map (#345: from the second late packet a minute).
        let (class, words) = point(Cell::Ok(1), Some(Late::Many(State::Warn)), map::Span::H1);
        assert_eq!(class, "cell warn");
        assert!(words.contains("late packets in the last hour"), "{words}");
        assert_eq!(
            point(Cell::Ok(1), Some(Late::None), map::Span::H1),
            (
                "cell ok",
                "1 subscription, receiving · no late packets · click: this connection on the Map"
                    .to_owned()
            )
        );
        // Too few for a colour, and any number of them accepted (#351), are
        // said: never "no late packets" over some.
        for (late, words) in [
            (Late::Few, " · few late packets in the last hour · "),
            (
                Late::Accepted,
                " · late packets in the last hour, accepted · ",
            ),
        ] {
            let (class, said) = point(Cell::Ok(1), Some(late), map::Span::H1);
            assert_eq!(class, "cell ok");
            assert!(said.contains(words), "{said}");
        }
        let one = |n, accepted| {
            let mut l = link("a", "b", n, n);
            l.late_accepted = accepted;
            Late::of(&l, map::Span::H1)
        };
        assert_eq!(one(0, true), Late::None);
        assert_eq!(one(60, false), Late::Few);
        assert_eq!(one(61, false), Late::Many(State::Warn));
        assert_eq!(one(9999, true), Late::Accepted);
        // Not measured is no fault.
        let (class, words) = point(Cell::Ok(1), None, map::Span::H1);
        assert_eq!(class, "cell ok");
        assert!(words.contains("latency not measured"), "{words}");
        // What the receiver reports now is never made better by a clean hour.
        assert_eq!(
            point(Cell::Err { n: 2, bad: 1 }, Some(Late::None), map::Span::H1).0,
            "cell err"
        );
        let (class, words) = point(Cell::Warn { n: 2, bad: 1 }, Some(Late::None), map::Span::H1);
        assert_eq!(class, "cell warn");
        assert!(
            words.starts_with("1 of 2 subscriptions not receiving"),
            "{words}"
        );
        assert_eq!(
            point(
                Cell::Warn { n: 2, bad: 1 },
                Some(Late::Many(State::Bad)),
                map::Span::H1
            )
            .0,
            "cell err"
        );
        assert!(
            point(Cell::Warn { n: 1, bad: 1 }, None, map::Span::H1)
                .1
                .starts_with("1 subscription, not receiving · "),
        );
        // No subscription: an empty cell with nothing to say.
        assert_eq!(
            point(Cell::Empty, Some(Late::Many(State::Bad)), map::Span::H1),
            ("cell", String::new())
        );
    }

    fn rx(label: &str, src: Option<(&str, &str)>, status: &str) -> RxChannel {
        RxChannel {
            channel: 1,
            label: label.into(),
            source: src.map(|(c, d)| Source {
                channel: c.into(),
                device: d.into(),
            }),
            status: src.map(|_| status.to_string()),
            state: src.map(|_| {
                if status == "receiving" {
                    "connected"
                } else {
                    "pending"
                }
                .to_string()
            }),
        }
    }

    fn device(name: &str, tx: &[&str], rx: Vec<RxChannel>) -> Device {
        Device {
            name: name.into(),
            channels: Some(Channels {
                tx: tx
                    .iter()
                    .enumerate()
                    .map(|(i, l)| TxChannel {
                        channel: i as u16 + 1,
                        label: l.to_string(),
                    })
                    .collect(),
                // Numbered from 1, as the devices number them.
                rx: rx
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut r)| {
                        r.channel = i as u16 + 1;
                        r
                    })
                    .collect(),
            }),
            ..Device::default()
        }
    }

    fn site() -> Devices {
        Devices {
            started_at: 0,
            absent: Vec::new(),
            same_names: Vec::new(),
            renamed: Vec::new(),
            enabled: true,
            interface: Some("eth1".into()),
            error: None,
            devices: vec![
                device("desk", &["Mix L", "Mix R"], vec![]),
                device(
                    "stage",
                    &[],
                    vec![
                        rx("In 1", Some(("Mix L", "desk")), "receiving"),
                        rx("In 2", Some(("mix r", "DESK")), "unresolved"),
                        rx("In 3", None, ""),
                        rx("In 4", Some(("Vox", "gone")), "unresolved"),
                    ],
                ),
                Device {
                    name: "unread".into(),
                    ..Device::default()
                },
            ],
        }
    }

    #[test]
    fn problems_list_subscriptions_not_receiving_errors_first() {
        let mut d = site();
        let mut flows = rx("In 9", Some(("Mix R", "desk")), "x");
        flows.status = Some("No more unicast flows (Tx)".into());
        flows.state = Some("error".into());
        d.devices.push(device("iem", &[], vec![flows]));
        let p = problems(&d);
        assert_eq!(
            p,
            vec![
                Problem {
                    rx: "iem 1 · In 9".into(),
                    source: "desk 2 · Mix R".into(),
                    status: "No more unicast flows (Tx)".into(),
                    kind: Kind::Failing,
                },
                Problem {
                    rx: "stage 2 · In 2".into(),
                    source: "DESK 2 · mix r".into(),
                    status: "unresolved".into(),
                    kind: Kind::Unresolved,
                },
                // "gone" is not on the network: offline, no error.
                Problem {
                    rx: "stage 4 · In 4".into(),
                    source: "gone ? · Vox".into(),
                    status: "unresolved".into(),
                    kind: Kind::Offline,
                },
            ]
        );
        assert_eq!(tally(&p), (1, 1, 1));
        // Receiving and unsubscribed channels are no problem.
        assert!(
            p.iter()
                .all(|x| !x.rx.ends_with("In 1") && !x.rx.ends_with("In 3"))
        );
    }

    #[test]
    fn grid_takes_read_devices_with_channels_only() {
        let g = Grid::of(&site());
        assert_eq!(
            g.tx,
            vec![Tx {
                device: "desk".into(),
                channels: vec!["Mix L".into(), "Mix R".into()],
                numbers: vec![1, 2],
            }]
        );
        assert_eq!(g.rx.len(), 1);
        assert_eq!(g.rx[0].device, "stage");
        assert_eq!(g.rx[0].channels.len(), 4);
    }

    #[test]
    fn device_cell_counts_subscriptions_case_aside_and_flags_not_receiving() {
        let g = Grid::of(&site());
        let c = cell(&g.rx[0].channels, "desk", None);
        assert_eq!(c, Cell::Warn { n: 2, bad: 1 });
        assert_eq!(c.count(), 2);
        assert_eq!(c.class(), "cell warn");
        assert_eq!(cell(&g.rx[0].channels, "nobody", None), Cell::Empty);
    }

    #[test]
    fn a_failing_subscription_makes_the_cross_point_red() {
        let mut f = rx("Vox", Some(("Mix L", "desk")), "No more flows (Tx)");
        f.state = Some("error".into());
        let ok = rx("Vox 2", Some(("Mix R", "desk")), "receiving");
        let c = cell(&[f.clone(), ok.clone()], "desk", None);
        assert_eq!(c, Cell::Err { n: 2, bad: 1 });
        assert_eq!(c.class(), "cell err");
        assert_eq!(c.count(), 2);
        // Only a not-yet-resolved one stays amber.
        let pending = rx("Vox 3", Some(("Mix L", "desk")), "Unresolved");
        assert_eq!(cell(&[pending, ok], "desk", None).class(), "cell warn");
    }

    #[test]
    fn a_receiver_header_counts_failing_and_unresolved_but_not_offline_sources() {
        let mut f = rx("A", Some(("Mix L", "desk")), "No more flows (Tx)");
        f.state = Some("error".into());
        let r = Rx {
            device: "stage".into(),
            channels: vec![
                f,
                rx("B", Some(("Nowhere", "desk")), "Unresolved"),
                rx("C", Some(("Mic", "switched-off")), "Unresolved"),
                rx("D", Some(("Mix R", "desk")), "receiving"),
                rx("E", None, ""),
            ],
        };
        let d = Devices {
            devices: vec![device("desk", &["Mix L", "Mix R"], vec![])],
            ..Devices::default()
        };
        assert_eq!(trouble(&d, &r), (1, 1));
    }

    #[test]
    fn an_rx_channel_s_source_is_found_in_the_grid_case_aside() {
        let g = Grid::of(&site());
        let r = rx("Vox", Some(("MIX R", "Desk")), "receiving");
        assert_eq!(source_of(&g, &r), Some(("desk".into(), 2)));
        assert_eq!(
            source_of(&g, &rx("Vox", Some(("Nowhere", "desk")), "x")),
            None
        );
        assert_eq!(source_of(&g, &rx("Vox", None, "")), None);
    }

    #[test]
    fn the_crosshair_lights_row_column_and_both_names() {
        let c = crosshair("band/Hand1 Mic", "mics/HAND 1 01");
        assert!(c.contains(r#"td.cell[data-rx="band/Hand1 Mic"]"#), "{c}");
        assert!(c.contains(r#"td.cell[data-tx="mics/HAND 1 01"]"#));
        assert!(c.contains(r#"th[data-testid="rx-device"][data-name="band"]"#));
        assert!(c.contains(r#"th[data-testid="tx-device"][data-name="mics"]"#));
        assert!(c.contains(r#"th[data-testid="rx-channel-head"][data-name="band/Hand1 Mic"]"#));
        assert!(c.contains(r#"th[data-testid="tx-channel-head"][data-name="mics/HAND 1 01"]"#));
        assert!(c.ends_with("{ background-image: linear-gradient(var(--hl), var(--hl)); }"));
        // Device level: no channel headers; a quote in a name stays inside the value.
        let d = crosshair("st\"age", "desk");
        assert!(!d.contains("channel-head"));
        assert!(d.contains(r#"[data-rx="st\"age"]"#), "{d}");
    }

    #[test]
    fn channel_cells_match_one_tx_channel() {
        let g = Grid::of(&site());
        let ch = &g.rx[0].channels;
        assert_eq!(cell(&ch[0..1], "desk", Some("Mix L")), Cell::Ok(1));
        assert_eq!(cell(&ch[0..1], "desk", Some("Mix R")), Cell::Empty);
        assert_eq!(
            cell(&ch[1..2], "desk", Some("Mix R")),
            Cell::Warn { n: 1, bad: 1 }
        );
        assert_eq!(cell(&ch[2..3], "desk", None), Cell::Empty);
        assert_eq!(cell(ch, "desk", Some("Mix L")), Cell::Ok(1));
        assert_eq!(Cell::Ok(1).class(), "cell ok");
        assert_eq!(Cell::Empty.class(), "cell");
    }

    #[test]
    fn affected_lists_the_receivers_naming_a_tx_channel() {
        let d = site();
        assert_eq!(
            affected(&d, "desk", "Mix L"),
            vec!["stage 1 · In 1".to_string()]
        );
        assert_eq!(
            affected(&d, "DESK", "MIX R"),
            vec!["stage 2 · In 2".to_string()]
        );
        assert!(affected(&d, "desk", "Talkback").is_empty());
        assert!(affected(&d, "nobody", "Mix L").is_empty());
    }

    #[test]
    fn subscriptions_to_unknown_transmitters_are_listed_apart() {
        let g = Grid::of(&site());
        assert_eq!(
            elsewhere(&g, &g.rx[0]),
            vec![("4 · In 4".to_string(), "gone ? · Vox".to_string())]
        );
    }

    #[test]
    fn the_search_keeps_channels_by_number_or_name_and_devices_by_name() {
        let g = Grid::of(&site());
        // Nothing asked: all of it, nothing forced open.
        assert_eq!(g.find("  ").grid, g);
        assert!(g.find("").open_tx.is_empty());
        // A number: that channel on each side, its device shown open.
        let f = g.find("2");
        assert_eq!(f.grid.tx[0].channels, vec!["Mix R".to_string()]);
        assert_eq!(f.grid.tx[0].numbers, vec![2]);
        assert_eq!(
            f.grid.rx[0]
                .channels
                .iter()
                .map(|c| c.channel)
                .collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(f.open_tx, vec!["desk".to_string()]);
        assert_eq!(f.open_rx, vec!["stage".to_string()]);
        // A name, case aside; the side with no answer stays whole, so the
        // found source can still be routed to any receiver.
        let f = g.find("mix l");
        assert_eq!(f.grid.tx[0].numbers, vec![1]);
        assert_eq!(f.grid.rx, g.rx);
        assert!(f.open_rx.is_empty());
        // A device's name keeps it whole and as the user left it.
        let f = g.find("STAGE");
        assert_eq!(f.grid.rx[0].channels.len(), 4);
        assert!(f.open_rx.is_empty());
        assert_eq!(f.grid.tx, g.tx);
        // Digits name a device only as a word of its name.
        let mut d = site();
        d.devices[0].name = "desk 2".into();
        d.devices.push(device("desk12", &["A", "B", "C"], vec![]));
        let g2 = Grid::of(&d);
        let f = g2.find("2");
        let desk = f.grid.tx.iter().find(|t| t.device == "desk 2").unwrap();
        assert_eq!(desk.channels.len(), 2, "named: whole");
        let other = f.grid.tx.iter().find(|t| t.device == "desk12").unwrap();
        assert_eq!(other.numbers, vec![2], "not named by 12: channel 2 only");
        assert_eq!(g.find("nothing like it").grid, Grid::default());
    }
}
