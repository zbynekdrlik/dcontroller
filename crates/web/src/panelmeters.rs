//! The live channel meters in the panel under the Map (#221, owner
//! 9.12.2026: "preco metters nemozem vidiet … v mape", mockup v2): a chosen
//! Dante line (receiver ← source) shows the channels it carries, the
//! source's TX beside the receiver's RX; a chosen Dante box all its
//! channels; a bridge's way the bridge's side it carries. Live bars, no
//! chart, from the meters API the Meters page and the matrix read
//! (`/api/levels`, `mtr.rs`), asked only while the Map shows a choice.
//!
//! [`columns`] (what to show) and [`level`] (a row's level) are pure and
//! tested on the host; [`provide`] polls, [`PanelMeters`] draws.

use std::collections::HashMap;

use dcontroller_api::{ChannelLevel, Devices, MeterReport, chan};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::map::Sel;
use crate::mappage::MapCtl;
use crate::{Ctl, mtr};

/// One channel of a column: its number (`None`: a source channel whose
/// number is not known) and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chan {
    pub number: Option<u16>,
    pub label: String,
}

impl Chan {
    /// As every page writes a channel (#176): `1 · Mix L`, `? · Mix L`.
    pub fn text(&self) -> String {
        match self.number {
            Some(n) => chan::channel(n, &self.label),
            None => format!("? \u{b7} {}", self.label),
        }
    }
}

/// One column of meters: a device's TX (sends) or RX (receives) channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub device: String,
    pub tx: bool,
    /// The device is listed with channels: its levels can be read.
    pub listed: bool,
    pub chans: Vec<Chan>,
}

impl Column {
    pub fn title(&self) -> String {
        let way = if self.tx { "sends" } else { "receives" };
        format!("{} \u{b7} {way}", self.device)
    }
}

/// The columns of meters for what is chosen, empty for a choice with no
/// Dante channels (a video line, a rig service, a leg, an ASIO side, a
/// device not on the network). A line: the receiver's RX channels
/// subscribed to the source, each beside the source's TX channel it takes,
/// in one order; a box: all its TX, then all its RX; a bridge's way: the
/// bridge's TX into Dante, its RX out of it.
pub fn columns(sel: &Sel, d: &Devices) -> Vec<Column> {
    let find = |name: &str| d.devices.iter().find(|x| x.name.eq_ignore_ascii_case(name));
    let listed = |name: &str| find(name).and_then(|x| x.channels.as_ref()).is_some();
    let side = |name: &str, tx: bool| -> Column {
        let dev = find(name);
        let chans = dev
            .and_then(|x| x.channels.as_ref())
            .map(|c| {
                if tx {
                    c.tx.iter()
                        .map(|t| Chan {
                            number: Some(t.channel),
                            label: t.label.clone(),
                        })
                        .collect()
                } else {
                    c.rx.iter()
                        .map(|r| Chan {
                            number: Some(r.channel),
                            label: r.label.clone(),
                        })
                        .collect()
                }
            })
            .unwrap_or_default();
        Column {
            device: dev.map_or_else(|| name.to_owned(), |x| x.name.clone()),
            tx,
            listed: listed(name),
            chans,
        }
    };
    let cols = match sel {
        Sel::Link { from, to } => {
            // The source's TX channel by its name, as `chan::source_in`
            // numbers it (the first of two same names).
            let source_tx = find(from).and_then(|x| x.channels.as_ref());
            let number = |label: &str| {
                source_tx
                    .and_then(|c| c.tx.iter().find(|t| t.label.eq_ignore_ascii_case(label)))
                    .map(|t| t.channel)
            };
            let pairs: Vec<(Chan, Chan)> = find(to)
                .and_then(|x| x.channels.as_ref())
                .map(|c| {
                    c.rx.iter()
                        .filter_map(|r| {
                            let s = r.source.as_ref()?;
                            s.device.eq_ignore_ascii_case(from).then(|| {
                                (
                                    Chan {
                                        number: number(&s.channel),
                                        label: s.channel.clone(),
                                    },
                                    Chan {
                                        number: Some(r.channel),
                                        label: r.label.clone(),
                                    },
                                )
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if pairs.is_empty() {
                return Vec::new();
            }
            let name = |n: &str| find(n).map_or_else(|| n.to_owned(), |x| x.name.clone());
            let (tx, rx): (Vec<Chan>, Vec<Chan>) = pairs.into_iter().unzip();
            vec![
                Column {
                    device: name(from),
                    tx: true,
                    listed: listed(from),
                    chans: tx,
                },
                Column {
                    device: name(to),
                    tx: false,
                    listed: listed(to),
                    chans: rx,
                },
            ]
        }
        Sel::Device { name } if listed(name) => vec![side(name, true), side(name, false)],
        Sel::Bridge { device, to_dante } if listed(device) => vec![side(device, *to_dante)],
        _ => Vec::new(),
    };
    cols.into_iter().filter(|c| !c.chans.is_empty()).collect()
}

/// The devices to read for `cols`: the listed ones, each once, case aside.
pub fn to_read(cols: &[Column]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in cols.iter().filter(|c| c.listed) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&c.device)) {
            out.push(c.device.clone());
        }
    }
    out
}

/// Channel `ch`'s level in column `col` from the reports (by device name,
/// lower case): by its number, else by its name; `None` before the first
/// frame or for a channel the frames do not carry.
pub fn level<'a>(
    reports: &'a HashMap<String, MeterReport>,
    col: &Column,
    ch: &Chan,
) -> Option<&'a ChannelLevel> {
    let r = reports
        .get(&col.device.to_ascii_lowercase())
        .filter(|r| r.frames > 0)?;
    let list = if col.tx { &r.tx } else { &r.rx };
    match ch.number {
        Some(n) => list.iter().find(|l| l.channel == n),
        None => list
            .iter()
            .find(|l| l.label.eq_ignore_ascii_case(&ch.label)),
    }
}

/// The levels the panel shows, by device name (lower case), and whether a
/// read runs.
#[derive(Clone, Copy)]
pub struct PanelLevels {
    pub reports: RwSignal<HashMap<String, MeterReport>>,
    busy: RwSignal<bool>,
}

/// Puts the context in place and reads the levels of `want()` (the devices
/// the open choice shows; empty: nothing chosen, not the Map, or no Dante
/// channels) every [`crate::MTR_POLL`], one read at a time. An answer for
/// devices no longer wanted is dropped.
pub fn provide(want: impl Fn() -> Vec<String> + Copy + Send + Sync + 'static) {
    let p = PanelLevels {
        reports: RwSignal::new(HashMap::new()),
        busy: RwSignal::new(false),
    };
    provide_context(p);
    let poll = move || {
        let names = want();
        if names.is_empty() {
            if p.reports.with_untracked(|r| !r.is_empty()) {
                p.reports.set(HashMap::new());
            }
            return;
        }
        if p.busy.get_untracked() {
            return;
        }
        p.busy.set(true);
        spawn_local(async move {
            match crate::fetch_levels(&names).await {
                Ok(r) if want() == names => p.reports.set(
                    r.into_iter()
                        .map(|m| (m.device.to_ascii_lowercase(), m))
                        .collect(),
                ),
                Ok(_) => {}
                Err(e) => leptos::logging::log!("panel levels: {e}"),
            }
            p.busy.set(false);
        });
    };
    let _ = set_interval_with_handle(poll, crate::MTR_POLL);
}

/// The devices the open choice's meters read: `chosen` while the Map
/// shows, empty otherwise.
pub fn wanted(chosen: Option<&Sel>, d: Option<&Devices>) -> Vec<String> {
    match (chosen, d) {
        (Some(sel), Some(d)) => to_read(&columns(sel, d)),
        _ => Vec::new(),
    }
}

/// One row: the channel, its bar and its level.
fn row(p: PanelLevels, col: Column, ch: Chan) -> impl IntoView {
    let (c1, c2, c3) = (col.clone(), col.clone(), col);
    let (k1, k2, k3) = (ch.clone(), ch.clone(), ch.clone());
    let class = move || {
        p.reports
            .with(|r| level(r, &c1, &k1).map_or("meter none", mtr::class))
    };
    let style = move || {
        p.reports
            .with(|r| format!("width: {:.1}%", level(r, &c2, &k2).map_or(0.0, mtr::fill)))
    };
    let text = move || {
        p.reports
            .with(|r| level(r, &c3, &k3).map_or_else(|| "–".to_owned(), mtr::text))
    };
    let label = ch.text();
    let hover = label.clone();
    view! {
        <div class="mrow" data-testid="map-meter" data-channel=ch.number.map(|n| n.to_string())>
            <span class="mlabel" title=hover>{label}</span>
            <span class="mbar"><span class=class style=style></span></span>
            <span class="mval" data-testid="map-meter-value">{text}</span>
        </div>
    }
}

/// One column: its head (the device and its way, "no meters" when it
/// sends none) and its rows.
fn column(p: PanelLevels, col: Column) -> impl IntoView {
    let key = col.device.to_ascii_lowercase();
    let none = move || p.reports.with(|r| mtr::no_meters(r.get(&key)));
    let id = if col.tx {
        "map-meters-tx"
    } else {
        "map-meters-rx"
    };
    let rows = col
        .chans
        .iter()
        .cloned()
        .map(|ch| row(p, col.clone(), ch))
        .collect_view();
    view! {
        <div class="meters" data-testid=id data-device=col.device.clone()>
            <h3>{col.title()}
                {move || none().then(|| view! {
                    <span class="chip nometer" data-testid="map-meters-none"
                        title="This device sends no meters: its bars show no level">"no meters"</span>
                })}
            </h3>
            {rows}
        </div>
    }
}

/// The meters part of the panel (#221): under the chart, for what was
/// chosen (never for the "worst now" line shown while nothing is chosen).
#[component]
pub fn PanelMeters(shown: Memo<Option<Sel>>) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let m = expect_context::<MapCtl>();
    let p = expect_context::<PanelLevels>();
    // The columns change only with the choice or the device list.
    let cols = Memo::new(move |_| {
        let chosen = m.chosen.get()?;
        let sel = shown.get().filter(|s| s.same(&chosen))?;
        ctl.devices.with(|d| match d {
            Some(Ok(d)) => Some(columns(&sel, d)),
            _ => None,
        })
    });
    move || {
        let cols = cols.get().unwrap_or_default();
        (!cols.is_empty()).then(|| {
            view! {
                <div class="meter-cols map-meters" data-testid="map-meters">
                    {cols.into_iter().map(|c| column(p, c)).collect_view()}
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::{Channels, Device, RxChannel, Source, TxChannel};

    fn dev(name: &str, tx: &[&str], rx: &[(&str, Option<(&str, &str)>)]) -> Device {
        Device {
            name: name.into(),
            channels: Some(Channels {
                tx: tx
                    .iter()
                    .enumerate()
                    .map(|(i, l)| TxChannel {
                        channel: i as u16 + 1,
                        label: (*l).into(),
                    })
                    .collect(),
                rx: rx
                    .iter()
                    .enumerate()
                    .map(|(i, (l, s))| RxChannel {
                        channel: i as u16 + 1,
                        label: (*l).into(),
                        source: s.map(|(c, d)| Source {
                            channel: c.into(),
                            device: d.into(),
                        }),
                        ..RxChannel::default()
                    })
                    .collect(),
            }),
            ..Device::default()
        }
    }

    fn rig() -> Devices {
        Devices {
            devices: vec![
                dev("wireless-mics", &["HAND 1 mic", "PETKA mic", "Spare"], &[]),
                dev(
                    "iem-mixer",
                    &["Mix"],
                    &[
                        ("Talk", Some(("Talk", "stage-box"))),
                        ("HAND 1", Some(("HAND 1 mic", "wireless-mics"))),
                        ("PETKA", Some(("petka MIC", "WIRELESS-MICS"))),
                        ("Old", Some(("Gone mic", "wireless-mics"))),
                        ("Free", None),
                    ],
                ),
                dev(
                    "self",
                    &["Mix L", "Mix R"],
                    &[("Stage L", Some(("Mix L", "self"))), ("Stage R", None)],
                ),
                dev("bridge", &["To Dante 1"], &[("From Dante 1", None)]),
            ],
            ..Devices::default()
        }
    }

    fn chans(c: &Column) -> Vec<String> {
        c.chans.iter().map(Chan::text).collect()
    }

    #[test]
    fn a_line_shows_the_channels_it_carries_the_source_beside_the_receiver() {
        let d = rig();
        let line = Sel::Link {
            from: "wireless-mics".into(),
            to: "iem-mixer".into(),
        };
        let cols = columns(&line, &d);
        assert_eq!(cols.len(), 2);
        let (tx, rx) = (&cols[0], &cols[1]);
        assert_eq!(
            (tx.device.as_str(), tx.tx, tx.title().as_str()),
            ("wireless-mics", true, "wireless-mics · sends")
        );
        assert_eq!(
            (rx.device.as_str(), rx.tx, rx.title().as_str()),
            ("iem-mixer", false, "iem-mixer · receives")
        );
        // Only the RX channels subscribed to this source (its name case
        // aside), each beside the TX channel it takes, in one order; a
        // label the source no longer has keeps its name with no number.
        assert_eq!(
            chans(tx),
            ["1 · HAND 1 mic", "2 · petka MIC", "? · Gone mic"]
        );
        assert_eq!(chans(rx), ["2 · HAND 1", "3 · PETKA", "4 · Old"]);
        assert_eq!(to_read(&cols), ["wireless-mics", "iem-mixer"]);
        // A device that receives its own channels: one device to read.
        let own = columns(
            &Sel::Link {
                from: "self".into(),
                to: "self".into(),
            },
            &d,
        );
        assert_eq!(chans(&own[0]), ["1 · Mix L"]);
        assert_eq!(chans(&own[1]), ["1 · Stage L"]);
        assert_eq!(to_read(&own), ["self"]);
    }

    #[test]
    fn a_source_not_listed_is_shown_by_name_and_not_read() {
        let d = rig();
        let cols = columns(
            &Sel::Link {
                from: "stage-box".into(),
                to: "iem-mixer".into(),
            },
            &d,
        );
        assert_eq!(chans(&cols[0]), ["? · Talk"]);
        assert!(!cols[0].listed && cols[1].listed);
        assert_eq!(to_read(&cols), ["iem-mixer"]);
        // A line the receiver no longer has (unsubscribed): nothing.
        let gone = Sel::Link {
            from: "bridge".into(),
            to: "iem-mixer".into(),
        };
        assert!(columns(&gone, &d).is_empty());
    }

    #[test]
    fn a_box_shows_all_its_channels_and_a_bridge_way_its_side() {
        let d = rig();
        let cols = columns(
            &Sel::Device {
                name: "IEM-MIXER".into(),
            },
            &d,
        );
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].device, "iem-mixer");
        assert_eq!(chans(&cols[0]), ["1 · Mix"]);
        assert_eq!(cols[1].chans.len(), 5);
        // A box with no RX: its TX only.
        let mics = columns(
            &Sel::Device {
                name: "wireless-mics".into(),
            },
            &d,
        );
        assert_eq!(mics.len(), 1);
        assert!(mics[0].tx);
        let way = |to_dante| {
            columns(
                &Sel::Bridge {
                    device: "bridge".into(),
                    to_dante,
                },
                &d,
            )
        };
        assert_eq!(chans(&way(true)[0]), ["1 · To Dante 1"]);
        assert_eq!(chans(&way(false)[0]), ["1 · From Dante 1"]);
        assert!(!way(false)[0].tx);
    }

    #[test]
    fn choices_with_no_dante_channels_show_no_meters() {
        let d = rig();
        for sel in [
            Sel::Device {
                name: "cam2".into(),
            },
            Sel::Video { id: "x".into() },
            Sel::Service { id: "h:80".into() },
            Sel::Leg {
                service: "h:80".into(),
                id: "l".into(),
            },
            Sel::Asio {
                device: "bridge".into(),
            },
            Sel::Bridge {
                device: "nobody".into(),
                to_dante: true,
            },
        ] {
            assert!(columns(&sel, &d).is_empty(), "{sel:?}");
        }
        assert!(wanted(None, Some(&d)).is_empty());
        assert!(
            wanted(
                Some(&Sel::Device {
                    name: "self".into()
                }),
                None
            )
            .is_empty()
        );
        assert_eq!(
            wanted(
                Some(&Sel::Device {
                    name: "self".into()
                }),
                Some(&d)
            ),
            ["self"]
        );
    }

    #[test]
    fn a_row_takes_its_level_by_number_else_by_name_once_frames_come() {
        let lvl = |channel: u16, label: &str, dbfs: f32| ChannelLevel {
            channel,
            label: label.into(),
            dbfs: Some(dbfs),
            clip: false,
            muted: false,
        };
        let mut reports = HashMap::new();
        reports.insert(
            "wireless-mics".to_owned(),
            MeterReport {
                device: "wireless-mics".into(),
                frames: 4,
                tx: vec![lvl(1, "HAND 1 mic", -18.0), lvl(2, "PETKA mic", -27.0)],
                ..MeterReport::default()
            },
        );
        reports.insert(
            "iem-mixer".to_owned(),
            MeterReport {
                device: "iem-mixer".into(),
                frames: 0,
                rx: vec![lvl(2, "HAND 1", -18.0)],
                ..MeterReport::default()
            },
        );
        let cols = columns(
            &Sel::Link {
                from: "wireless-mics".into(),
                to: "iem-mixer".into(),
            },
            &rig(),
        );
        let got = |c: &Column, i: usize| level(&reports, c, &c.chans[i]).and_then(|l| l.dbfs);
        assert_eq!(got(&cols[0], 0), Some(-18.0));
        // By its name (case aside) while its number is not known.
        let by_name = Column {
            chans: vec![Chan {
                number: None,
                label: "petka MIC".into(),
            }],
            ..cols[0].clone()
        };
        assert_eq!(got(&by_name, 0), Some(-27.0));
        // A channel the frames do not carry, and a device with no frame yet.
        assert_eq!(got(&cols[0], 2), None);
        assert_eq!(got(&cols[1], 0), None);
    }
}
