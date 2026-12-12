//! The tally drivers last seen (#246), kept on disk across restarts and
//! deploys: a cambox's light that is switched off is still refused after
//! the server starts again. One JSON file beside the server's other state
//! (the history DB's directory: `/var/lib/dcontroller/tally-drivers.json`
//! on a box), `{"<service id>": {"C": "cambox", "B": "wifi"}}`. Read once
//! at start; written whole whenever a read changes a letter's driver (a
//! temporary file renamed over it). A file that cannot be read or written
//! is said in the log; the memory still holds for this run. The service's
//! own `drivers` (camera-box issue 1587) comes before it once it is live.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};

use super::Services;

/// The file's name, beside the history DB.
pub const FILE: &str = "tally-drivers.json";

/// Every service's drivers: service id, letter, driver.
pub type All = BTreeMap<String, BTreeMap<String, String>>;

/// The file for a server whose history DB is `history_db`: in its
/// directory, next to its other state.
pub fn beside(history_db: &Path) -> PathBuf {
    history_db.with_file_name(FILE)
}

/// What the file holds; none when there is no file yet.
pub fn load(path: &Path) -> Result<All, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{} is no tally drivers file: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(All::new()),
        Err(e) => Err(format!("{} not read: {e}", path.display())),
    }
}

/// Writes the file whole: a temporary file beside it, on the disk
/// (`sync_all`) before it is renamed over the file, then the directory
/// synced, so neither a crash nor a power cut leaves half a file or an
/// empty one.
pub fn save(path: &Path, all: &All) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    let write = |tmp: &Path| -> std::io::Result<()> {
        let mut f = std::fs::File::create(tmp)?;
        std::io::Write::write_all(&mut f, text.as_bytes())?;
        f.sync_all()
    };
    write(&tmp).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("rename to {}: {e}", path.display()))?;
    // The rename itself on the disk: the directory's entry.
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| format!("sync {}: {e}", dir.display()))
}

impl Services {
    /// Keeps the tally drivers in `path` (#246): what it holds for the
    /// configured services (the id's case aside) is their memory from now.
    pub fn keep_drivers_in(mut self, path: PathBuf) -> Self {
        match load(&path) {
            Ok(all) => {
                let mut letters = 0;
                let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
                for s in slots.iter_mut() {
                    if let Some((_, d)) = all
                        .iter()
                        .find(|(id, _)| id.eq_ignore_ascii_case(&s.service.id))
                    {
                        letters += d.len();
                        s.drivers = d.clone();
                        s.service.tally_drivers = d.clone();
                    }
                }
                info!(file = %path.display(), letters, "services: tally drivers loaded");
            }
            Err(e) => {
                warn!(error = %e, "services: tally drivers not loaded; the next reads fill them");
            }
        }
        self.drivers_file = Some(path);
        self
    }

    /// Writes every service's drivers to its file, when there is one.
    pub(super) fn save_drivers(&self) {
        let Some(path) = &self.drivers_file else {
            return;
        };
        let _one = self
            .writing_drivers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let all: All = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| !s.drivers.is_empty())
            .map(|s| (s.service.id.clone(), s.drivers.clone()))
            .collect();
        match save(path, &all) {
            Ok(()) => debug!(file = %path.display(), "services: tally drivers written"),
            Err(e) => warn!(error = %e, "services: tally drivers not written"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drivers_file_reads_back_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = beside(&dir.path().join("state").join("history.db"));
        assert_eq!(path, dir.path().join("state").join(FILE));
        // No file yet: none, no error.
        assert_eq!(load(&path).unwrap(), All::new());
        let all: All = BTreeMap::from([(
            "10.77.9.202:9240".to_owned(),
            BTreeMap::from([
                ("B".to_owned(), "wifi".to_owned()),
                ("C".to_owned(), "cambox".to_owned()),
            ]),
        )]);
        save(&path, &all).unwrap();
        assert_eq!(load(&path).unwrap(), all);
        assert!(!path.with_extension("json.tmp").exists(), "renamed over");
        // Written again whole.
        save(&path, &All::new()).unwrap();
        assert_eq!(load(&path).unwrap(), All::new());
        // A file that is no drivers file is an error, said.
        std::fs::write(&path, "not json").unwrap();
        assert!(
            load(&path)
                .unwrap_err()
                .contains("is no tally drivers file")
        );
    }

    #[test]
    fn a_service_starts_with_the_drivers_its_file_holds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let all: All = BTreeMap::from([
            (
                "TALLY:9240".to_owned(),
                BTreeMap::from([("C".to_owned(), "cambox".to_owned())]),
            ),
            (
                "gone:80".to_owned(),
                BTreeMap::from([("A".to_owned(), "wifi".to_owned())]),
            ),
        ]);
        save(&path, &all).unwrap();
        let s = Services::new(&["tally:9240".to_owned()]).keep_drivers_in(path.clone());
        assert_eq!(s.drivers_of("tally:9240")["C"], "cambox");
        assert_eq!(
            s.snapshot(std::time::Instant::now())[0].tally_drivers["C"],
            "cambox"
        );
        // A write keeps only the configured services' drivers.
        s.save_drivers();
        let back = load(&path).unwrap();
        assert_eq!(back.keys().collect::<Vec<_>>(), ["tally:9240"]);
        // A file that cannot be read leaves an empty memory, no panic.
        std::fs::write(&path, "{").unwrap();
        let s = Services::new(&["tally:9240".to_owned()]).keep_drivers_in(path);
        assert!(s.drivers_of("tally:9240").is_empty());
    }
}
