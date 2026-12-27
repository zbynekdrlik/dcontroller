//! A scene previewed against the live state (#168): row by row, what a
//! switch would change, and why a row cannot be set or is held (#251: a
//! name of the row is not on the network under the scene's name).

use dcontroller_api as api;

use super::renames::{self, Fates};
use super::{NOTE, SceneError, Scenes, listed, live};
use crate::change;
use crate::dante::Shared;
use crate::history::Store;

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

impl Scenes {
    /// [`Self::preview`], said nowhere: a page asks for the last switch each
    /// second (54 lines a minute in SNV's journal, 27.12.2026).
    pub(super) fn compared(
        &self,
        store: &Store,
        dante: &Shared,
        name: &str,
    ) -> Result<api::ScenePreview, SceneError> {
        let scene = store
            .scene(name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| SceneError::NotFound(format!("no scene named {name:?}")))?;
        let (now, unread) = live(dante, &scene.devices);
        let (absent, fates) = renames::read(store, &scene, &now).map_err(SceneError::Store)?;
        let mut p = preview_with(&scene, &now, &absent, &fates);
        for u in &unread {
            push_once(
                &mut p.warnings,
                format!("{u} did not answer the read: its rows will not be sent"),
            );
        }
        p.settings = self.preview_settings(&scene);
        Ok(p)
    }
}

/// [`preview_with`] where the box remembers no device: a name renamed
/// away is known only by the scene's saved address (the tests' preview).
#[cfg(test)]
pub fn preview(
    scene: &api::Scene,
    devices: &api::Devices,
    absent: &[api::Absent],
) -> api::ScenePreview {
    preview_with(
        scene,
        devices,
        absent,
        &super::renames::resolve(scene, devices, &[], absent),
    )
}

/// What a switch to `scene` would change, row by row, against `devices`
/// (the live state), `absent` (devices listed before, not now) and `fates`
/// (where each name the scene uses and the list lacks went, #251).
pub fn preview_with(
    scene: &api::Scene,
    devices: &api::Devices,
    absent: &[api::Absent],
    fates: &Fates,
) -> api::ScenePreview {
    let mut warnings = Vec::new();
    for d in &scene.devices {
        if fates.away(d) {
            continue;
        }
        if let Some(w) = absence(devices, absent, d) {
            push_once(
                &mut warnings,
                format!("receiver {w}: its rows cannot be set"),
            );
        }
    }
    for (old, fate) in fates.away_names() {
        if let Some(line) = fate.scene_line(old) {
            push_once(&mut warnings, line);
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
                None => w.push(
                    fates
                        .of(&r.rx_device)
                        .and_then(|f| f.receiver_line())
                        .unwrap_or_else(|| {
                            "the receiver is not on the network: this row cannot be set".to_owned()
                        }),
                ),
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
            let rx_away = fates.renamed(&r.rx_device);
            let mut held = rx_away;
            if let Some(s) = &r.source
                && listed(devices, &s.device).is_none()
            {
                if let Some(line) = fates
                    .of(&s.device)
                    .filter(|_| fates.holds_source(&s.device))
                    .and_then(|f| f.source_line(&s.device))
                {
                    // Held: the reason first (a receiver renamed away has
                    // its own first).
                    held = true;
                    if !fates.away(&s.device) {
                        push_once(&mut warnings, line.clone());
                    }
                    if rx_away {
                        w.push(line);
                    } else {
                        w.insert(0, line);
                    }
                } else if let Some(a) = absence(devices, absent, &s.device) {
                    let line = format!("source {a}: the subscription will stay unresolved");
                    w.push(line.clone());
                    push_once(&mut warnings, line);
                }
            }
            // A source listed whose TX labels are read and none is the
            // row's (#164: renamed or reset since the scene was saved).
            // Not while the receiver reads that source connected: Dante
            // still answers a relabelled channel by its default name.
            let heard = matches!(ch, Some(Some(x))
                if x.state.as_deref() == Some("connected") && change::same(&x.source, &r.source));
            if let Some(s) = &r.source
                && !heard
                && let Some(tx) = listed(devices, &s.device)
                    .and_then(|d| d.channels.as_ref())
                    .map(|c| &c.tx)
                    .filter(|tx| !tx.is_empty())
                && !tx.iter().any(|t| t.label.eq_ignore_ascii_case(&s.channel))
            {
                let line = format!(
                    "{} has no TX channel {:?} now: the subscription will stay unresolved",
                    s.device, s.channel
                );
                w.push(line.clone());
                push_once(&mut warnings, line);
            }
            let missing = !matches!(ch, Some(Some(_)));
            let change = !missing && !held && !change::same(&now, &r.source);
            api::PreviewRow {
                rx_device: r.rx_device.clone(),
                rx_channel: r.rx_channel,
                rx_label: r.rx_label.clone(),
                now,
                scene: r.source.clone(),
                change,
                missing,
                held,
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
        renames: fates.renames(),
        settings: Vec::new(),
    }
}
