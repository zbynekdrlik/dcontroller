//! Who each service said it is when it last answered (#345), kept on disk
//! across restarts and deploys: its app, its version and its machine. A PC
//! that is off when the server starts keeps its name, where the Map would
//! head its boxes with bare addresses until it is switched on. One file
//! (`services/kept.rs`), `services-seen.json`, by service id.
//!
//! Nothing of its state is kept: a service not asked yet reads so, and one
//! that does not answer has no health, problem or status of an earlier run.
//! An address that is asked no more keeps its entry: who was there last is
//! asked again once a list or the config names it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use dcontroller_api::service as svc;

use super::{Services, kept};

/// The file's name, beside the history DB.
pub const FILE: &str = "services-seen.json";

/// Who a service says it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub app: Option<String>,
    pub version: Option<String>,
    pub machine: Option<svc::ServiceMachine>,
}

/// Every service's, by its id in lower case.
type All = BTreeMap<String, Seen>;

/// Who the services were when they last answered, in this run or before it.
#[derive(Debug, Default)]
pub(super) struct Memory {
    all: All,
    /// Its file; `None`: in memory only (tests).
    file: Option<PathBuf>,
    /// It holds something its file does not.
    changed: bool,
}

impl Seen {
    /// Who `s`, an answer, says it is.
    pub(super) fn of(s: &svc::Service) -> Seen {
        Seen {
            app: s.app.clone(),
            version: s.version.clone(),
            machine: s.machine.clone(),
        }
    }

    /// The same, the order of its machine's addresses aside.
    fn same(&self, other: &Seen) -> bool {
        let sorted = |s: &Seen| {
            let mut s = s.clone();
            if let Some(m) = &mut s.machine {
                m.addresses.sort();
            }
            s
        };
        sorted(self) == sorted(other)
    }

    /// Puts it into `s`, a service that has not answered in this run.
    fn put(&self, s: &mut svc::Service) {
        s.app.clone_from(&self.app);
        s.version.clone_from(&self.version);
        s.machine.clone_from(&self.machine);
    }
}

impl Services {
    /// Keeps who the services are in `FILE` beside `history_db`: what it
    /// holds of the configured ones (the id's case aside) names them until
    /// they answer.
    pub(super) fn keep_seen_beside(self, history_db: &Path) -> Self {
        let file = history_db.with_file_name(FILE);
        let all = kept::load::<All>(&file, "seen services").unwrap_or_else(|e| {
            warn!(error = %e, "services: who they were not loaded; the next reads fill it");
            All::new()
        });
        info!(file = %file.display(), services = all.len(), "services: who they were loaded");
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Memory {
            all,
            file: Some(file),
            changed: false,
        };
        {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            for s in slots.iter_mut() {
                self.recall(&mut s.service, None);
            }
        }
        self
    }

    /// Names `s`, a service not asked yet, as it was when it last answered;
    /// `listed`: the app the list that found it says, which another one seen
    /// there before is not.
    pub(super) fn recall(&self, s: &mut svc::Service, listed: Option<&str>) {
        let memory = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let seen = memory.all.get(&s.id.to_lowercase()).filter(|x| {
            listed.is_none_or(|l| x.app.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(l)))
        });
        if let Some(x) = seen {
            x.put(s);
        }
    }

    /// Remembers who `id` says it is now.
    pub(super) fn saw(&self, id: &str, seen: Seen) {
        let mut memory = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let id = id.to_lowercase();
        if !memory.all.get(&id).is_some_and(|x| x.same(&seen)) {
            memory.all.insert(id, seen);
            memory.changed = true;
        }
    }

    /// Writes its file when it changed: once a round, however many services
    /// were heard for the first time in it.
    pub(super) fn save_seen(&self) {
        let (file, all) = {
            let mut memory = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            if !std::mem::take(&mut memory.changed) {
                return;
            }
            let Some(file) = memory.file.clone() else {
                return;
            };
            (file, memory.all.clone())
        };
        match kept::save(&file, &all) {
            Ok(()) => debug!(file = %file.display(), "services: who they are written"),
            Err(e) => warn!(error = %e, "services: who they are not written"),
        }
    }
}
