//! Who each service of the config said it is when it last answered (#345),
//! kept on disk across restarts and deploys: its app, its version and its
//! machine. A PC that is off when the server starts keeps its name, where
//! the Map would head its boxes with bare addresses until it is switched
//! on. One file (`services/kept.rs`), `services-seen.json`, by service id.
//!
//! It names a service and decides nothing. Nothing of its state is kept (a
//! service not asked yet reads so, a silent one has no health, problem or
//! status of an earlier run), and what a machine service lists is held
//! against services that answered in this run only (`found.rs`): a config
//! entry gone out of date never stands in for a service that runs
//! elsewhere.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use dcontroller_api::service as svc;

use super::{Services, kept};

/// The file's name, beside the history DB.
pub const FILE: &str = "services-seen.json";

/// Who a service says it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    app: Option<String>,
    version: Option<String>,
    machine: Option<svc::ServiceMachine>,
}

/// Every service's, by its id.
type All = BTreeMap<String, Seen>;

/// The file, and what it holds.
#[derive(Debug)]
pub(super) struct File {
    path: PathBuf,
    holds: Mutex<All>,
}

impl Seen {
    /// Who `s` said it is; `None` when it never said.
    fn of(s: &svc::Service) -> Option<Seen> {
        let mut seen = Seen {
            app: s.app.clone(),
            version: s.version.clone(),
            machine: s.machine.clone(),
        };
        // Their order says nothing, and is no reason to write the file.
        if let Some(m) = &mut seen.machine {
            m.addresses.sort();
        }
        (seen != Seen::default()).then_some(seen)
    }
}

impl Services {
    /// Keeps who the config's services are in [`FILE`] beside `history_db`:
    /// what it holds of them (the id's case aside) names them until they
    /// answer.
    pub(super) fn keep_seen_beside(mut self, history_db: &Path) -> Self {
        let path = history_db.with_file_name(FILE);
        let holds: All = kept::load(&path, "seen services").unwrap_or_else(|e| {
            warn!(error = %e, "services: who they were not loaded; the next answers fill it");
            All::new()
        });
        {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            for s in slots.iter_mut() {
                let id = &s.service.id;
                if let Some((_, x)) = holds.iter().find(|(k, _)| k.eq_ignore_ascii_case(id)) {
                    s.service.app.clone_from(&x.app);
                    s.service.version.clone_from(&x.version);
                    s.service.machine.clone_from(&x.machine);
                }
            }
        }
        info!(file = %path.display(), services = holds.len(), "services: who they were loaded");
        self.seen = Some(File {
            path,
            holds: Mutex::new(holds),
        });
        self
    }

    /// Writes the file when a service of the config says another app,
    /// version or machine than it holds: at most once a round. One not
    /// written is tried again with the next round, its error said once.
    pub(super) fn save_seen(&self) {
        let Some(file) = &self.seen else {
            return;
        };
        let now: All = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| s.found.is_none())
            .filter_map(|s| Some((s.service.id.clone(), Seen::of(&s.service)?)))
            .collect();
        let mut holds = file.holds.lock().unwrap_or_else(|e| e.into_inner());
        if *holds == now {
            return;
        }
        let failed: Vec<String> = kept::save(&file.path, &now).err().into_iter().collect();
        if failed.is_empty() {
            debug!(file = %file.path.display(), "services: who they are written");
            *holds = now;
        }
        for e in self.unsaid(FILE, "not written", &failed) {
            warn!(error = %e, "services: who they are not written, tried again");
        }
    }
}
