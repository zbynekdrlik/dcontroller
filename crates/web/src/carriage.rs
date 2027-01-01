//! Subscriptions no live flow carries (#163): the server checks each
//! connected subscription against its transmitter's TX flows and flags one
//! still not carried after both devices were read again. Pure: the alarm on
//! every page, the RX row's words and the counts the Map and the tiles show.

use mcontrol_api::{Carriage, Devices, RxChannel};

/// Every flagged subscription, as (receiver, its check).
pub fn flagged(d: &Devices) -> Vec<(&str, &Carriage)> {
    d.devices
        .iter()
        .flat_map(|dev| {
            dev.carriage
                .iter()
                .filter(|c| c.flagged)
                .map(move |c| (dev.name.as_str(), c))
        })
        .collect()
}

/// The alarm line while a subscription is flagged: receiver channel, TX
/// channel and flow of the first, and how many more.
pub fn alarm(d: &Devices) -> Option<String> {
    let all = flagged(d);
    let (rx, c) = all.first()?;
    let more = match all.len() {
        1 => String::new(),
        n => format!(" (and {} more)", n - 1),
    };
    let what = if c.silent() {
        "gets nothing"
    } else {
        "no live flow carries it"
    };
    Some(format!("Subscribed, but {what}: {rx} {}{more}", c.text()))
}

/// The flagged channels of one line, counted in the words of its label: not
/// one packet arrives for a channel a flow carries (#473), or no flow
/// carries them. `None` when there is none.
pub fn count_words(bad: &[&Carriage]) -> Option<String> {
    let what = if bad.iter().all(|c| c.silent()) {
        "not received"
    } else {
        "not carried"
    };
    (!bad.is_empty()).then(|| format!("{} {what}", bad.len()))
}

/// The check of RX channel `r` among a device's checks.
pub fn of<'a>(checks: &'a [Carriage], r: &RxChannel) -> Option<&'a Carriage> {
    checks.iter().find(|c| c.rx_channel == r.channel)
}

/// What the RX row says of its check: the words and whether it is the
/// alarm. A carried one names its flow, one not checked says why; one not
/// yet confirmed says nothing.
pub fn row_text(c: &Carriage) -> Option<(String, bool)> {
    if c.flagged {
        return Some((c.text(), true));
    }
    match (c.state.as_str(), &c.flow, &c.note) {
        ("carried", Some(f), _) => Some((format!("flow {f}"), false)),
        ("unknown", _, Some(why)) => Some((format!("flow not checked: {why}"), false)),
        _ => None,
    }
}

/// The flagged channels of the connection `from` into the receiver
/// `to_checks` (names' case aside).
pub fn on_link<'a>(to_checks: &'a [Carriage], from: &str) -> Vec<&'a Carriage> {
    to_checks
        .iter()
        .filter(|c| c.flagged && c.source.device.eq_ignore_ascii_case(from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::{Device, Source};

    fn check(rx: u16, state: &str, flagged: bool) -> Carriage {
        Carriage {
            rx_channel: rx,
            rx_label: format!("in {rx}"),
            source: Source {
                channel: "ch 6".into(),
                device: "iem-mixer".into(),
            },
            tx_channel: Some(6),
            flow: Some("slot 2 unicast -,3,12,14 -> 10.0.0.5:4321".into()),
            state: state.into(),
            flagged,
            note: None,
        }
    }

    fn devices(checks: Vec<Carriage>) -> Devices {
        Devices {
            devices: vec![Device {
                name: "tascam".into(),
                carriage: checks,
                ..Device::default()
            }],
            ..Devices::default()
        }
    }

    /// #473: a flow carries them and nothing arrives.
    #[test]
    fn a_channel_that_gets_nothing_says_so_in_every_place() {
        let silent = check(1, "silent", true);
        assert_eq!(
            alarm(&devices(vec![silent.clone()])).as_deref(),
            Some(
                "Subscribed, but gets nothing: tascam 1 · in 1 ← iem-mixer 6 · ch 6: nothing arrives, slot 2 unicast -,3,12,14 -> 10.0.0.5:4321"
            )
        );
        let (text, bad) = row_text(&silent).unwrap();
        assert!(bad && text.contains("nothing arrives"), "{text}");
        assert_eq!(row_text(&check(1, "silent", false)), None);
        let (empty, two) = (check(3, "empty-slot", true), check(2, "silent", true));
        assert_eq!(count_words(&[]), None);
        assert_eq!(
            count_words(&[&silent, &two]).as_deref(),
            Some("2 not received")
        );
        // Both kinds on one line: what is worse to find is said.
        assert_eq!(
            count_words(&[&silent, &empty]).as_deref(),
            Some("2 not carried")
        );
    }

    #[test]
    fn the_alarm_names_receiver_tx_channel_and_flow_and_only_while_flagged() {
        assert_eq!(alarm(&devices(vec![check(1, "empty-slot", false)])), None);
        assert_eq!(alarm(&Devices::default()), None);
        assert_eq!(
            alarm(&devices(vec![check(1, "empty-slot", true)])).as_deref(),
            Some(
                "Subscribed, but no live flow carries it: tascam 1 · in 1 ← iem-mixer 6 · ch 6: not carried, an empty slot in slot 2 unicast -,3,12,14 -> 10.0.0.5:4321"
            )
        );
        let two = alarm(&devices(vec![
            check(1, "missing", true),
            check(2, "no-flow", true),
        ]))
        .unwrap();
        assert!(two.contains(": tascam 1 · in 1 ← "), "{two}");
        assert!(two.ends_with(" (and 1 more)"), "{two}");
        assert!(two.contains("in no slot of slot 2"), "{two}");
    }

    #[test]
    fn a_row_names_its_flow_when_carried_and_the_alarm_when_flagged() {
        let mut c = check(1, "carried", false);
        c.flow = Some("slot 2 unicast 6,3 -> 10.0.0.5:4321".into());
        assert_eq!(
            row_text(&c),
            Some(("flow slot 2 unicast 6,3 -> 10.0.0.5:4321".into(), false))
        );
        // Not yet confirmed: nothing on the row.
        assert_eq!(row_text(&check(1, "empty-slot", false)), None);
        let (text, bad) = row_text(&check(1, "empty-slot", true)).unwrap();
        assert!(bad && text.contains("not carried"));
        let mut none = check(1, "no-flow", true);
        none.flow = None;
        assert!(
            row_text(&none)
                .unwrap()
                .0
                .ends_with("no flow to the receiver")
        );
        let mut unknown = check(1, "unknown", false);
        unknown.flow = None;
        unknown.note = Some("the TX channel's name is not found".into());
        assert_eq!(
            row_text(&unknown),
            Some((
                "flow not checked: the TX channel's name is not found".into(),
                false
            ))
        );
    }

    #[test]
    fn a_link_counts_only_its_source_s_flagged_channels() {
        let mut other = check(3, "missing", true);
        other.source.device = "desk".into();
        let checks = vec![check(1, "missing", true), check(2, "carried", false), other];
        assert_eq!(on_link(&checks, "IEM-mixer").len(), 1);
        assert_eq!(on_link(&checks, "desk").len(), 1);
        assert!(on_link(&checks, "nobody").is_empty());
        let r = RxChannel {
            channel: 2,
            ..RxChannel::default()
        };
        assert_eq!(of(&checks, &r).map(|c| c.state.as_str()), Some("carried"));
    }
}
