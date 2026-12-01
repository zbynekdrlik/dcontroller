//! Two devices with one Dante name (#169). dstack decides who counts as two
//! devices (`Discovery::same_names`, dstack#527: two known, different device
//! ids, both heard within 120 s, side by side for 30 s); this only shows its
//! list and logs when a name starts and stops being used twice. It is a
//! warning only: nothing is changed on any device.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dcontroller_api as api;
use dstack::discover::{Answer, SameName};

/// The changes-log `what` of a same-name warning's start and end.
pub const WHAT: &str = "same-name";
/// Who the warning is logged as.
pub const USER: &str = "discovery";
/// How often the dante thread asks discovery for the list.
pub const ASK: Duration = Duration::from_secs(5);
/// How long a new discovery runs before its empty list is believed: a
/// duplicate shows only 30 s to about 2 min after discovery starts hearing
/// it, so a restart's first empty lists say nothing yet.
pub const SETTLE: Duration = Duration::from_secs(150);

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn hex(id: [u8; 8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn device(a: &Answer) -> api::SameNameDevice {
    api::SameNameDevice {
        instance: a.instance.clone(),
        addresses: a.sources.iter().map(ToString::to_string).collect(),
        arc: a.arc.map(|s| s.to_string()),
        device_id: a.device_id.map(hex),
        first_seen: unix(a.first_seen),
        last_seen: unix(a.last_seen),
    }
}

/// The JSON view of dstack's list, sorted by name (case aside).
pub fn view(list: &[SameName]) -> Vec<api::SameName> {
    let mut out: Vec<api::SameName> = list
        .iter()
        .map(|s| api::SameName {
            name: s.name.clone(),
            devices: s.answers.iter().map(device).collect(),
        })
        .collect();
    out.sort_by_key(|s| s.name.to_ascii_lowercase());
    out
}

/// Each device's addresses, as the warning names them: `a, b / c`.
pub fn addresses(s: &api::SameName) -> String {
    s.devices
        .iter()
        .map(|d| match d.addresses.as_slice() {
            [] => d.arc.clone().unwrap_or_else(|| "no address".to_owned()),
            a => a.join(", "),
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// The names warned about now, to log when one starts and when it ends.
#[derive(Debug, Default)]
pub struct Tracker {
    /// By lower-case name: the last view of it, and whether the running
    /// discovery has named it (a name kept from before a restart has not).
    shown: BTreeMap<String, (api::SameName, bool)>,
}

impl Tracker {
    /// A new discovery starts: the names shown so far are kept, but it has
    /// not heard them yet.
    pub fn restarted(&mut self) {
        for (_, heard) in self.shown.values_mut() {
            *heard = false;
        }
    }

    /// Takes the list of now (`at` unix seconds) and returns a log entry
    /// (`ok` false) per name that starts being used twice and one (`ok`
    /// true) per name that no longer is. A name whose devices change while
    /// it stays twice logs nothing.
    ///
    /// `running` is how long this discovery has run: a name kept from
    /// before a restart that it has not named yet ends only after
    /// [`SETTLE`] (a duplicate shows 30 s to about 2 min after discovery
    /// starts hearing it), so a restart logs no false end.
    pub fn take(
        &mut self,
        now: &[api::SameName],
        at: u64,
        running: Duration,
    ) -> Vec<api::ChangeEntry> {
        let mut out = Vec::new();
        let mut next = BTreeMap::new();
        for s in now {
            let key = s.name.to_ascii_lowercase();
            if !self.shown.contains_key(&key) {
                out.push(entry(
                    s,
                    false,
                    format!(
                        "{} devices answer as {}: {} (dcontroller changes nothing)",
                        s.devices.len(),
                        s.name,
                        addresses(s)
                    ),
                    at,
                ));
            }
            next.insert(key, (s.clone(), true));
        }
        for (key, (s, heard)) in std::mem::take(&mut self.shown) {
            if next.contains_key(&key) {
                continue;
            }
            if !heard && running < SETTLE {
                next.insert(key, (s, false));
                continue;
            }
            out.push(entry(
                &s,
                true,
                format!(
                    "only one device answers as {} again (was: {})",
                    s.name,
                    addresses(&s)
                ),
                at,
            ));
        }
        self.shown = next;
        out
    }
}

fn entry(s: &api::SameName, ok: bool, message: String, at: u64) -> api::ChangeEntry {
    api::ChangeEntry {
        at,
        user: USER.into(),
        kind: crate::dante::STATUS.into(),
        what: WHAT.into(),
        rx_device: s.name.clone(),
        rx_label: addresses(s),
        ok,
        message,
        ..api::ChangeEntry::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV4};

    fn at(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    fn answer(name: &str, instance: &str, last: u8, id: u8) -> Answer {
        let ip = Ipv4Addr::new(192, 0, 2, last);
        Answer {
            name: name.into(),
            instance: instance.into(),
            sources: vec![ip],
            arc: Some(SocketAddrV4::new(ip, 4440)),
            dbc: None,
            cmc: None,
            device_id: Some([0, 0x1d, 0xc1, 0, 0, 0, 0, id]),
            first_seen: at(100),
            last_seen: at(160),
        }
    }

    fn twins() -> Vec<SameName> {
        vec![
            SameName {
                name: "strih-obs".into(),
                answers: vec![
                    answer("strih-obs", "strih-obs", 10, 1),
                    answer("strih-obs", "strih-obs (2)", 20, 2),
                ],
            },
            SameName {
                name: "Amp".into(),
                answers: vec![answer("Amp", "Amp", 30, 3), answer("Amp", "Amp", 40, 4)],
            },
        ]
    }

    #[test]
    fn the_view_names_each_device_with_its_addresses_id_and_times() {
        let v = view(&twins());
        assert_eq!(
            v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["Amp", "strih-obs"]
        );
        let d = &v[1].devices[1];
        assert_eq!(d.instance, "strih-obs (2)");
        assert_eq!(d.addresses, ["192.0.2.20"]);
        assert_eq!(d.arc.as_deref(), Some("192.0.2.20:4440"));
        assert_eq!(d.device_id.as_deref(), Some("001dc10000000002"));
        assert_eq!((d.first_seen, d.last_seen), (100, 160));
        assert_eq!(addresses(&v[1]), "192.0.2.10 / 192.0.2.20");
    }

    #[test]
    fn a_device_with_no_source_is_named_by_its_arc_or_as_no_address() {
        let mut s = view(&twins()).remove(0);
        s.devices[0].addresses.clear();
        s.devices[1].addresses.clear();
        s.devices[1].arc = None;
        assert_eq!(addresses(&s), "192.0.2.30:4440 / no address");
    }

    #[test]
    fn the_log_gets_one_entry_when_a_name_starts_and_one_when_it_ends() {
        let mut t = Tracker::default();
        let v = view(&twins());
        let started = t.take(&v, 1000, SETTLE);
        assert_eq!(started.len(), 2);
        let e = started.iter().find(|e| e.rx_device == "strih-obs").unwrap();
        assert_eq!(
            (e.kind.as_str(), e.what.as_str(), e.user.as_str(), e.ok),
            ("status", WHAT, USER, false)
        );
        assert_eq!(e.at, 1000);
        assert_eq!(e.rx_label, "192.0.2.10 / 192.0.2.20");
        assert!(e.message.contains("2 devices answer as strih-obs"));
        // The same names again (a device's last answer moved): nothing new.
        let mut moved = v.clone();
        moved[0].devices[0].last_seen = 999;
        assert!(t.take(&moved, 1005, SETTLE).is_empty());
        // The name's case changed in dstack's list: still the same name.
        moved[1].name = "STRIH-obs".into();
        assert!(t.take(&moved, 1010, SETTLE).is_empty());
        // Amp is gone: one entry, ok, naming what it was.
        let ended = t.take(&moved[1..], 1015, SETTLE);
        assert_eq!(ended.len(), 1);
        assert_eq!((ended[0].rx_device.as_str(), ended[0].ok), ("Amp", true));
        assert!(ended[0].message.contains("192.0.2.30 / 192.0.2.40"));
        assert!(t.take(&[], 1020, SETTLE).iter().all(|e| e.ok));
        assert!(t.take(&[], 1025, SETTLE).is_empty());
    }

    #[test]
    fn a_name_heard_by_the_running_discovery_ends_at_once() {
        // A server just started: the duplicate is named, then one stops.
        let mut t = Tracker::default();
        let v = view(&twins());
        assert_eq!(t.take(&v, 1000, Duration::from_secs(40)).len(), 2);
        let ended = t.take(&v[1..], 1100, Duration::from_secs(140));
        assert_eq!(ended.len(), 1);
        assert_eq!((ended[0].rx_device.as_str(), ended[0].ok), ("Amp", true));
        assert_eq!(t.take(&[], 1105, Duration::from_secs(145)).len(), 1);
    }

    #[test]
    fn after_a_restart_a_name_not_heard_again_ends_only_once_settled() {
        let mut t = Tracker::default();
        let v = view(&twins());
        assert_eq!(t.take(&v, 1000, SETTLE).len(), 2);
        t.restarted();
        // The new discovery has not heard them yet: no end.
        assert!(t.take(&[], 1005, Duration::from_secs(5)).is_empty());
        // It names one again: nothing new; the other still waits.
        assert!(t.take(&v[1..], 1100, Duration::from_secs(60)).is_empty());
        assert!(
            t.take(&v[1..], 1150, SETTLE - Duration::from_secs(1))
                .is_empty()
        );
        // Settled without hearing Amp: it ends.
        let ended = t.take(&v[1..], 1200, SETTLE);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].rx_device, "Amp");
        // strih-obs was heard again since the restart: it ends at once.
        t.restarted();
        assert!(t.take(&v[1..], 1300, Duration::from_secs(1)).is_empty());
        assert_eq!(t.take(&[], 1305, Duration::from_secs(6)).len(), 1);
    }
}
