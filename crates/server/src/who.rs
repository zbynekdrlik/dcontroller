//! Who changed a subscription outside dcontroller (#175). A dstack device
//! since v0.6.250 keeps its last 32 subscription changes, each with the
//! requester's `ip:port` (dstack #533), read over UDP 8700 with
//! `dstack::info::client::sub_changes`. When a read shows a subscription
//! changed outside dcontroller, the device's record is read once and each
//! change is matched by RX channel and new source. Other devices keep no
//! such record: their changes say "unknown controller".

use std::net::Ipv4Addr;

use dcontroller_api as api;
use dstack::info::client::{self as info_client, InfoError, SubChanges};
use dstack::info::sub_changes::{Change, Source};

use crate::dante::OUTSIDE;

/// What an outside subscription change says when the device named no
/// controller.
pub const UNKNOWN: &str = "seen on the network: changed outside dcontroller by an unknown controller (the device keeps no record of who)";

/// What one saved by the device says.
pub const KNOWN: &str = "seen on the network: changed outside dcontroller";

/// The outside subscription changes in `found`.
pub fn wanted(found: &[api::ChangeEntry]) -> bool {
    found.iter().any(is_outside_subscription)
}

fn is_outside_subscription(e: &api::ChangeEntry) -> bool {
    e.user == OUTSIDE && e.kind == "subscription"
}

fn same(a: Option<&Source>, b: Option<&api::Source>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.tx_channel.as_str().eq_ignore_ascii_case(&b.channel)
                && a.tx_device.as_str().eq_ignore_ascii_case(&b.device)
        }
        _ => false,
    }
}

/// The newest change in `changes` to RX `channel` that left it on `after`.
fn matching<'a>(
    changes: &'a [Change],
    channel: u16,
    after: Option<&api::Source>,
) -> Option<&'a Change> {
    changes
        .iter()
        .rev()
        .find(|c| c.rx_channel == channel && same(c.to.as_ref(), after))
}

/// Names the controller of each outside subscription change in `found`
/// from the device's record `read`: `ip:port`, and the device at that IP
/// (`named`) in brackets. A change the record does not hold, or no record,
/// says "unknown controller".
pub fn attribute(
    found: &mut [api::ChangeEntry],
    read: &Result<SubChanges, String>,
    named: impl Fn(Ipv4Addr) -> Option<String>,
) {
    for e in found.iter_mut().filter(|e| is_outside_subscription(e)) {
        let hit = read
            .as_ref()
            .ok()
            .and_then(|r| matching(&r.changes, e.rx_channel, e.after.as_ref()));
        match hit {
            Some(c) => {
                let who = c.peer.to_string();
                e.controller = Some(match named(*c.peer.ip()) {
                    Some(n) => format!("{who} ({n})"),
                    None => who,
                });
                e.message = KNOWN.into();
            }
            None => {
                e.controller = None;
                e.message = UNKNOWN.into();
            }
        }
    }
}

/// Reads the subscription-change record of the device at `ip` with the id
/// `id` from our address `our` (every change it holds).
pub fn read_record(
    our: Ipv4Addr,
    ip: Ipv4Addr,
    id: Option<[u8; 8]>,
    wait: std::time::Duration,
) -> Result<SubChanges, String> {
    let id = id.ok_or_else(|| "no device id: no dstack device".to_owned())?;
    let sock = info_client::unicast_socket(our).map_err(|e| format!("socket: {e}"))?;
    info_client::sub_changes(&sock, ip, id, None, wait).map_err(|e: InfoError| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddrV4;

    fn src(c: &str, d: &str) -> api::Source {
        api::Source {
            channel: c.into(),
            device: d.into(),
        }
    }

    fn outside(channel: u16, after: Option<api::Source>) -> api::ChangeEntry {
        api::ChangeEntry {
            user: OUTSIDE.into(),
            kind: "subscription".into(),
            rx_device: "strih-obs".into(),
            rx_channel: channel,
            after,
            message: "seen on the network: changed outside dcontroller".into(),
            ok: true,
            ..api::ChangeEntry::default()
        }
    }

    fn change(serial: u32, peer: &str, channel: u16, to: Option<(&str, &str)>) -> Change {
        Change {
            serial,
            time_unix_ms: 0,
            peer: peer.parse::<SocketAddrV4>().unwrap(),
            op: 0x3010,
            rx_channel: channel,
            from: None,
            to: to.map(|(c, d)| Source::new(c, d)),
        }
    }

    #[test]
    fn an_outside_change_names_the_controller_the_device_recorded() {
        let mut found = vec![
            outside(1, Some(src("STREAM master L", "dsg"))),
            outside(2, None),
            outside(3, Some(src("Repro L", "foh"))),
            api::ChangeEntry {
                kind: "rename".into(),
                ..outside(4, None)
            },
        ];
        let read = Ok(SubChanges {
            changes: vec![
                change(1, "10.77.7.50:4000", 1, Some(("Repro L", "foh"))),
                change(2, "10.77.7.61:5123", 1, Some(("stream master l", "DSG"))),
                change(3, "10.77.7.62:5124", 2, None),
                change(4, "10.77.7.63:5125", 3, Some(("Other", "foh"))),
            ],
            ..SubChanges::default()
        });
        let named =
            |ip: Ipv4Addr| (ip == Ipv4Addr::new(10, 77, 7, 61)).then(|| "lv1-pc".to_owned());
        attribute(&mut found, &read, named);
        assert_eq!(
            found[0].controller.as_deref(),
            Some("10.77.7.61:5123 (lv1-pc)")
        );
        assert_eq!(found[0].message, KNOWN);
        assert_eq!(found[1].controller.as_deref(), Some("10.77.7.62:5124"));
        // The record holds no change that left RX 3 on Repro L.
        assert_eq!(found[2].controller, None);
        assert_eq!(found[2].message, UNKNOWN);
        // A rename is not a subscription change: left as it was.
        assert_eq!(found[3].controller, None);
        assert_eq!(
            found[3].message,
            "seen on the network: changed outside dcontroller"
        );
    }

    #[test]
    fn no_record_says_unknown_controller() {
        let mut found = vec![outside(1, Some(src("a", "b")))];
        assert!(wanted(&found));
        attribute(&mut found, &Err("timed out".into()), |_| None);
        assert_eq!(found[0].controller, None);
        assert_eq!(found[0].message, UNKNOWN);
        assert!(!wanted(&[api::ChangeEntry::default()]));
    }
}
