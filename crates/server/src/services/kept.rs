//! What the services' reader keeps on disk across restarts and deploys:
//! one JSON file per thing kept, beside the server's other state (the
//! history DB's directory: `/var/lib/mcontrol/` on a box). Read once at
//! start, written whole. A file that cannot be read or written is said in
//! the log by its owner; the memory still holds for this run.

use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// What the file holds, `what` it is in its error's words; none when there
/// is no file yet.
pub(super) fn load<T: DeserializeOwned + Default>(path: &Path, what: &str) -> Result<T, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{} is no {what} file: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{} not read: {e}", path.display())),
    }
}

/// Writes the file whole: a temporary file beside it, on the disk
/// (`sync_all`) before it is renamed over the file, then the directory
/// synced, so neither a crash nor a power cut leaves half a file or an
/// empty one.
pub(super) fn save<T: Serialize>(path: &Path, all: &T) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::Services;
    use super::super::tests::fake::{Fake, serve};
    use mcontrol_api::service as svc;

    /// songs-snv's own status (contract v2), `version` of it.
    fn songs(version: &str, addresses: &[&str]) -> String {
        serde_json::json!({"app": "songplayer", "version": version, "health": "warn",
            "problems": ["no playlist"], "contract": 2, "state": "on", "switchable": true,
            "machine": {"name": "songs-snv", "addresses": addresses}})
        .to_string()
    }

    fn says(f: &std::sync::Mutex<Fake>, status: String) {
        f.lock().unwrap().status = status;
    }

    fn first(s: &Services) -> svc::Service {
        s.snapshot(Instant::now()).remove(0)
    }

    /// SNV 25.12.2026 (#345): songs-snv was off when mcontrol started
    /// again, and the Map called it `10.77.9.26:8940`.
    #[test]
    fn a_pc_that_is_off_when_the_server_starts_keeps_its_name_and_nothing_of_its_state() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("history.db");
        let (at, f) = serve();
        says(&f, songs("2.1.0", &["10.77.9.26", "10.77.7.26"]));
        let start = || Services::new(std::slice::from_ref(&at)).kept_beside(&db);
        start().read_all();

        f.lock().unwrap().off = true;
        let again = start();
        let who = |s: &svc::Service| {
            let m = s.machine.clone().unwrap_or_default();
            (s.app.clone(), s.version.clone(), m.name, m.addresses)
        };
        let songs_snv = (
            Some("songplayer".to_owned()),
            Some("2.1.0".to_owned()),
            "songs-snv".to_owned(),
            vec!["10.77.7.26".to_owned(), "10.77.9.26".to_owned()],
        );
        let s = first(&again);
        assert_eq!(who(&s), songs_snv);
        assert_eq!(s.state(), ("unknown", svc::NOT_ASKED.to_owned()));
        // Asked and silent: who it is, and no reading of the run before.
        again.read_all();
        let s = first(&again);
        assert_eq!(who(&s), songs_snv);
        assert_eq!(s.state().0, "bad");
        assert_eq!((s.health, s.state, s.age_s), (None, None, None));
        assert!(s.problems.is_empty() && s.status.is_null());
    }

    #[test]
    fn a_name_is_written_when_it_changes_and_not_with_every_read() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("history.db");
        let file = dir.path().join("services-seen.json");
        let (at, f) = serve();
        says(&f, songs("2.1.0", &["10.77.9.26", "10.77.7.26"]));
        let s = Services::new(std::slice::from_ref(&at)).kept_beside(&db);
        s.read_all();
        assert!(file.exists());
        std::fs::remove_file(&file).unwrap();
        // The same again, its addresses in another order: nothing to write.
        s.read_all();
        says(&f, songs("2.1.0", &["10.77.7.26", "10.77.9.26"]));
        s.read_all();
        assert!(!file.exists());
        says(&f, songs("2.1.1", &["10.77.7.26", "10.77.9.26"]));
        s.read_all();
        assert!(std::fs::read_to_string(&file).unwrap().contains("2.1.1"));
        // Asked once and silent: what is on the disk stays.
        f.lock().unwrap().off = true;
        let again = Services::new(std::slice::from_ref(&at)).kept_beside(&db);
        again.read_all();
        assert!(std::fs::read_to_string(&file).unwrap().contains("2.1.1"));
    }

    #[test]
    fn a_file_that_cannot_be_read_leaves_the_services_unnamed_and_is_written_anew() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("history.db");
        let file = dir.path().join("services-seen.json");
        std::fs::write(&file, "{").unwrap();
        let (at, f) = serve();
        says(&f, songs("2.1.0", &[]));
        let s = Services::new(std::slice::from_ref(&at)).kept_beside(&db);
        assert_eq!(first(&s).app, None);
        s.read_all();
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("songs-snv")
        );
    }

    #[test]
    fn a_file_not_written_is_written_with_the_next_round() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        // Its directory cannot be made: a file has its name.
        std::fs::write(&state, "").unwrap();
        let (at, f) = serve();
        says(&f, songs("2.1.0", &[]));
        let s = Services::new(std::slice::from_ref(&at)).kept_beside(&state.join("history.db"));
        s.read_all();
        std::fs::remove_file(&state).unwrap();
        s.read_all();
        let holds = std::fs::read_to_string(state.join("services-seen.json")).unwrap();
        assert!(holds.contains("songs-snv"));
    }

    #[test]
    fn a_write_that_fails_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        // A directory has its name.
        let path = dir.path().join("services-seen.json");
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let failed = super::save(&path, &["songs-snv"]).unwrap_err();
        assert!(failed.contains("services-seen.json"), "{failed}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
