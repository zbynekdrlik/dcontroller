//! Which ports lead to another switch, and which port each device is on
//! (#215). Worked out on every MAC round from the switches' MAC tables
//! alone: nothing is configured per port (owner 8.12.2026, devices are
//! cabled differently at every event).
//!
//! A port that learned the MAC of a MikroTik (MNDP, the neighbour tables)
//! leads to a switch. In a tree every switch further along is learned on
//! that port too; the one directly behind it is the switch whose own port
//! towards this one learned none of the others. A port with many MACs and
//! no MikroTik leads to a switch nobody reads. A device is on the port
//! that learned its MAC and learned no read switch (on a port towards a
//! read switch it is learned further along).

use std::collections::{BTreeMap, BTreeSet};

/// A port that learned this many makers' MACs or more leads to a switch,
/// even when no MikroTik is among them.
pub const MANY: usize = 16;

/// One read switch: what each of its ports learned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwitchMacs {
    pub identity: String,
    pub ports: Vec<(String, BTreeSet<String>)>,
}

/// A port leading to another switch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uplink {
    /// The switch directly behind it, when it is known.
    pub to: Option<String>,
}

/// A port, by its switch's identity and its own name.
pub type PortKey = (String, String);

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The MACs of the switch named `id` among `mikrotiks` (MAC → identity).
fn macs_of<'a>(mikrotiks: &'a BTreeMap<String, String>, id: &str) -> Vec<&'a String> {
    mikrotiks
        .iter()
        .filter(|(_, i)| same(i, id))
        .map(|(m, _)| m)
        .collect()
}

/// Every port of `read` that leads to a switch. `mikrotiks` maps each
/// MikroTik's MAC to its identity, read or not.
pub fn uplinks(
    read: &[SwitchMacs],
    mikrotiks: &BTreeMap<String, String>,
) -> BTreeMap<PortKey, Uplink> {
    let mut out = BTreeMap::new();
    for a in read {
        for (port, learned) in &a.ports {
            // The switches learned on this port, this one aside.
            let behind: BTreeSet<&str> = learned
                .iter()
                .filter_map(|m| mikrotiks.get(m))
                .map(String::as_str)
                .filter(|id| !same(id, &a.identity))
                .collect();
            if behind.is_empty() {
                // Only makers' MACs: a PC with many containers is no switch.
                if learned.iter().filter(|m| universal(m)).count() >= MANY {
                    out.insert((a.identity.clone(), port.clone()), Uplink { to: None });
                }
                continue;
            }
            let theirs = |x: &str| macs_of(mikrotiks, x);
            // A read switch behind this port is direct when its port
            // towards `a` learned none of the others behind this port.
            let direct: Vec<&str> = behind
                .iter()
                .filter(|x| {
                    let Some(xs) = read.iter().find(|s| same(&s.identity, x)) else {
                        return false;
                    };
                    let mine = theirs(&a.identity);
                    let Some((_, towards)) = xs
                        .ports
                        .iter()
                        .find(|(_, l)| mine.iter().any(|m| l.contains(*m)))
                    else {
                        return false;
                    };
                    behind
                        .iter()
                        .filter(|o| !same(o, x))
                        .all(|o| theirs(o).iter().all(|m| !towards.contains(*m)))
                })
                .copied()
                .collect();
            let to = match (direct.as_slice(), behind.len()) {
                ([one], _) => Some((*one).to_owned()),
                (_, 1) => behind.iter().next().map(|s| (*s).to_owned()),
                _ => None,
            };
            out.insert((a.identity.clone(), port.clone()), Uplink { to });
        }
    }
    out
}

/// The port each device (MAC) is on. `unread` are the MikroTiks that are
/// not read (left out, never answered, silent for long): a port that
/// learned the MAC of any other MikroTik leads to one that is read, or
/// will be once it is asked, and a device behind it is learned there too,
/// so it is never placed on that port (while that switch is silent or not
/// asked yet, its devices are placed nowhere rather than moved). A MAC
/// learned on several other ports is on the one with the fewest MACs. A
/// read switch's own MACs are no devices.
pub fn place(
    read: &[SwitchMacs],
    unread: &BTreeSet<String>,
    mikrotiks: &BTreeMap<String, String>,
) -> BTreeMap<String, PortKey> {
    let is_read = |id: &str| !unread.iter().any(|k| same(k, id));
    let mut seen: BTreeMap<&String, Vec<(usize, PortKey)>> = BTreeMap::new();
    for a in read {
        for (port, learned) in &a.ports {
            let towards_read = learned.iter().any(|m| {
                mikrotiks
                    .get(m)
                    .is_some_and(|id| !same(id, &a.identity) && is_read(id))
            });
            if towards_read {
                continue;
            }
            let key = (a.identity.clone(), port.clone());
            for m in learned {
                if mikrotiks.get(m).is_some_and(|id| is_read(id)) {
                    continue;
                }
                seen.entry(m)
                    .or_default()
                    .push((learned.len(), key.clone()));
            }
        }
    }
    seen.into_iter()
        .filter_map(|(m, mut at)| {
            at.sort();
            at.into_iter().next().map(|(_, k)| (m.clone(), k))
        })
        .collect()
}

/// Whether `mac` is a universally administered address (the maker's): a
/// locally administered one is a VM's, a container's or a bridge's, many
/// of which one PC can carry.
pub fn universal(mac: &str) -> bool {
    mac.get(..2)
        .and_then(|b| u8::from_str_radix(b, 16).ok())
        .is_some_and(|b| b & 0x02 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn macs(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn sw(id: &str, ports: &[(&str, &[&str])]) -> SwitchMacs {
        SwitchMacs {
            identity: id.into(),
            ports: ports
                .iter()
                .map(|(p, m)| ((*p).to_owned(), macs(m)))
                .collect(),
        }
    }

    /// SNV's shape: the router with an SFP+ to each of two switches and a
    /// small PoE switch nobody reads on ether7; `fa` and `st` each have
    /// devices.
    fn rig() -> (Vec<SwitchMacs>, BTreeMap<String, String>) {
        let mikrotiks: BTreeMap<String, String> = [
            ("r", "router_snv"),
            ("fa", "foh1_audio_switch"),
            ("st", "stage_av_switch"),
            ("poe", "poe-switch"),
        ]
        .into_iter()
        .map(|(m, i)| (m.to_owned(), i.to_owned()))
        .collect();
        let read = vec![
            sw(
                "router_snv",
                &[
                    ("sfp-sfpplus1", &["fa", "pc", "dsg"]),
                    ("sfp-sfpplus2", &["st", "mics", "poe", "cam"]),
                    ("ether2", &["zvukar"]),
                ],
            ),
            sw(
                "foh1_audio_switch",
                &[
                    ("sfp-sfpplus1", &["r", "st", "poe", "zvukar", "mics", "cam"]),
                    ("ether3", &["pc"]),
                    ("ether5", &["dsg"]),
                ],
            ),
            sw(
                "stage_av_switch",
                &[
                    ("sfp-sfpplus1", &["r", "fa", "zvukar", "pc", "dsg"]),
                    ("ether8", &["mics"]),
                    ("ether5", &["poe", "cam"]),
                ],
            ),
        ];
        (read, mikrotiks)
    }

    #[test]
    fn a_port_leads_to_the_switch_directly_behind_it_not_to_one_further() {
        let (read, mt) = rig();
        let up = uplinks(&read, &mt);
        let to = |s: &str, p: &str| up.get(&(s.to_owned(), p.to_owned())).map(|u| u.to.clone());
        assert_eq!(
            to("router_snv", "sfp-sfpplus1"),
            Some(Some("foh1_audio_switch".into()))
        );
        assert_eq!(
            to("router_snv", "sfp-sfpplus2"),
            Some(Some("stage_av_switch".into()))
        );
        // From foh1 the router, the stage switch and the PoE switch are
        // all behind sfp-sfpplus1; the router is the one next to it.
        assert_eq!(
            to("foh1_audio_switch", "sfp-sfpplus1"),
            Some(Some("router_snv".into()))
        );
        assert_eq!(
            to("stage_av_switch", "sfp-sfpplus1"),
            Some(Some("router_snv".into()))
        );
        // A switch nobody reads, alone behind a port.
        assert_eq!(
            to("stage_av_switch", "ether5"),
            Some(Some("poe-switch".into()))
        );
        // Device ports are no uplinks.
        assert_eq!(to("stage_av_switch", "ether8"), None);
        assert_eq!(to("router_snv", "ether2"), None);
    }

    #[test]
    fn a_port_with_many_makers_macs_and_no_mikrotik_leads_to_an_unknown_switch() {
        let many: Vec<String> = (0..MANY)
            .map(|i| format!("00:1d:c1:00:00:{i:02x}"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let few = &many[..MANY - 1];
        // A PC with many containers: locally administered MACs.
        let local: Vec<String> = (0..2 * MANY)
            .map(|i| format!("02:42:ac:11:00:{i:02x}"))
            .collect();
        let local: Vec<&str> = local.iter().map(String::as_str).collect();
        let read = vec![sw(
            "a",
            &[("ether1", &many), ("ether2", few), ("ether3", &local)],
        )];
        let up = uplinks(&read, &BTreeMap::new());
        assert_eq!(
            up.get(&("a".into(), "ether1".into())),
            Some(&Uplink { to: None })
        );
        assert_eq!(up.get(&("a".into(), "ether2".into())), None);
        assert_eq!(up.get(&("a".into(), "ether3".into())), None);
        assert!(universal("74:4d:28:88:e0:4d"));
        assert!(!universal("0a:10:32:6f:c3:33"));
    }

    #[test]
    fn each_device_is_on_its_own_port_not_on_the_uplinks_it_is_learned_on() {
        let (read, mt) = rig();
        // The PoE switch has SNMP off: it never answered.
        let unread: BTreeSet<String> = ["poe-switch".to_owned()].into();
        let at = place(&read, &unread, &mt);
        let on = |m: &str| at.get(m).map(|(s, p)| format!("{s} {p}"));
        assert_eq!(on("pc").as_deref(), Some("foh1_audio_switch ether3"));
        assert_eq!(on("dsg").as_deref(), Some("foh1_audio_switch ether5"));
        assert_eq!(on("mics").as_deref(), Some("stage_av_switch ether8"));
        assert_eq!(on("zvukar").as_deref(), Some("router_snv ether2"));
        // Behind the PoE switch nobody reads: on the port leading to it.
        assert_eq!(on("cam").as_deref(), Some("stage_av_switch ether5"));
        assert_eq!(on("poe").as_deref(), Some("stage_av_switch ether5"));
        // A read switch is no device.
        assert_eq!(on("fa"), None);
        assert_eq!(on("r"), None);
    }

    #[test]
    fn a_silent_read_switch_keeps_its_devices_off_the_port_leading_to_it() {
        let (mut read, mt) = rig();
        // The stage switch did not answer this round (or was not asked
        // yet, the reader just started): its table is not there.
        read.retain(|s| s.identity != "stage_av_switch");
        let unread: BTreeSet<String> = ["poe-switch".to_owned()].into();
        let at = place(&read, &unread, &mt);
        // Not moved onto the router's port to it: just not placed now.
        assert_eq!(at.get("mics"), None);
        assert_eq!(at.get("cam"), None);
        assert!(at.contains_key("pc"));
        // Once it is known not to answer, its devices are on the port
        // leading to it.
        let unread: BTreeSet<String> =
            ["poe-switch".to_owned(), "stage_av_switch".to_owned()].into();
        let at = place(&read, &unread, &mt);
        assert_eq!(
            at["mics"],
            ("router_snv".to_owned(), "sfp-sfpplus2".to_owned())
        );
    }

    #[test]
    fn a_mac_on_two_ports_to_unread_switches_is_on_the_one_with_fewer_macs() {
        let read = vec![
            sw("a", &[("ether1", &["x", "y", "z"])]),
            sw("b", &[("ether4", &["x"])]),
        ];
        let at = place(&read, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(at["x"], ("b".to_owned(), "ether4".to_owned()));
        assert_eq!(at["y"], ("a".to_owned(), "ether1".to_owned()));
    }
}
