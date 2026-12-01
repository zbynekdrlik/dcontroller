//! Two devices with one Dante name (#169): the alarm on every page and the
//! device card's line. Pure. The server shows dstack's warning
//! (`Discovery::same_names`, dstack#527); nothing here decides who is a
//! duplicate.

use dcontroller_api::{Devices, SameName};

/// What dcontroller cannot see, said with every warning: a duplicate it
/// does not hear is no all-clear.
pub const BLIND: &str = "dcontroller hears only devices that answer mDNS on its Dante subnet: \
     a device that is off or unreachable, on another subnet or VLAN, with mDNS (5353) blocked \
     or without mDNS is not seen, nor two with the same instance and id on one host. A \
     duplicate shows 30 s to about 2 min after it appears and clears 120 s after one stops \
     answering. Nothing is changed on any device.";

/// Each device's addresses: `a, b / c` (its ARC address when no source
/// was heard).
pub fn addresses(s: &SameName) -> String {
    s.devices
        .iter()
        .map(|d| match d.addresses.as_slice() {
            [] => d.arc.clone().unwrap_or_else(|| "no address".to_owned()),
            a => a.join(", "),
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// One name in the alarm: `"X": 2 devices (a / b)`, with an mDNS
/// conflict's rename (`X (2)`) named too.
pub fn one(s: &SameName) -> String {
    let renamed: Vec<&str> = s
        .devices
        .iter()
        .map(|d| d.instance.as_str())
        .filter(|i| !i.eq_ignore_ascii_case(&s.name))
        .collect();
    let mdns = if renamed.is_empty() {
        String::new()
    } else {
        format!(", in mDNS as {}", renamed.join(", "))
    };
    format!(
        "\u{201c}{}\u{201d}: {} devices ({}){mdns}",
        s.name,
        s.devices.len(),
        addresses(s)
    )
}

/// The alarm line while two or more devices answer under one name.
pub fn alarm(d: &Devices) -> Option<String> {
    if d.same_names.is_empty() {
        return None;
    }
    let names: Vec<String> = d.same_names.iter().map(one).collect();
    Some(format!(
        "Two devices with the same Dante name: {}. A receiver may reach the wrong one: \
         rename one of them.",
        names.join("; ")
    ))
}

/// The warning of device `name` (case aside), for its card.
pub fn of<'a>(d: &'a Devices, name: &str) -> Option<&'a SameName> {
    d.same_names
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::SameNameDevice;

    fn dev(instance: &str, ip: &str) -> SameNameDevice {
        SameNameDevice {
            instance: instance.into(),
            addresses: vec![ip.into()],
            arc: Some(format!("{ip}:4440")),
            ..SameNameDevice::default()
        }
    }

    fn twins() -> Devices {
        Devices {
            same_names: vec![
                SameName {
                    name: "strih-obs".into(),
                    devices: vec![
                        dev("strih-obs", "192.0.2.10"),
                        dev("strih-obs (2)", "192.0.2.20"),
                    ],
                },
                SameName {
                    name: "amp".into(),
                    devices: vec![dev("amp", "192.0.2.30"), dev("AMP", "192.0.2.40")],
                },
            ],
            ..Devices::default()
        }
    }

    #[test]
    fn no_warning_no_alarm() {
        assert_eq!(alarm(&Devices::default()), None);
    }

    #[test]
    fn the_alarm_names_every_duplicate_and_each_device_s_addresses() {
        let a = alarm(&twins()).unwrap();
        assert!(
            a.contains("\u{201c}strih-obs\u{201d}: 2 devices (192.0.2.10 / 192.0.2.20), in mDNS as strih-obs (2)"),
            "{a}"
        );
        // An instance equal to the name but for case is no rename.
        assert!(
            a.contains("\u{201c}amp\u{201d}: 2 devices (192.0.2.30 / 192.0.2.40);")
                || a.contains("\u{201c}amp\u{201d}: 2 devices (192.0.2.30 / 192.0.2.40).")
        );
        assert!(!a.contains("in mDNS as AMP"), "{a}");
        assert!(a.contains("rename one of them"));
    }

    #[test]
    fn a_device_heard_from_no_source_is_named_by_its_arc() {
        let mut d = twins();
        d.same_names[0].devices[1].addresses.clear();
        d.same_names[0].devices[0].addresses.clear();
        d.same_names[0].devices[0].arc = None;
        assert_eq!(addresses(&d.same_names[0]), "no address / 192.0.2.20:4440");
    }

    #[test]
    fn a_device_finds_its_own_warning_case_aside() {
        let d = twins();
        assert_eq!(of(&d, "STRIH-OBS").map(|s| s.devices.len()), Some(2));
        assert!(of(&d, "stream-obs").is_none());
    }

    #[test]
    fn the_blind_spots_are_said() {
        for word in [
            "off",
            "subnet or VLAN",
            "5353",
            "without mDNS",
            "same instance and id",
            "120 s",
        ] {
            assert!(BLIND.contains(word), "{word}");
        }
    }
}
