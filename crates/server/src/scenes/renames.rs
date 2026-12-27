//! Devices a scene names that were renamed outside dcontroller (#251, SNV
//! 12.12.2026: `mixed` named `songplayer`, the box listed `songplayer-snv`,
//! and a switch would have subscribed dsg to a name not on the network).
//! Each name the scene uses that is not listed now gets its [`Fate`]: off
//! (it comes back under that name), never seen here, renamed to one device
//! that is surely its box, or unsure. A row naming a renamed, unsure or
//! unknown device is held: never sent, never a change. The scene takes the
//! new names only on the operator's confirm ([`Scenes::rename`]), logged,
//! as #217's confirmed re-route moves the scenes; nothing is matched by
//! itself.
//!
//! The evidence is #217's identity: the box remembers the old name's last
//! record, and the listed devices of the same box (clock id, else MAC at
//! one address) under another name, on any port (two apps of one PC share
//! its clock id and may swap ports), are compared with the scene's
//! channels for the old name. One that shares none of them is another app.
//! Exactly one other, carrying all of them, is the rename; several, or one
//! carrying only some (renamed and relabelled, or another app), unread, or
//! with nothing to compare, is unsure, never off, so nothing is sent to a
//! name that may be gone. With no record (never read here, or forgotten)
//! the scene's saved address counts: the one listed device at that
//! `ip:port`. Either way the device must carry the scene's channels for
//! the old name, must not be a name the scene uses already, and must be
//! the box of no other old name. A rename that also changed every one of
//! the scene's labels reads as off: nothing tells it from another app.

use std::collections::BTreeMap;

use dcontroller_api as api;
use tracing::{info, warn};

use super::{SceneError, Scenes, listed, live, log_scene, preview_with};
use crate::asked::{Asked, ONE_WRITE};
use crate::carry::store::rename_in_scene;
use crate::change::Changes;
use crate::dante::Shared;
use crate::history::{Store, unix_now};
use crate::known::{self, beside::Beside};
pub use api::renames_words;

/// What a name a scene uses is now, when it is not listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// Off: no listed device of its box may be it (none under another
    /// name, or only other apps sharing none of the scene's channels for
    /// it). It comes back under this name.
    Offline,
    /// Never listed here, and nothing answers at its saved address.
    Unknown,
    /// Renamed outside dcontroller: `new` is surely its box (`by`: how it
    /// is known).
    Renamed { new: String, by: String },
    /// Its box or its saved address answers under another name, but not
    /// surely as it (`why`).
    Unsure { why: String },
}

impl Fate {
    /// The scene's warning about it, when its box answers under another name.
    pub fn scene_line(&self, old: &str) -> Option<String> {
        match self {
            Fate::Renamed { new, by } => Some(format!(
                "{old} is {new} now (renamed outside dcontroller, {by}): its rows are not set \
                 until the scene takes the new name"
            )),
            Fate::Unsure { why } => Some(format!(
                "{old} is not on the network under that name ({why}): its rows are not set"
            )),
            Fate::Offline | Fate::Unknown => None,
        }
    }

    /// A row's warning when it is the row's receiver, renamed away.
    pub fn receiver_line(&self) -> Option<String> {
        match self {
            Fate::Renamed { new, .. } => Some(format!(
                "the receiver is {new} now: this row cannot be set until the scene takes the new name"
            )),
            Fate::Unsure { why } => Some(format!(
                "the receiver is not on the network under that name ({why}): this row cannot be set"
            )),
            Fate::Offline | Fate::Unknown => None,
        }
    }

    /// A row's warning when it is the row's source and the row is held.
    pub fn source_line(&self, old: &str) -> Option<String> {
        match self {
            Fate::Renamed { new, .. } => Some(format!(
                "source {old} is {new} now: not sent until the scene takes the new name"
            )),
            Fate::Unsure { why } => Some(format!(
                "source {old} is not on the network under that name ({why}): not sent"
            )),
            Fate::Unknown => Some(format!("source {old} is not on the network: not sent")),
            Fate::Offline => None,
        }
    }
}

/// The fate of each name a scene uses that is not listed now, by its
/// lower-case name (with the scene's spelling).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fates(BTreeMap<String, (String, Fate)>);

impl Fates {
    /// The fate of `name`; `None` when it is listed (or the scene does not
    /// use it).
    pub fn of(&self, name: &str) -> Option<&Fate> {
        self.0.get(&name.to_ascii_lowercase()).map(|(_, f)| f)
    }

    /// Surely renamed: as a receiver it is not waited for under this name,
    /// and its rows are held. An unsure one still waits (nothing can be sent
    /// to a receiver that is not listed anyway).
    pub fn renamed(&self, name: &str) -> bool {
        matches!(self.of(name), Some(Fate::Renamed { .. }))
    }

    /// Its box answers under another name (renamed or unsure): the scene's
    /// warning says it.
    pub fn away(&self, name: &str) -> bool {
        matches!(
            self.of(name),
            Some(Fate::Renamed { .. } | Fate::Unsure { .. })
        )
    }

    /// A row with it as its source is held: its box answers under another
    /// name, or it was never on the network here.
    pub fn holds_source(&self, name: &str) -> bool {
        self.away(name) || matches!(self.of(name), Some(Fate::Unknown))
    }

    /// Each name away with its fate, by name.
    pub fn away_names(&self) -> impl Iterator<Item = (&str, &Fate)> {
        self.0
            .values()
            .filter(|(_, f)| matches!(f, Fate::Renamed { .. } | Fate::Unsure { .. }))
            .map(|(n, f)| (n.as_str(), f))
    }

    /// The renames matched, by old name.
    pub fn renames(&self) -> Vec<api::SceneRename> {
        self.0
            .values()
            .filter_map(|(old, f)| match f {
                Fate::Renamed { new, by } => Some(api::SceneRename {
                    old: old.clone(),
                    new: new.clone(),
                    by: by.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

/// Every name `scene` uses (its receivers, its rows' receivers and
/// sources), the first spelling of each, case aside.
fn used_names(scene: &api::Scene) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let names = scene
        .devices
        .iter()
        .chain(scene.rows.iter().map(|r| &r.rx_device))
        .chain(
            scene
                .rows
                .iter()
                .filter_map(|r| r.source.as_ref().map(|s| &s.device)),
        );
    for n in names {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.clone());
        }
    }
    out
}

/// Where a name not listed now may have gone.
enum Lead<'a> {
    Fate(Fate),
    /// One listed device answers as its box: `place` says where (an unsure
    /// fate's words), `by` how (a match's).
    One {
        dev: &'a api::Device,
        place: String,
        by: String,
    },
}

fn names_of(devices: &[&api::Device]) -> String {
    let mut n: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    n.sort_unstable();
    n.join(" and ")
}

/// The lead for `old`: its remembered record first (#217's identity), else
/// the scene's saved address.
fn lead<'a>(
    scene: &api::Scene,
    devices: &'a api::Devices,
    known: &[(api::Device, i64)],
    beside: &Beside,
    absent: &[api::Absent],
    old: &str,
) -> Lead<'a> {
    if let Some((rec, seen)) = known.iter().find(|(d, _)| d.name.eq_ignore_ascii_case(old)) {
        return by_record(scene, devices, known, beside, (rec, *seen), old);
    }
    if absent
        .iter()
        .any(|a| a.device.name.eq_ignore_ascii_case(old))
    {
        return Lead::Fate(Fate::Offline);
    }
    let Some(at) = scene
        .addresses
        .iter()
        .find(|a| a.device.eq_ignore_ascii_case(old) && !a.address.is_empty())
        .map(|a| a.address.as_str())
    else {
        return Lead::Fate(Fate::Unknown);
    };
    let there: Vec<&api::Device> = devices.devices.iter().filter(|l| l.address == at).collect();
    match there.as_slice() {
        [] => Lead::Fate(Fate::Unknown),
        [one] => Lead::One {
            dev: one,
            place: format!("its saved address {at}"),
            by: format!("the one device at the scene's saved address {at}"),
        },
        many => Lead::Fate(Fate::Unsure {
            why: format!("its saved address {at} answers as {}", names_of(many)),
        }),
    }
}

/// How a device stands to the scene's channels for a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rel {
    /// All of them: as a receiver each row's RX number with its label, as
    /// a source each TX label a row asks for.
    All,
    /// Some of them.
    Some,
    /// None of them: another app.
    None,
    /// Its channels are not read yet.
    Unread,
    /// No row names the name: nothing to compare.
    Nothing,
}

impl Rel {
    /// Why a device so related is not surely the old name.
    fn why(self) -> &'static str {
        match self {
            Rel::All => "which the scene names too",
            Rel::Some | Rel::None => "whose channels differ from the scene's",
            Rel::Unread => "whose channels are not read yet",
            Rel::Nothing => "with no channel of the scene to compare",
        }
    }
}

/// How `dev` stands to the scene's channels for `old`.
fn relation(scene: &api::Scene, old: &str, dev: &api::Device) -> Rel {
    let rx: Vec<&api::SceneRow> = scene
        .rows
        .iter()
        .filter(|r| r.rx_device.eq_ignore_ascii_case(old))
        .collect();
    let tx: Vec<&str> = scene
        .rows
        .iter()
        .filter_map(|r| r.source.as_ref())
        .filter(|s| s.device.eq_ignore_ascii_case(old))
        .map(|s| s.channel.as_str())
        .collect();
    if rx.is_empty() && tx.is_empty() {
        return Rel::Nothing;
    }
    let Some(ch) = dev.channels.as_ref() else {
        return Rel::Unread;
    };
    let hits = rx
        .iter()
        .filter(|r| {
            ch.rx
                .iter()
                .any(|c| c.channel == r.rx_channel && c.label.eq_ignore_ascii_case(&r.rx_label))
        })
        .count()
        + tx.iter()
            .filter(|l| ch.tx.iter().any(|c| c.label.eq_ignore_ascii_case(l)))
            .count();
    match hits {
        0 => Rel::None,
        n if n == rx.len() + tx.len() => Rel::All,
        _ => Rel::Some,
    }
}

/// The lead of a remembered name (#217's identity): every listed device of
/// its box under another name, on any port, that may be it (one sharing
/// none of the scene's channels for it is another app, and so is one that
/// was listed `beside` it, #337). Exactly one, with
/// all of them, is it; any other one, or several, is unsure. With none, a
/// record of its box listed later that may be it (off now) is unsure; else
/// it is off.
fn by_record<'a>(
    scene: &api::Scene,
    devices: &'a api::Devices,
    known: &[(api::Device, i64)],
    beside: &Beside,
    (rec, seen): (&api::Device, i64),
    old: &str,
) -> Lead<'a> {
    let port = known::port(&rec.address).unwrap_or("?");
    let of_box = |d: &api::Device| {
        !d.name.eq_ignore_ascii_case(old)
            && known::same_box(rec, d)
            && !beside.two_apps(old, &d.name)
    };
    let may: Vec<(&api::Device, Rel)> = devices
        .devices
        .iter()
        .filter(|d| of_box(d))
        .map(|d| (d, relation(scene, old, d)))
        .filter(|(_, r)| *r != Rel::None)
        .collect();
    let unsure = |why: String| Lead::Fate(Fate::Unsure { why });
    let names =
        |v: &[(&api::Device, Rel)]| names_of(&v.iter().map(|(d, _)| *d).collect::<Vec<_>>());
    match may.as_slice() {
        [(one, Rel::All)] => {
            let at = known::port(&one.address).unwrap_or("?");
            Lead::One {
                dev: one,
                place: "its box".to_owned(),
                by: if at == port {
                    format!("the same box on ARC port {port}")
                } else {
                    format!("the same box with the scene's channels, on ARC port {at} now")
                },
            }
        }
        [(one, rel)] => unsure(format!("its box answers as {}, {}", one.name, rel.why())),
        [] => {
            let later: Vec<&api::Device> = known
                .iter()
                .filter(|(d, at)| {
                    *at > seen
                        && of_box(d)
                        && listed(devices, &d.name).is_none()
                        && relation(scene, old, d) != Rel::None
                })
                .map(|(d, _)| d)
                .collect();
            if later.is_empty() {
                Lead::Fate(Fate::Offline)
            } else {
                unsure(format!(
                    "its box was listed later as {}, which is offline",
                    names_of(&later)
                ))
            }
        }
        many if many
            .iter()
            .all(|(d, _)| known::port(&d.address) == Some(port)) =>
        {
            unsure(format!(
                "its box answers on ARC port {port} as {}",
                names(many)
            ))
        }
        many if many.iter().all(|(_, r)| *r == Rel::All) => unsure(format!(
            "its box answers with the scene's channels as {}",
            names(many)
        )),
        many => unsure(format!("its box answers as {}", names(many))),
    }
}

/// Why `dev` is not surely `old`: the scene uses its name already, its
/// channels are not read, or they lack the scene's labels for `old`.
fn doubt(
    scene: &api::Scene,
    used: &[String],
    old: &str,
    dev: &api::Device,
) -> Option<&'static str> {
    if used.iter().any(|n| n.eq_ignore_ascii_case(&dev.name)) {
        return Some(Rel::All.why());
    }
    match relation(scene, old, dev) {
        Rel::All => None,
        r => Some(r.why()),
    }
}

/// The fate of each name `scene` uses that `devices` does not list, from
/// the remembered devices `known` and the absent ones (`known::absent_in`
/// of them), with no record of which were listed side by side.
pub fn resolve(
    scene: &api::Scene,
    devices: &api::Devices,
    known: &[(api::Device, i64)],
    absent: &[api::Absent],
) -> Fates {
    resolve_beside(scene, devices, known, &Beside::default(), absent)
}

/// [`resolve`] with the devices known to be two apps of one box.
fn resolve_beside(
    scene: &api::Scene,
    devices: &api::Devices,
    known: &[(api::Device, i64)],
    beside: &Beside,
    absent: &[api::Absent],
) -> Fates {
    let used = used_names(scene);
    let leads: Vec<(String, Lead<'_>)> = used
        .iter()
        .filter(|n| listed(devices, n).is_none())
        .map(|n| (n.clone(), lead(scene, devices, known, beside, absent, n)))
        .collect();
    let mut out = BTreeMap::new();
    for (old, l) in &leads {
        let fate = match l {
            Lead::Fate(f) => f.clone(),
            Lead::One { dev, place, by } => {
                let others: Vec<&str> = leads
                    .iter()
                    .filter(|(o, x)| {
                        o != old && matches!(x, Lead::One { dev: d, .. } if d.name.eq_ignore_ascii_case(&dev.name))
                    })
                    .map(|(o, _)| o.as_str())
                    .collect();
                let why = if others.is_empty() {
                    doubt(scene, &used, old, dev).map(str::to_owned)
                } else {
                    Some(format!("which {} matches too", others.join(" and ")))
                };
                match why {
                    None => Fate::Renamed {
                        new: dev.name.clone(),
                        by: by.clone(),
                    },
                    Some(w) => Fate::Unsure {
                        why: format!("{place} answers as {}, {w}", dev.name),
                    },
                }
            }
        };
        out.insert(old.to_ascii_lowercase(), (old.clone(), fate));
    }
    Fates(out)
}

/// The absent devices and the fates of `scene`'s names against `devices`,
/// from one read of the remembered devices.
pub fn read(
    store: &Store,
    scene: &api::Scene,
    devices: &api::Devices,
) -> Result<(Vec<api::Absent>, Fates), String> {
    let known = store.known()?;
    let beside = store.beside()?;
    let absent = known::absent_in(&known, &beside, &devices.devices, unix_now());
    let fates = resolve_beside(scene, devices, &known, &beside, &absent);
    Ok((absent, fates))
}

/// Refused when a receiver of `kept` (off the network, its rows of `old`
/// kept by a save), or a source of its rows, is surely renamed: the old
/// name would stay beside live rows that name the new one, and "Use new
/// names" could not tell them apart any more (#324).
pub fn none_renamed(old: &api::Scene, fates: &Fates, kept: &[String]) -> Result<(), String> {
    for rx in kept {
        let rows = old.rows.iter();
        let sources = rows
            .filter(|r| r.rx_device.eq_ignore_ascii_case(rx))
            .filter_map(|r| r.source.as_ref())
            .map(|s| s.device.as_str());
        for name in std::iter::once(rx.as_str()).chain(sources) {
            if let Some(Fate::Renamed { new, by }) = fates.of(name) {
                return Err(format!(
                    "{name} is {new} now (renamed outside dcontroller, {by}): preview the scene \
                     and use the new names first, or take {rx} out"
                ));
            }
        }
    }
    Ok(())
}

/// The confirmed renames are the ones found now: the same pairs (old, new),
/// in any order, case aside; none is nothing to confirm.
pub fn same_renames(found: &[api::SceneRename], asked: &[api::SceneRename]) -> bool {
    let norm = |v: &[api::SceneRename]| {
        let mut v: Vec<(String, String)> = v
            .iter()
            .map(|r| (r.old.to_ascii_lowercase(), r.new.to_ascii_lowercase()))
            .collect();
        v.sort();
        v.dedup();
        v
    };
    !found.is_empty() && norm(found) == norm(asked)
}

/// `scene` under the new names of `renames`: every receiver, row and
/// address of an old name renamed (#164's [`rename_in_scene`]), each new
/// name's address as `devices` lists it now, one address per device.
pub fn take_names(
    scene: &api::Scene,
    renames: &[api::SceneRename],
    devices: &api::Devices,
) -> api::Scene {
    let mut s = scene.clone();
    for r in renames {
        rename_in_scene(&mut s, &r.old, &r.new);
    }
    for a in &mut s.addresses {
        if renames
            .iter()
            .any(|r| r.new.eq_ignore_ascii_case(&a.device))
            && let Some(d) = listed(devices, &a.device)
        {
            a.address.clone_from(&d.address);
        }
    }
    let mut seen: Vec<String> = Vec::new();
    s.addresses.retain(|a| {
        let k = a.device.to_ascii_lowercase();
        let first = !seen.contains(&k);
        seen.push(k);
        first
    });
    s
}

/// The rename the operator confirmed (`asked`) against the renames found
/// now: refused unless they are the same; else `scene` under the new names
/// and how many of its rows name an old one.
pub fn rename_of(
    scene: &api::Scene,
    found: &[api::SceneRename],
    asked: &[api::SceneRename],
    devices: &api::Devices,
) -> Result<(api::Scene, usize), String> {
    if !same_renames(found, asked) {
        return Err(format!(
            "the renamed devices are not the ones confirmed ({} found now: {}): preview again",
            found.len(),
            if found.is_empty() {
                "none".to_owned()
            } else {
                renames_words(found)
            }
        ));
    }
    let moved = scene
        .rows
        .iter()
        .filter(|r| {
            found.iter().any(|f| {
                r.rx_device.eq_ignore_ascii_case(&f.old)
                    || r.source
                        .as_ref()
                        .is_some_and(|s| s.device.eq_ignore_ascii_case(&f.old))
            })
        })
        .count();
    Ok((take_names(scene, found, devices), moved))
}

impl Scenes {
    /// The scene takes the new names of the renames the operator confirmed
    /// (#251), when they are exactly the ones found now (its receivers read
    /// live); stored over it and logged with the user. No device is
    /// touched. The answer is the scene's preview under its new names.
    pub fn rename(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        asked: Asked<'_>,
        req: &api::SceneRenames,
    ) -> Result<api::ScenePreview, SceneError> {
        let user = asked.user;
        let _one = self.turn(&asked, ONE_WRITE, "nothing stored, preview again")?;
        info!(%user, name = %req.name, renames = %renames_words(&req.renames), "scene: rename asked");
        let refuse = |m: String| {
            warn!(%user, name = %req.name, message = %m, "scene: rename refused");
            SceneError::Refused(m)
        };
        let scene = store
            .scene(&req.name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| refuse(format!("no scene named {:?}: deleted since?", req.name)))?;
        // The answer reads its services too (#252).
        asked
            .in_time(
                ONE_WRITE + super::settings::read_time(scene.settings.len()),
                "nothing stored, preview again",
            )
            .map_err(refuse)?;
        let (now, _) = live(dante, &scene.devices);
        let (_, fates) = read(store, &scene, &now).map_err(SceneError::Store)?;
        let found = fates.renames();
        let (taken, moved) = rename_of(&scene, &found, &req.renames, &now).map_err(refuse)?;
        let words = renames_words(&found);
        // Stored only over the scene as read: a carried rename or a
        // re-route that moved its names meanwhile is never undone.
        let done = store.replace_scene(&scene, &taken);
        let (ok, message) = match &done {
            Ok(true) => (true, format!("{words}: {moved} rows")),
            Ok(false) => (
                false,
                format!("{words}: not stored, the scene changed or went since"),
            ),
            Err(e) => (false, format!("{words}: not stored: {e}")),
        };
        info!(%user, name = %scene.name, ok, %message, "scene: rename");
        log_scene(changes, user, "rename", &scene.name, ok, message);
        match done {
            Ok(true) => {}
            Ok(false) => {
                return Err(SceneError::Refused(format!(
                    "the scene {:?} changed or was deleted since the preview: preview again",
                    req.name
                )));
            }
            Err(e) => return Err(SceneError::Store(e)),
        }
        // Its receivers under their new names, read live for the preview.
        let (now, unread) = live(dante, &taken.devices);
        let (absent, fates) = read(store, &taken, &now).map_err(SceneError::Store)?;
        let mut p = preview_with(&taken, &now, &absent, &fates);
        for u in &unread {
            super::compare::push_once(
                &mut p.warnings,
                format!("{u} did not answer the read: its rows will not be sent"),
            );
        }
        p.settings = self.preview_settings(&taken);
        Ok(p)
    }
}
