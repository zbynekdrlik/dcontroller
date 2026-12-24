//! Which dstack each Dante device runs, against the version the rig's pin
//! names for it (#277): a device off its pin, older or newer, is an amber
//! trouble of its box (its row in a PC box) and the Network tile names it.
//! A device no pin names shows its version and is not judged, another
//! maker's device shows nothing. Never judged by dstack's latest release:
//! the rig runs pinned builds, and a release turned every one of them
//! amber (owner, 17.12.2026). Pure.

use dcontroller_api::Device;

/// A device's dstack version and, when it is not the pinned one, the words
/// its box says: `dstack 0.6.280, pinned 0.6.298`.
pub fn of(dev: &Device) -> (Option<String>, Option<String>) {
    let Some(v) = dev.dstack.as_deref() else {
        return (None, None);
    };
    let off = dev
        .dstack_pin
        .as_deref()
        .filter(|pin| *pin != v)
        .map(|pin| format!("dstack {v}, pinned {pin}"));
    (Some(v.to_owned()), off)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::Devices;

    fn dev(name: &str, v: Option<&str>, pin: Option<&str>) -> Device {
        Device {
            name: name.into(),
            dstack: v.map(str::to_owned),
            dstack_pin: pin.map(str::to_owned),
            ..Device::default()
        }
    }

    #[test]
    fn only_a_device_off_its_pin_says_both_versions() {
        let pin = Some("0.6.298");
        let d = Devices {
            devices: vec![
                dev("old", Some("0.6.280"), pin),
                dev("on-pin", Some("0.6.298"), pin),
                dev("newer", Some("0.6.305"), pin),
                dev("no-pin", Some("0.6.301"), None),
                dev("ptp", None, None),
            ],
            ..Devices::default()
        };
        let said = |i: usize| of(&d.devices[i]);
        assert_eq!(
            said(0),
            (
                Some("0.6.280".into()),
                Some("dstack 0.6.280, pinned 0.6.298".into())
            )
        );
        assert_eq!(said(1), (Some("0.6.298".into()), None));
        assert_eq!(said(2).1.as_deref(), Some("dstack 0.6.305, pinned 0.6.298"));
        assert_eq!(said(3), (Some("0.6.301".into()), None));
        assert_eq!(said(4), (None, None));
    }
}
