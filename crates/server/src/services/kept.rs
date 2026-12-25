//! What the services' reader keeps on disk across restarts and deploys:
//! one JSON file per thing kept, beside the server's other state (the
//! history DB's directory: `/var/lib/dcontroller/` on a box). Read once at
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
