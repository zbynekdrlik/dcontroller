//! The switch ports on the Network page (#215), pure: figures in words,
//! what a port's "connected" cell says, the order of switches and ports,
//! the states that colour them and the port chart's data. Red is only for
//! FCS errors or drops in the range; load is a neutral bar (owner, mockup
//! v1 approved 9.12.2026).

use dcontroller_api::switch::{NetDevice, Port, PortHistory, Switch, Switches};
use serde::Serialize;

/// The range picker: 5 min, 1 h, 3 h, 6 h, 7 d (seconds).
pub const RANGES: &[(&str, i64)] = &[
    ("5 min", 300),
    ("1 h", 3600),
    ("3 h", 3 * 3600),
    ("6 h", 6 * 3600),
    ("7 d", 7 * 24 * 3600),
];

/// A range's words, for a header ("Peak 1 h").
pub fn range_word(secs: i64) -> &'static str {
    RANGES
        .iter()
        .find(|(_, s)| *s == secs)
        .map_or("1 h", |(w, _)| w)
}

/// A bit rate in words: "1.54 Gbit/s", "288 Mbit/s", "1.6 Mbit/s", by
/// what it rounds to (9.998 Mbit/s reads "10 Mbit/s", never "10.0").
pub fn rate(bps: u64) -> String {
    let b = bps as f64;
    let mbit = b / 1e6;
    if b >= 999.5e6 {
        format!("{:.2} Gbit/s", b / 1e9)
    } else if mbit >= 9.95 {
        format!("{mbit:.0} Mbit/s")
    } else if mbit >= 0.0995 {
        format!("{mbit:.1} Mbit/s")
    } else if bps == 0 {
        "0".to_owned()
    } else {
        format!("{:.0} kbit/s", (b / 1e3).max(1.0))
    }
}

/// A link speed in short: 10G, 2.5G, 1G, 100M; "–" with no link.
pub fn speed(mbit: u32) -> String {
    match mbit {
        0 => "–".to_owned(),
        m if m >= 1000 && m % 1000 == 0 => format!("{}G", m / 1000),
        m if m >= 1000 => format!("{}G", f64::from(m) / 1000.0),
        m => format!("{m}M"),
    }
}

/// A link speed in full: "10 Gbit/s", "2.5 Gbit/s", "100 Mbit/s".
pub fn speed_long(mbit: u32) -> String {
    match mbit {
        0 => "no link".to_owned(),
        m if m >= 1000 => format!("{} Gbit/s", f64::from(m) / 1000.0),
        m => format!("{m} Mbit/s"),
    }
}

/// A rate as a share of a link, percent.
pub fn share(bps: u64, mbit: u32) -> Option<f64> {
    (mbit > 0).then(|| bps as f64 / (f64::from(mbit) * 1e6) * 100.0)
}

/// Whether a port had FCS errors or drops in the range: the only red.
pub fn trouble(p: &Port) -> bool {
    p.fcs > 0 || p.drops > 0
}

/// What a port's "connected" cell says, and whether it leads to another
/// switch: "→ router_snv", a device's name, or the first names and the
/// count of MACs.
pub fn connected(p: &Port) -> (String, bool) {
    let names =
        |n: usize| -> Vec<String> { p.macs.iter().take(n).map(|m| m.name.clone()).collect() };
    if p.uplink {
        let text = match (&p.uplink_to, p.macs.is_empty()) {
            (Some(to), _) => format!("→ {to}"),
            (None, true) => format!("→ {} MACs", p.mac_count),
            (None, false) => format!("→ {} MACs · {}", p.mac_count, names(2).join(", ")),
        };
        return (text, true);
    }
    let text = match p.macs.len() {
        0 if p.mac_count > 0 => format!("{} MACs", p.mac_count),
        0 => String::new(),
        1 => p.macs[0].name.clone(),
        n => {
            let shown = names(2).join(", ");
            if n > 2 {
                format!("{shown}, … · {n} MACs")
            } else {
                format!("{shown} · {n} MACs")
            }
        }
    };
    (text, false)
}

/// The hover of a port's "connected" cell: every MAC with its name.
pub fn connected_title(p: &Port) -> String {
    let mut lines: Vec<String> = p
        .macs
        .iter()
        .map(|m| {
            let mut l = format!("{} {}", m.mac, m.name);
            if let Some(v) = m.vendor.as_ref().filter(|v| !m.name.contains(v.as_str())) {
                l.push_str(&format!(" ({v})"));
            }
            l
        })
        .collect();
    if p.uplink {
        lines.insert(0, format!("{} MACs learned on this port", p.mac_count));
    }
    if !p.alias.is_empty() {
        lines.insert(0, p.alias.clone());
    }
    lines.join("\n")
}

/// A switch's ports in the table's order: in trouble first, then the
/// ones up, then the rest, each in the switch's own order.
pub fn ports(s: &Switch) -> Vec<&Port> {
    let mut v: Vec<&Port> = s.ports.iter().collect();
    v.sort_by_key(|p| (!trouble(p), !p.up));
    v
}

/// A switch's chip: `bad` with FCS or drops on a port, `warn` once one that
/// answered stopped, `none` when it never answered (SNMP off: no trouble),
/// `ok` otherwise; with its words.
pub fn switch_state(s: &Switch) -> (&'static str, String) {
    if s.state == "no answer" {
        return if s.answered {
            ("warn", "no answer".to_owned())
        } else {
            ("none", "no answer".to_owned())
        };
    }
    if s.state == "not asked yet" {
        return ("none", "not asked yet".to_owned());
    }
    let fcs = s.ports.iter().filter(|p| p.fcs > 0).count();
    let drops = s.ports.iter().filter(|p| p.drops > 0).count();
    match (fcs, drops) {
        (0, 0) => ("ok", "clean".to_owned()),
        (f, 0) => ("bad", format!("FCS on {f}")),
        (0, d) => ("bad", format!("drops on {d}")),
        (f, d) => ("bad", format!("FCS on {f} · drops on {d}")),
    }
}

/// The switches in the page's order: in trouble first, then by name.
pub fn order(sw: &Switches) -> Vec<String> {
    let mut v: Vec<(u8, String)> = sw
        .switches
        .iter()
        .map(|s| (crate::parts::rank(switch_state(s).0), s.identity.clone()))
        .collect();
    v.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    v.into_iter().map(|(_, id)| id).collect()
}

/// The Switches part's state: `bad` with FCS or drops anywhere in the
/// range, `warn` when a switch stopped answering, else `ok`; `none` with
/// nothing read yet.
pub fn part_state(sw: &Switches) -> &'static str {
    let states: Vec<&str> = sw.switches.iter().map(|s| switch_state(s).0).collect();
    if states.contains(&"bad") {
        "bad"
    } else if states.contains(&"warn") {
        "warn"
    } else if sw.switches.iter().any(|s| s.answered) {
        "ok"
    } else {
        "none"
    }
}

/// The line over the tables: "5 switches · 52 ports up · FCS on 3 ports".
pub fn summary(sw: &Switches) -> String {
    let n = sw.switches.len();
    let up: usize = sw
        .switches
        .iter()
        .map(|s| s.ports.iter().filter(|p| p.up).count())
        .sum();
    let fcs: usize = sw
        .switches
        .iter()
        .map(|s| s.ports.iter().filter(|p| p.fcs > 0).count())
        .sum();
    let drops: usize = sw
        .switches
        .iter()
        .map(|s| s.ports.iter().filter(|p| p.drops > 0).count())
        .sum();
    let silent = sw
        .switches
        .iter()
        .filter(|s| s.state == "no answer")
        .count();
    let mut parts = vec![
        format!("{n} switch{}", if n == 1 { "" } else { "es" }),
        format!("{up} ports up"),
    ];
    if fcs > 0 {
        parts.push(format!(
            "FCS on {fcs} port{}",
            if fcs == 1 { "" } else { "s" }
        ));
    }
    if drops > 0 {
        parts.push(format!(
            "drops on {drops} port{}",
            if drops == 1 { "" } else { "s" }
        ));
    }
    if silent > 0 {
        parts.push(format!("{silent} no answer"));
    }
    parts.join(" · ")
}

/// The load bar of a port: the typical share as the bar, the peak as its
/// tick and its words, percent of the link (none without a link).
pub fn load(p: &Port) -> Option<(f64, f64)> {
    let typical = share(p.typical_bps?, p.speed_mbit)?;
    let peak = share(p.peak_bps.unwrap_or(0), p.speed_mbit)?;
    Some((typical.min(100.0), peak.min(100.0)))
}

/// A device's "of its link": its peak against that port's speed.
pub fn device_share(d: &NetDevice) -> Option<f64> {
    share(d.peak_bps?, d.peak_speed_mbit?).map(|s| s.min(100.0))
}

/// A stretch's time in words, from its day and clock texts: "8.12. 09:00–"
/// while it lasts, "6.12. 17:00–23:10" within a day, else both days.
pub fn stint_when(from: (&str, &str), last: (&str, &str), now: bool) -> String {
    if now {
        format!("{} {}–", from.0, from.1)
    } else if from.0 == last.0 {
        format!("{} {}–{}", from.0, from.1, last.1)
    } else {
        format!("{} {} – {} {}", from.0, from.1, last.0, last.1)
    }
}

#[derive(Serialize)]
struct Series {
    label: String,
    color: &'static str,
    values: Vec<Option<f64>>,
    late: Vec<u64>,
    #[serde(rename = "lateText")]
    late_text: Vec<String>,
}

#[derive(Serialize)]
struct Line {
    label: String,
    color: &'static str,
    value: f64,
}

#[derive(Serialize)]
struct Chart<'a> {
    t: &'a [i64],
    unit: &'static str,
    axis: &'static str,
    #[serde(rename = "lateName")]
    late_name: &'static str,
    sources: Vec<Series>,
    thresholds: Vec<Line>,
    floor: f64,
    height: u32,
}

/// The in line's colour (the accent) and the out line's.
pub const IN_COLOR: &str = "#5b9dff";
pub const OUT_COLOR: &str = "#a78bfa";

/// A port's chart for `dcChart.latency` (`charts.js`): in and out in
/// Mbit/s (each bucket's busiest 10 s), a line at each link speed of the
/// range, and a red mark where FCS errors or drops came.
pub fn chart_json(h: &PortHistory, height: u32) -> String {
    let mbit = |v: &[Option<u64>]| v.iter().map(|x| x.map(|b| b as f64 / 1e6)).collect();
    let marks: Vec<u64> = h.fcs.iter().zip(&h.drops).map(|(f, d)| f + d).collect();
    let words: Vec<String> = h
        .fcs
        .iter()
        .zip(&h.drops)
        .map(|(f, d)| {
            if f + d == 0 {
                String::new()
            } else {
                format!("FCS {f} · drops {d}")
            }
        })
        .collect();
    let mut speeds: Vec<u32> = h
        .speed_mbit
        .iter()
        .flatten()
        .copied()
        .filter(|s| *s > 0)
        .collect();
    speeds.sort_unstable();
    speeds.dedup();
    let chart = Chart {
        t: &h.t,
        unit: "Mbit/s",
        axis: "busiest 10 s, Mbit/s",
        late_name: "FCS errors and drops",
        sources: vec![
            Series {
                label: "in".to_owned(),
                color: IN_COLOR,
                values: mbit(&h.in_bps),
                late: marks.clone(),
                late_text: words.clone(),
            },
            Series {
                label: "out".to_owned(),
                color: OUT_COLOR,
                values: mbit(&h.out_bps),
                late: vec![0; marks.len()],
                late_text: Vec::new(),
            },
        ],
        thresholds: speeds
            .iter()
            .map(|s| Line {
                label: format!("link {}", speed_long(*s)),
                color: "#8b97ad",
                value: f64::from(*s),
            })
            .collect(),
        floor: 1.0,
        height,
    };
    serde_json::to_string(&chart).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::switch::PortMac;

    fn port(name: &str) -> Port {
        Port {
            name: name.into(),
            up: true,
            speed_mbit: 1000,
            ..Port::default()
        }
    }

    fn mac(name: &str) -> PortMac {
        PortMac {
            mac: "00:1d:c1:08:02:14".into(),
            name: name.into(),
            ..PortMac::default()
        }
    }

    #[test]
    fn rates_and_speeds_read_short() {
        assert_eq!(rate(1_538_200_000), "1.54 Gbit/s");
        assert_eq!(rate(288_000_000), "288 Mbit/s");
        assert_eq!(rate(1_600_000), "1.6 Mbit/s");
        assert_eq!(rate(74_180), "74 kbit/s");
        // A rate reads as what it rounds to.
        assert_eq!(rate(9_998_000), "10 Mbit/s");
        assert_eq!(rate(9_940_000), "9.9 Mbit/s");
        assert_eq!(rate(999_700_000), "1.00 Gbit/s");
        assert_eq!(rate(99_960), "0.1 Mbit/s");
        assert_eq!(rate(0), "0");
        assert_eq!(speed(10_000), "10G");
        assert_eq!(speed(2500), "2.5G");
        assert_eq!(speed(1000), "1G");
        assert_eq!(speed(100), "100M");
        assert_eq!(speed(0), "–");
        assert_eq!(range_word(604_800), "7 d");
        assert_eq!(speed_long(2500), "2.5 Gbit/s");
        assert_eq!(speed_long(10_000), "10 Gbit/s");
        assert_eq!(speed_long(100), "100 Mbit/s");
    }

    #[test]
    fn a_port_says_who_is_on_it_or_which_switch_it_leads_to() {
        let mut up = port("sfp-sfpplus1");
        up.uplink = true;
        up.uplink_to = Some("router_snv".into());
        up.mac_count = 63;
        assert_eq!(connected(&up), ("→ router_snv".to_owned(), true));
        up.uplink_to = None;
        up.macs = vec![mac("a"), mac("b"), mac("c")];
        assert_eq!(connected(&up).0, "→ 63 MACs · a, b");
        let mut pc = port("ether3");
        pc.macs = vec![mac(
            "ABLETON-FOH-dlisten, ABLETON-FOH-dsend, band-asio-dante",
        )];
        assert_eq!(
            connected(&pc),
            (
                "ABLETON-FOH-dlisten, ABLETON-FOH-dsend, band-asio-dante".to_owned(),
                false
            )
        );
        pc.macs = vec![mac("wireless-mics"), mac("Sennheiser"), mac("10.77.7.111")];
        assert_eq!(connected(&pc).0, "wireless-mics, Sennheiser, … · 3 MACs");
        pc.macs.truncate(2);
        assert_eq!(connected(&pc).0, "wireless-mics, Sennheiser · 2 MACs");
        let empty = port("ether2");
        assert_eq!(connected(&empty).0, "");
    }

    #[test]
    fn red_is_only_fcs_or_drops_never_load() {
        let mut s = Switch {
            identity: "sw".into(),
            state: "ok".into(),
            answered: true,
            ports: vec![port("ether1"), port("ether2")],
            ..Switch::default()
        };
        // A full link is no trouble.
        s.ports[0].typical_bps = Some(990_000_000);
        s.ports[0].peak_bps = Some(1_000_000_000);
        assert_eq!(switch_state(&s), ("ok", "clean".to_owned()));
        s.ports[1].fcs = 35;
        assert_eq!(switch_state(&s), ("bad", "FCS on 1".to_owned()));
        s.ports[0].drops = 2;
        assert_eq!(switch_state(&s).1, "FCS on 1 · drops on 1");
        // The port in trouble first, then the ones up.
        let mut d = port("ether9");
        d.up = false;
        s.ports.push(d);
        s.ports[1].drops = 0;
        s.ports[0].drops = 0;
        let names: Vec<&str> = ports(&s).iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["ether2", "ether1", "ether9"]);
    }

    #[test]
    fn a_switch_that_never_answered_is_no_trouble_one_that_stopped_is() {
        let mut s = Switch {
            identity: "poe-switch".into(),
            state: "no answer".into(),
            ..Switch::default()
        };
        assert_eq!(switch_state(&s).0, "none");
        let all = Switches {
            enabled: true,
            switches: vec![s.clone()],
            ..Switches::default()
        };
        assert_eq!(part_state(&all), "none");
        s.answered = true;
        assert_eq!(switch_state(&s).0, "warn");
        let mut ok = Switch {
            identity: "a".into(),
            state: "ok".into(),
            answered: true,
            ports: vec![port("e1")],
            ..Switch::default()
        };
        let mut all = Switches {
            enabled: true,
            switches: vec![ok.clone(), s],
            ..Switches::default()
        };
        assert_eq!(part_state(&all), "warn");
        assert_eq!(order(&all), ["poe-switch", "a"]);
        ok.ports[0].fcs = 1;
        all.switches[0] = ok;
        assert_eq!(part_state(&all), "bad");
        assert_eq!(
            summary(&all),
            "2 switches · 1 ports up · FCS on 1 port · 1 no answer"
        );
    }

    #[test]
    fn the_load_bar_is_the_typical_share_with_the_peak_as_its_tick() {
        let mut p = port("ether3");
        p.speed_mbit = 2500;
        p.typical_bps = Some(250_000_000);
        p.peak_bps = Some(500_000_000);
        let (bar, tick) = load(&p).unwrap();
        assert!((bar - 10.0).abs() < 1e-9 && (tick - 20.0).abs() < 1e-9);
        p.speed_mbit = 0;
        assert_eq!(load(&p), None);
    }

    #[test]
    fn a_stretch_reads_its_days_and_clocks() {
        assert_eq!(
            stint_when(("8.12.", "09:00"), ("9.12.", "10:00"), true),
            "8.12. 09:00–"
        );
        assert_eq!(
            stint_when(("6.12.", "17:00"), ("6.12.", "23:10"), false),
            "6.12. 17:00–23:10"
        );
        assert_eq!(
            stint_when(("6.12.", "17:00"), ("7.12.", "01:10"), false),
            "6.12. 17:00 – 7.12. 01:10"
        );
    }

    #[test]
    fn the_chart_has_in_out_the_link_speed_and_red_marks_for_fcs_or_drops() {
        let h = PortHistory {
            t: vec![0, 10, 20],
            in_bps: vec![Some(288_000_000), None, Some(1_000_000)],
            out_bps: vec![Some(1_700_000), None, Some(0)],
            speed_mbit: vec![Some(1000), None, Some(1000)],
            fcs: vec![0, 0, 3],
            drops: vec![1, 0, 0],
            errors: vec![0, 0, 3],
            ..PortHistory::default()
        };
        let v: serde_json::Value = serde_json::from_str(&chart_json(&h, 260)).unwrap();
        assert_eq!(v["unit"], "Mbit/s");
        assert_eq!(v["sources"][0]["label"], "in");
        assert_eq!(v["sources"][0]["values"][0], 288.0);
        assert!(v["sources"][0]["values"][1].is_null());
        assert_eq!(v["sources"][0]["late"], serde_json::json!([1, 0, 3]));
        assert_eq!(v["sources"][0]["lateText"][2], "FCS 3 · drops 0");
        assert_eq!(v["sources"][1]["late"], serde_json::json!([0, 0, 0]));
        assert_eq!(v["thresholds"][0]["label"], "link 1 Gbit/s");
        assert_eq!(v["thresholds"][0]["value"], 1000.0);
        assert_eq!(v["lateName"], "FCS errors and drops");
    }
}
