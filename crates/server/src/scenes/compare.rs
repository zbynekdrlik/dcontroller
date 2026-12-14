//! A scene previewed against the live state (#168): row by row, what a
//! switch would change, and why a row cannot be set.

use dcontroller_api as api;

use super::{NOTE, listed};
use crate::change;

/// How long ago, in words.
fn ago(s: u64) -> String {
    match s {
        0..=119 => format!("{s} s"),
        120..=7199 => format!("{} min", s / 60),
        7200..=172_799 => format!("{} h", s / 3600),
        _ => format!("{} days", s / 86_400),
    }
}

/// Why `name` cannot be reached now, when it cannot.
fn absence(devices: &api::Devices, absent: &[api::Absent], name: &str) -> Option<String> {
    if listed(devices, name).is_some() {
        return None;
    }
    Some(
        match absent
            .iter()
            .find(|a| a.device.name.eq_ignore_ascii_case(name))
        {
            Some(a) => format!("{name} is offline (last listed {} ago)", ago(a.ago_s)),
            None => format!("{name} is not on the network"),
        },
    )
}

pub(super) fn push_once(v: &mut Vec<String>, s: String) {
    if !v.contains(&s) {
        v.push(s);
    }
}

/// What a switch to `scene` would change, row by row, against `devices`
/// (the live state) and `absent` (devices listed before, not now).
pub fn preview(
    scene: &api::Scene,
    devices: &api::Devices,
    absent: &[api::Absent],
) -> api::ScenePreview {
    let mut warnings = Vec::new();
    for d in &scene.devices {
        if let Some(w) = absence(devices, absent, d) {
            push_once(
                &mut warnings,
                format!("receiver {w}: its rows cannot be set"),
            );
        }
    }
    for a in &scene.addresses {
        if let Some(now) = listed(devices, &a.device)
            && now.address != a.address
        {
            push_once(
                &mut warnings,
                format!(
                    "{} answers at {} now, at {} when the scene was saved: make sure it is the \
                     same device (two devices may share a name)",
                    now.name, now.address, a.address
                ),
            );
        }
    }
    let rows: Vec<api::PreviewRow> = scene
        .rows
        .iter()
        .map(|r| {
            let mut w = Vec::new();
            let ch = listed(devices, &r.rx_device)
                .and_then(|d| d.channels.as_ref())
                .map(|c| c.rx.iter().find(|x| x.channel == r.rx_channel));
            let now = ch.flatten().and_then(|x| x.source.clone());
            match ch {
                None if listed(devices, &r.rx_device).is_some() => {
                    w.push("the receiver did not answer: this row cannot be set".to_owned())
                }
                None => {
                    w.push("the receiver is not on the network: this row cannot be set".to_owned())
                }
                Some(None) => w.push(format!(
                    "{} has no RX channel {} now",
                    r.rx_device, r.rx_channel
                )),
                Some(Some(x)) if !x.label.eq_ignore_ascii_case(&r.rx_label) => w.push(format!(
                    "the channel is labelled {:?} now, {:?} when saved",
                    x.label, r.rx_label
                )),
                Some(Some(_)) => {}
            }
            if let Some(s) = &r.source
                && let Some(a) = absence(devices, absent, &s.device)
            {
                let line = format!("source {a}: the subscription will stay unresolved");
                w.push(line.clone());
                push_once(&mut warnings, line);
            }
            let missing = !matches!(ch, Some(Some(_)));
            let change = !missing && !change::same(&now, &r.source);
            api::PreviewRow {
                rx_device: r.rx_device.clone(),
                rx_channel: r.rx_channel,
                rx_label: r.rx_label.clone(),
                now,
                scene: r.source.clone(),
                change,
                missing,
                held: false,
                warnings: w,
            }
        })
        .collect();
    api::ScenePreview {
        name: scene.name.clone(),
        changes: rows.iter().filter(|r| r.change).count(),
        rows,
        warnings,
        note: NOTE.to_owned(),
        renames: Vec::new(),
    }
}
