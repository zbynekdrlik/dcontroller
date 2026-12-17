//! Which dstack each Dante device runs, against the latest release (#277,
//! dstack#616): a device behind it is an amber trouble of its box (its
//! row in a PC box) and the Network tile names them; other makers' devices
//! show nothing. The latest comes from the server (`/api/devices`
//! `dstack_latest`: the release, or the server's own dstack while none was
//! read). Pure.

use dcontroller_api::{Device, Devices};

/// A device's dstack version and, when it is behind the latest, the words
/// its box says: `dstack 0.6.280, latest 0.6.299`.
pub fn of(d: &Devices, dev: &Device) -> (Option<String>, Option<String>) {
    let Some(v) = dev.dstack.as_deref() else {
        return (None, None);
    };
    let behind = d
        .dstack_latest
        .as_ref()
        .filter(|l| l.behind(v) == Some(true))
        .map(|l| format!("dstack {v}, latest {}", l.version));
    (Some(v.to_owned()), behind)
}

/// The listed devices behind the latest, by name, in the list's order.
pub fn behind(d: &Devices) -> Vec<&str> {
    d.devices
        .iter()
        .filter(|x| of(d, x).1.is_some())
        .map(|x| x.name.as_str())
        .collect()
}

/// The Network tile's words for `n` devices behind (`n` > 0).
pub fn tile_words(n: usize, d: &Devices) -> String {
    let latest = d
        .dstack_latest
        .as_ref()
        .map_or(String::new(), |l| format!(" {}", l.version));
    match n {
        1 => format!("1 device behind dstack{latest}"),
        n => format!("{n} devices behind dstack{latest}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::DstackLatest;

    fn rig(latest: Option<&str>) -> Devices {
        let dev = |name: &str, v: Option<&str>| Device {
            name: name.into(),
            dstack: v.map(str::to_owned),
            ..Device::default()
        };
        Devices {
            devices: vec![
                dev("presenter-listen-pp", Some("0.6.280")),
                dev("dsg", Some("0.6.299")),
                dev("dante-ptp", None),
                dev("odd", Some("new")),
            ],
            dstack_latest: latest.map(|v| DstackLatest {
                version: v.into(),
                from: "release".into(),
            }),
            ..Devices::default()
        }
    }

    #[test]
    fn a_device_behind_the_latest_says_both_versions_and_others_say_nothing() {
        let d = rig(Some("0.6.299"));
        assert_eq!(
            of(&d, &d.devices[0]),
            (
                Some("0.6.280".into()),
                Some("dstack 0.6.280, latest 0.6.299".into())
            )
        );
        assert_eq!(of(&d, &d.devices[1]), (Some("0.6.299".into()), None));
        // Another maker's device; a version that does not read.
        assert_eq!(of(&d, &d.devices[2]), (None, None));
        assert_eq!(of(&d, &d.devices[3]), (Some("new".into()), None));
        assert_eq!(behind(&d), ["presenter-listen-pp"]);
        assert_eq!(tile_words(1, &d), "1 device behind dstack 0.6.299");
        assert_eq!(tile_words(3, &d), "3 devices behind dstack 0.6.299");
        // No latest known (an older server): nothing is behind.
        assert!(behind(&rig(None)).is_empty());
    }
}
