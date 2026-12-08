//! The map's test fixtures, shared by its modules' tests.

use dcontroller_api::{Channels, Device, LinkSummary, RxChannel, Source, TxChannel};

/// A device with `tx` channels and one RX channel per entry of `rx`,
/// subscribed to channel `01` of the device it names.
pub fn dev(name: &str, tx: usize, rx: &[Option<&str>]) -> Device {
    Device {
        name: name.into(),
        channels: Some(Channels {
            tx: (1..=tx)
                .map(|c| TxChannel {
                    channel: c as u16,
                    label: format!("{c:02}"),
                })
                .collect(),
            rx: rx
                .iter()
                .enumerate()
                .map(|(i, s)| RxChannel {
                    channel: i as u16 + 1,
                    label: format!("{:02}", i + 1),
                    source: s.map(|d| Source {
                        channel: "01".into(),
                        device: d.into(),
                    }),
                    ..RxChannel::default()
                })
                .collect(),
        }),
        ..Device::default()
    }
}

/// A link's figures for the window: its latency, its peak, late packets in
/// the hour and in 6 h.
pub fn sum(from: &str, to: &str, lat: u32, peak: u32, late_1h: u64, late_6h: u64) -> LinkSummary {
    LinkSummary {
        from: from.into(),
        to: to.into(),
        latency_us: lat,
        peak_us: peak,
        late_1h,
        late_6h,
        ..LinkSummary::default()
    }
}
