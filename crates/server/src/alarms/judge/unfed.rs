//! A receiver whose subscription is connected and gets nothing: no live flow
//! carries the channel (#163), or the flow stands and not one packet of it
//! arrives (#473, SongPlayer at the FOH card for 16 minutes, SNV 1.1.2027).

use std::collections::BTreeMap;

use super::{Look, OURS, Reads, STUCK, UNFED, Verdict, wrong};

/// The alarm's key of a receiver.
pub fn key(device: &str) -> String {
    format!("unfed:{device}")
}

/// Every receiver of the Dante list: whether one of its connections is
/// flagged (`carriage::Tracker`). One alarm each, by transmitter; where the
/// packets stay is not known from here, so it is ours to find out. A
/// transmitter that is off leaves no connection, and is its own alarm.
pub(super) fn unfed(r: &Reads, look: &mut Look) {
    let d = &r.dante;
    if d.silent > STUCK {
        return;
    }
    for x in &d.devices.devices {
        let mut from: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for c in x.carriage.iter().filter(|c| c.flagged) {
            from.entry(&c.source.device)
                .or_default()
                .push(mcontrol_api::chan::channel(c.rx_channel, &c.rx_label));
        }
        let v = if from.is_empty() {
            Verdict::Over("")
        } else {
            let of: Vec<String> = from
                .iter()
                .map(|(tx, channels)| format!("{tx} ({})", channels.join(", ")))
                .collect();
            let words = format!("{} gets nothing of {}", x.name, of.join(", "));
            Verdict::Wrong(wrong(words, OURS, UNFED))
        };
        look.insert(key(&x.name), v);
    }
}
