//! How a channel is written wherever it is shown for routing (#176): its
//! number next to its name, on the TX and the RX side alike. One shape for
//! every page, the confirm dialog and the log's words:
//! `1 · STREAM master L`, and with its device `dsg 1 · STREAM master L`.

use std::collections::BTreeMap;

use crate::{Devices, Source, TxChannel};

/// A channel: `1 · STREAM master L`.
pub fn channel(number: u16, label: &str) -> String {
    format!("{number} \u{b7} {label}")
}

/// A channel whose number may not be known: `1 · STREAM master L`, or
/// `? · STREAM master L` (a source not found on its device).
pub fn maybe(number: Option<u16>, label: &str) -> String {
    match number {
        Some(n) => channel(n, label),
        None => format!("? \u{b7} {label}"),
    }
}

/// A channel of a device: `dsg 1 · STREAM master L`.
pub fn on(device: &str, number: u16, label: &str) -> String {
    format!("{device} {}", channel(number, label))
}

/// A channel whose number is not known (its device is not listed, or no
/// channel of it has that name): `dsg ? · STREAM master L`, the same shape.
pub fn unnumbered(device: &str, label: &str) -> String {
    format!("{device} ? \u{b7} {label}")
}

/// A source given its device's TX channels (`None`: the device is not
/// listed), as [`Index::source`] writes it.
pub fn source_in(tx: Option<&[TxChannel]>, s: &Source) -> String {
    match tx_number(tx, &s.channel) {
        Some(n) => on(&s.device, n, &s.channel),
        None => unnumbered(&s.device, &s.channel),
    }
}

/// The number of the TX channel named `label` (case aside, the first of
/// two same names) among a device's TX channels (`None`: not listed).
pub fn tx_number(tx: Option<&[TxChannel]>, label: &str) -> Option<u16> {
    tx?.iter()
        .find(|t| same(&t.label, label))
        .map(|t| t.channel)
}

/// An [`Index`] key: both names in ASCII lower case.
fn key(device: &str, label: &str) -> (String, String) {
    (device.to_ascii_lowercase(), label.to_ascii_lowercase())
}

/// Dante compares device and channel names case aside.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The TX channel numbers of the listed devices by (device, label): a
/// subscription names its source by label only, so a source's number is
/// looked up here. Keyed by both names in ASCII lower case (Dante
/// compares them case aside), so the matrix asks it per cell for nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    tx: BTreeMap<(String, String), u16>,
}

impl Index {
    pub fn of(d: &Devices) -> Index {
        let mut tx = BTreeMap::new();
        for dev in &d.devices {
            for t in dev.channels.iter().flat_map(|c| &c.tx) {
                // The first of two same names on a device, as a list read.
                tx.entry(key(&dev.name, &t.label)).or_insert(t.channel);
            }
        }
        Index { tx }
    }

    /// [`Index::of`] a device list that may not be there (yet).
    pub fn of_maybe(d: Option<&Devices>) -> Index {
        d.map(Index::of).unwrap_or_default()
    }

    /// The number of TX channel `label` of `device`.
    pub fn tx(&self, device: &str, label: &str) -> Option<u16> {
        self.tx.get(&key(device, label)).copied()
    }

    /// A source: `dsg 1 · STREAM master L` (`dsg ? · …` when not known).
    pub fn source(&self, s: &Source) -> String {
        match self.tx(&s.device, &s.channel) {
            Some(n) => on(&s.device, n, &s.channel),
            None => unnumbered(&s.device, &s.channel),
        }
    }

    /// A source or `nothing`.
    pub fn source_or_nothing(&self, s: Option<&Source>) -> String {
        s.map_or_else(|| "nothing".to_owned(), |s| self.source(s))
    }

    /// A source's channel without its device: `1 · STREAM master L`
    /// (`? · …` when not known).
    pub fn source_channel(&self, s: &Source) -> String {
        maybe(self.tx(&s.device, &s.channel), &s.channel)
    }
}

/// Whether channel `number` named `label` answers the search `q`: digits
/// are a channel number (that number, or a word of the name equal to it,
/// never every name holding the digit); anything else is a part of the
/// name, case aside. An empty search answers every channel.
pub fn matches(q: &str, number: u16, label: &str) -> bool {
    let q = q.trim();
    if q.is_empty() {
        return true;
    }
    if q.bytes().all(|b| b.is_ascii_digit()) {
        return q.parse::<u16>().is_ok_and(|x| x == number)
            || label.split(|c: char| !c.is_alphanumeric()).any(|w| w == q);
    }
    let q = q.to_lowercase();
    label.to_lowercase().contains(&q) || channel(number, label).to_lowercase().contains(&q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Channels, Device, TxChannel};

    fn devices() -> Devices {
        Devices {
            devices: vec![Device {
                name: "dsg".into(),
                channels: Some(Channels {
                    tx: vec![
                        TxChannel {
                            channel: 1,
                            label: "STREAM master L".into(),
                        },
                        TxChannel {
                            channel: 12,
                            label: "Vox 2".into(),
                        },
                    ],
                    rx: Vec::new(),
                }),
                ..Device::default()
            }],
            ..Devices::default()
        }
    }

    #[test]
    fn a_channel_reads_number_then_name_and_a_source_its_device_first() {
        assert_eq!(channel(1, "STREAM master L"), "1 · STREAM master L");
        assert_eq!(on("dsg", 1, "STREAM master L"), "dsg 1 · STREAM master L");
        assert_eq!(maybe(Some(1), "Mix L"), "1 · Mix L");
        assert_eq!(maybe(None, "Mix L"), "? · Mix L");
        let ix = Index::of(&devices());
        let s = |c: &str, d: &str| Source {
            channel: c.into(),
            device: d.into(),
        };
        // Names compare case aside, as Dante's do; the source keeps its words.
        assert_eq!(
            ix.source(&s("stream MASTER l", "DSG")),
            "DSG 1 · stream MASTER l"
        );
        assert_eq!(ix.source(&s("Vox 2", "dsg")), "dsg 12 · Vox 2");
        assert_eq!(ix.source_channel(&s("Vox 2", "dsg")), "12 · Vox 2");
        // Not listed, or no such channel: the same shape with `?`.
        assert_eq!(ix.source(&s("Mix L", "desk")), "desk ? · Mix L");
        assert_eq!(ix.source(&s("Gone", "dsg")), "dsg ? · Gone");
        assert_eq!(ix.source_channel(&s("Gone", "dsg")), "? · Gone");
        assert_eq!(ix.source_or_nothing(None), "nothing");
        assert_eq!(Index::of_maybe(None).tx("dsg", "Vox 2"), None);
        let d = devices();
        let tx = d.devices[0].channels.as_ref().map(|c| c.tx.as_slice());
        assert_eq!(source_in(tx, &s("vox 2", "dsg")), "dsg 12 · vox 2");
        assert_eq!(source_in(tx, &s("Gone", "dsg")), "dsg ? · Gone");
        assert_eq!(source_in(None, &s("Vox 2", "dsg")), "dsg ? · Vox 2");
        assert_eq!(tx_number(tx, "VOX 2"), Some(12));
        assert_eq!(tx_number(tx, "Gone"), None);
        assert_eq!(tx_number(None, "Vox 2"), None);
    }

    #[test]
    fn a_search_finds_a_channel_by_its_number_or_its_name() {
        assert!(matches("", 3, "Mic"));
        assert!(matches(" 12 ", 12, "Vox 2"));
        assert!(!matches("1", 12, "Vox 2"), "a digit is no part of 12");
        assert!(!matches("1", 10, "CH10"), "a name holding the digit");
        assert!(matches("2", 12, "Vox 2"), "a word of the name");
        assert!(matches("vox", 12, "Vox 2"));
        assert!(matches("12 · v", 12, "Vox 2"));
        assert!(!matches("drums", 12, "Vox 2"));
        assert!(!matches("99999", 1, "x"), "beyond u16 is no number");
    }
}
