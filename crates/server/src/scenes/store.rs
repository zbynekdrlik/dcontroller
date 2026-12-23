//! The scenes' table in the history DB (schema step 12): one row per
//! scene, its rows and addresses as JSON.

use dcontroller_api as api;
use rusqlite::{OptionalExtension, params};
use tracing::warn;

use super::SceneError;
use crate::history::Store;

/// The last switch's name, when (unix s), by whom, and its receivers
/// waiting to come online (#252).
pub type LastWaiting = (String, i64, String, Vec<String>);

impl Store {
    /// Every saved scene, the newest first.
    pub fn scenes(&self) -> Result<Vec<api::Scene>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT name, body FROM scene ORDER BY saved_at DESC, name")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (name, body) = row.map_err(|e| e.to_string())?;
            match serde_json::from_str::<api::Scene>(&body) {
                Ok(s) => out.push(s),
                Err(e) => {
                    warn!(scene = %name, error = %e, "scenes: a stored scene does not parse, skipped")
                }
            }
        }
        Ok(out)
    }

    /// The scene named `name` (case aside).
    pub fn scene(&self, name: &str) -> Result<Option<api::Scene>, String> {
        let body: Option<String> = self
            .conn()
            .query_row(
                "SELECT body FROM scene WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        body.map(|b| serde_json::from_str(&b).map_err(|e| format!("scene {name:?}: {e}")))
            .transpose()
    }

    /// Stores a new scene; a name in use (case aside) is refused.
    pub fn add_scene(&self, s: &api::Scene) -> Result<(), SceneError> {
        let body = serde_json::to_string(s).map_err(|e| SceneError::Store(e.to_string()))?;
        let n = self
            .conn()
            .execute(
                "INSERT OR IGNORE INTO scene (name, saved_at, saved_by, body) VALUES (?1, ?2, ?3, ?4)",
                params![s.name, i64::try_from(s.saved_at).unwrap_or(0), s.saved_by, body],
            )
            .map_err(|e| SceneError::Store(e.to_string()))?;
        if n == 0 {
            return Err(SceneError::Refused(format!(
                "a scene named {:?} exists already",
                s.name
            )));
        }
        Ok(())
    }

    /// Stores `now` over `read`, the scene of its name as the save read it,
    /// the one saved at `over` as the operator confirmed; under its stored
    /// name, and the last switch to it stays (#252): the box goes on
    /// following it. The replaced one.
    pub fn save_over(
        &self,
        now: &mut api::Scene,
        _read: Option<&api::Scene>,
        over: u64,
    ) -> Result<api::Scene, SceneError> {
        let was = self.scene(&now.name).map_err(SceneError::Store)?;
        if let Some(was) = was {
            now.name.clone_from(&was.name);
            if was.saved_at == over && self.replace_scene(&was, now).map_err(SceneError::Store)? {
                return Ok(was);
            }
        }
        Err(SceneError::Refused(format!(
            "the scene {:?} was saved again or deleted since: look at it again",
            now.name
        )))
    }

    /// Stores `now` over the scene of its name (case aside) while it is
    /// still `was`, the scene as read before the confirmed new names (#251):
    /// a carried rename (#164) or a re-route (#217) that moved its names
    /// meanwhile is never undone. One connection and one transaction, so no
    /// other write of this store lands between the check and the write.
    /// Whether it was stored.
    pub fn replace_scene(&self, was: &api::Scene, now: &api::Scene) -> Result<bool, String> {
        let body = serde_json::to_string(now).map_err(|e| e.to_string())?;
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT body FROM scene WHERE name = ?1",
                params![was.name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let same = stored
            .and_then(|b| serde_json::from_str::<api::Scene>(&b).ok())
            .is_some_and(|s| &s == was);
        if !same {
            warn!(scene = %was.name, "scenes: not stored, the scene changed or went since it was read");
            return Ok(false);
        }
        let n = tx
            .execute(
                "UPDATE scene SET body = ?2, saved_at = ?3, saved_by = ?4 WHERE name = ?1",
                params![
                    was.name,
                    body,
                    i64::try_from(now.saved_at).unwrap_or(0),
                    now.saved_by
                ],
            )
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(n == 1)
    }

    /// Every stored scene's name, also of one whose body does not parse.
    pub fn scene_names(&self) -> Result<Vec<String>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT name FROM scene")
            .map_err(|e| e.to_string())?;
        q.query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<String>, _>>()
            .map_err(|e| e.to_string())
    }

    /// Remembers the last scene switched to, with nothing waiting yet.
    pub fn set_last_switch(&self, name: &str, at: i64, user: &str) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT INTO scene_last (id, name, at, user, waiting, services) VALUES (1, ?1, ?2, ?3, '[]', '[]')
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, at = excluded.at,
                     user = excluded.user, waiting = '[]', services = '[]'",
                params![name, at, user],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The receivers of the switch to `name` at `at` that wait to come
    /// online (#252). Another (older) switch's follow writes nothing:
    /// whether it was stored.
    pub fn set_last_waiting(
        &self,
        name: &str,
        at: i64,
        waiting: &[String],
    ) -> Result<bool, String> {
        let body = serde_json::to_string(waiting).map_err(|e| e.to_string())?;
        self.conn()
            .execute(
                "UPDATE scene_last SET waiting = ?3 WHERE id = 1 AND name = ?1 AND at = ?2",
                params![name, at, body],
            )
            .map(|n| n == 1)
            .map_err(|e| e.to_string())
    }

    /// The receivers of the last switch that wait to come online.
    pub fn last_waiting(&self) -> Result<Vec<String>, String> {
        let body: Option<String> = self
            .conn()
            .query_row("SELECT waiting FROM scene_last WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?;
        match body {
            None => Ok(Vec::new()),
            Some(b) => serde_json::from_str(&b).map_err(|e| format!("scene_last waiting: {e}")),
        }
    }

    /// The last switch with its waiting receivers, read in one go (a switch
    /// in between cannot mix two).
    pub fn last_switch_waiting(&self) -> Result<Option<LastWaiting>, String> {
        let row: Option<(String, i64, String, String)> = self
            .conn()
            .query_row(
                "SELECT name, at, user, waiting FROM scene_last WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        row.map(|(name, at, user, w)| {
            serde_json::from_str(&w)
                .map(|w| (name, at, user, w))
                .map_err(|e| format!("scene_last waiting: {e}"))
        })
        .transpose()
    }

    /// The services (by id) of the switch to `name` at `at` that wait to
    /// answer (#252). Whether it was stored, as [`Store::set_last_waiting`].
    pub fn set_settings_waiting(
        &self,
        name: &str,
        at: i64,
        services: &[String],
    ) -> Result<bool, String> {
        let body = serde_json::to_string(services).map_err(|e| e.to_string())?;
        self.conn()
            .execute(
                "UPDATE scene_last SET services = ?3 WHERE id = 1 AND name = ?1 AND at = ?2",
                params![name, at, body],
            )
            .map(|n| n == 1)
            .map_err(|e| e.to_string())
    }

    /// The services of the switch to `name` at `at` that wait to answer;
    /// none once another switch is the last one.
    pub fn settings_waiting(&self, name: &str, at: i64) -> Result<Vec<String>, String> {
        let body: Option<String> = self
            .conn()
            .query_row(
                "SELECT services FROM scene_last WHERE id = 1 AND name = ?1 AND at = ?2",
                params![name, at],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        body.map_or(Ok(Vec::new()), |b| {
            serde_json::from_str(&b).map_err(|e| format!("scene_last services: {e}"))
        })
    }

    /// The last scene switched to: its name, when and by whom.
    pub fn last_switch(&self) -> Result<Option<(String, i64, String)>, String> {
        self.conn()
            .query_row(
                "SELECT name, at, user FROM scene_last WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    /// Deletes a scene. Whether it was there.
    /// The last switch goes with it: a new scene of that name is not the
    /// one switched to.
    pub fn delete_scene(&self, name: &str) -> Result<bool, String> {
        let db = self.conn();
        let n = db
            .execute("DELETE FROM scene WHERE name = ?1", params![name])
            .map_err(|e| e.to_string())?;
        db.execute(
            "DELETE FROM scene_last WHERE name = ?1 COLLATE NOCASE",
            params![name],
        )
        .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }
}
