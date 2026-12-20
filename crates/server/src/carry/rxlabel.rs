//! An RX label renamed through dcontroller (#164): a saved scene keeps each
//! receiver channel's label (`SceneRow.rx_label`), which the scene's
//! preview compares with the live one ("the channel is labelled … now")
//! and #251's rename evidence reads. So a rename's label, as the device
//! reads it back, goes into every row of that channel, all or nothing, and
//! is logged. Nothing subscribes by an RX label: the rows' sources stay.

use dcontroller_api as api;
use rusqlite::params;
use tracing::{info, warn};

use super::channel::moved_text;
use crate::asked::{Asked, ONE_WRITE};
use crate::change::Changes;
use crate::history::{Store, unix_now};

/// Every row of `scene` for RX `channel` of `device` (its name case aside)
/// takes `label`; how many changed (a row that reads it already is none).
pub fn relabel_in_scene(scene: &mut api::Scene, device: &str, channel: u16, label: &str) -> usize {
    let mut n = 0;
    for r in scene
        .rows
        .iter_mut()
        .filter(|r| r.rx_channel == channel && r.rx_device.eq_ignore_ascii_case(device))
    {
        if r.rx_label != label {
            label.clone_into(&mut r.rx_label);
            n += 1;
        }
    }
    n
}

/// `POST /api/rename`: an RX label's rename and its scene rows, or a TX
/// label's bare reset.
pub fn rename(s: &crate::Shared, asked: Asked<'_>, req: &api::Rename) -> api::ChangeResult {
    // Only an RX label has scene rows to change: a scene switch reads them,
    // so the label and its rows change between two switches.
    let switch = matches!(req.target, api::RenameTarget::Rx(_)).then(|| s.scenes.hold());
    if switch.is_some()
        && let Err(message) = asked.in_time(ONE_WRITE, "nothing changed, ask again")
    {
        return api::ChangeResult {
            ok: false,
            message,
            channel: None,
        };
    }
    let (mut r, after) = s.changes.rename_read(&s.dante, asked.user, req);
    if let (true, api::RenameTarget::Rx(c), Some(label)) = (r.ok, req.target, after) {
        follow(
            &s.history,
            &s.changes,
            asked.user,
            &req.device,
            c,
            &label,
            &mut r,
        );
    }
    r
}

/// After RX `channel` of `device` read back `label` from a rename: its
/// scene rows take the label, logged as their own `scene rx label` entry,
/// and the answer `r` says so. Rows that kept the old label stay a failed
/// entry of their own; the answer stays ok, since the device took the
/// label (its "Not changed:" would say otherwise).
pub fn follow(
    store: &Store,
    changes: &Changes,
    user: &str,
    device: &str,
    channel: u16,
    label: &str,
    r: &mut api::ChangeResult,
) {
    let (ok, message) = match store.relabel_rx(device, channel, label) {
        Ok(changed) if changed.is_empty() => return,
        Ok(changed) => (true, moved_text(&changed)),
        Err(e) => {
            warn!(%device, channel, %label, error = %e, "rx label: the scene rows kept the old label");
            (false, format!("scene rows kept the old label: {e}"))
        }
    };
    changes.log_made(&api::ChangeEntry {
        at: u64::try_from(unix_now()).unwrap_or(0),
        user: user.to_owned(),
        kind: "rename".to_owned(),
        what: "scene rx label".to_owned(),
        rx_device: device.to_owned(),
        rx_channel: channel,
        rx_label: label.to_owned(),
        name_asked: Some(label.to_owned()),
        name_after: Some(label.to_owned()),
        ok,
        message: message.clone(),
        ..api::ChangeEntry::default()
    });
    r.message = format!("{}; {message}", r.message);
}

impl Store {
    /// Every saved scene's rows for RX `channel` of `device` take `label`,
    /// all or nothing; the scenes changed and how many rows each.
    pub fn relabel_rx(
        &self,
        device: &str,
        channel: u16,
        label: &str,
    ) -> Result<Vec<(String, usize)>, String> {
        let e = |err: rusqlite::Error| err.to_string();
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let bodies: Vec<(String, String)> = {
            let mut q = tx.prepare("SELECT name, body FROM scene").map_err(e)?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(e)?
                .collect::<Result<_, _>>()
                .map_err(e)?
        };
        let mut changed = Vec::new();
        for (name, body) in bodies {
            let mut scene = match serde_json::from_str::<api::Scene>(&body) {
                Ok(s) => s,
                Err(err) => {
                    warn!(scene = %name, error = %err, "rx label: a stored scene does not parse, left as it is");
                    continue;
                }
            };
            let n = relabel_in_scene(&mut scene, device, channel, label);
            if n == 0 {
                continue;
            }
            let body = serde_json::to_string(&scene).map_err(|err| err.to_string())?;
            tx.execute(
                "UPDATE scene SET body = ?2 WHERE name = ?1",
                params![name, body],
            )
            .map_err(e)?;
            changed.push((name, n));
        }
        tx.commit().map_err(e)?;
        if !changed.is_empty() {
            info!(%device, channel, %label, ?changed, "rx label: the scene rows took the new label");
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(device: &str, channel: u16, label: &str) -> api::SceneRow {
        api::SceneRow {
            rx_device: device.into(),
            rx_channel: channel,
            rx_label: label.into(),
            source: Some(api::Source {
                channel: "PA L".into(),
                device: "foh".into(),
            }),
        }
    }

    fn scene(name: &str, rows: Vec<api::SceneRow>) -> api::Scene {
        api::Scene {
            name: name.into(),
            rows,
            ..api::Scene::default()
        }
    }

    #[test]
    fn the_rows_of_that_receiver_channel_take_the_label_and_nothing_else_moves() {
        let st = Store::memory().unwrap();
        st.add_scene(&scene(
            "snv",
            vec![
                row("mbc-snv", 1, "Repro L"),
                row("mbc-snv", 2, "Repro R"),
                row("tascam", 1, "Repro L"),
            ],
        ))
        .unwrap();
        st.add_scene(&scene("mixed", vec![row("MBC-SNV", 1, "Repro L")]))
            .unwrap();
        st.add_scene(&scene("pp", vec![row("dsg", 1, "Repro L")]))
            .unwrap();
        let mut changed = st.relabel_rx("mbc-snv", 1, "PA L").unwrap();
        changed.sort();
        assert_eq!(
            changed,
            vec![("mixed".to_string(), 1), ("snv".to_string(), 1)]
        );
        let labels = |s: &str| -> Vec<(String, u16, String)> {
            st.scene(s)
                .unwrap()
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.rx_device, r.rx_channel, r.rx_label))
                .collect()
        };
        assert_eq!(
            labels("snv"),
            vec![
                ("mbc-snv".into(), 1, "PA L".into()),
                ("mbc-snv".into(), 2, "Repro R".into()),
                ("tascam".into(), 1, "Repro L".into()),
            ]
        );
        // The row keeps the device's spelling; its source is untouched.
        assert_eq!(labels("mixed"), vec![("MBC-SNV".into(), 1, "PA L".into())]);
        assert_eq!(
            st.scene("mixed").unwrap().unwrap().rows[0].source,
            row("x", 1, "x").source
        );
        assert_eq!(labels("pp"), vec![("dsg".into(), 1, "Repro L".into())]);
        // Done once: a second time changes nothing.
        assert_eq!(st.relabel_rx("mbc-snv", 1, "PA L").unwrap(), vec![]);
    }
}
