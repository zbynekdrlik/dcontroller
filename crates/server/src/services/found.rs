//! The services a machine service lists (#260, `docs/rig-service-contract.md`
//! §4): a machine service (`app: machine`) names in its status every rig
//! service its machine can run, `services: [{id, app, status_url}]`, those
//! that are off or down too, so a switched-off or crashed service is still
//! shown; its `GET /api/machines` names the venue's other machine services,
//! `[{name, status_url}]`. Discovery stays config-driven (§6): it starts at
//! the services the box's config names; what they list is read like them,
//! bounded ([`MAX_FOUND`]), and every slot found or dropped is said in the
//! log. A listed `status_url` is taken only in the reader's own shape
//! (`http://host[:port]/api/status`), so a list can name no other request.
//! One slot per app and machine (#259): a listed service whose app the
//! config names on that machine is the config's ([`Services::settled`]). One
//! that does not run is not asked when it is switched off on purpose, or
//! while its machine's problems name its main unit ([`not_running`]); a
//! machine service that stopped answering, or answers with no list
//! ([`Word`]), leaves none of its list out. The services are asked a few
//! at a time (`services::at_once`).

use super::*;

/// How often the venue's machine services are asked (`GET /api/machines`),
/// from the machine services the box's config names.
pub const MACHINES_EVERY: Duration = Duration::from_secs(30);
/// The most services found through machine services, beside the config's.
pub const MAX_FOUND: usize = 64;
/// How often a found service that stopped answering is asked again.
pub const DOWN_EVERY: Duration = Duration::from_secs(15);

/// A machine service's newest answer that lists services, and when it
/// came (#259). A machine service always lists at least itself: an answer
/// with an empty or no `services` says its list could not be read
/// (mediabox-status with its list file unreadable), which is no word on
/// any service. Until it lists again, its last list is asked as while it
/// does not answer, and the count of its answers starts anew.
#[derive(Debug, Clone)]
pub struct Word {
    pub service: svc::Service,
    pub at: Instant,
}

impl Word {
    /// Takes `s`, a machine service's answer of `at`, as its word when it
    /// lists services.
    pub(super) fn take(word: &mut Option<Word>, s: &svc::Service, at: Instant) {
        let lists = s
            .status
            .get("services")
            .and_then(Value::as_array)
            .is_some_and(|l| !l.is_empty());
        if lists && s.app.as_deref() == Some(svc::MACHINE_APP) {
            *word = Some(Word {
                service: s.clone(),
                at,
            });
        }
    }
}

/// Which list of which machine service named a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The machine service, by its id.
    pub by: String,
    pub list: List,
}

/// A machine service's two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// Its status's `services`: what its machine runs.
    Services,
    /// `GET /api/machines`: the venue's other machine services.
    Machines,
}

/// One entry of a list: the id it reads at, and what the list says it is
/// (a service's app, a machine service's machine).
pub type Listed = (String, Option<String>);

/// A machine service's `GET /api/machines` as read: its entries and the
/// ones not taken, with why ([`machines_listed`]); `Err` when not read.
pub type Venue = Result<(Vec<Listed>, Vec<String>), String>;

/// The cache key of `by`'s `list`.
fn key(by: &str, list: List) -> String {
    format!("{} {list:?}", by.to_lowercase())
}

/// The id (`host:port`) a listed `status_url` reads at: only
/// `http://host[:port]/api/status`, the path the reader asks; `Err` with
/// why for anything else.
pub fn listed_id(url: &str) -> Result<String, String> {
    let rest = url
        .trim()
        .strip_prefix("http://")
        .ok_or_else(|| format!("status_url {url:?} is no http:// URL"))?;
    let at = rest
        .strip_suffix("/api/status")
        .ok_or_else(|| format!("status_url {url:?} does not end in /api/status"))?;
    address(at).map_err(|e| format!("status_url {url:?}: {e}"))
}

/// A machine service's status `services`: each entry's id (by its
/// `status_url`) and app, in its order, each id once; the entries not
/// taken, with why. No list: none.
pub fn services_listed(status: &Value) -> (Vec<Listed>, Vec<String>) {
    let mut listed: Vec<Listed> = Vec::new();
    let mut bad = Vec::new();
    for entry in status
        .get("services")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let app = entry
            .get("app")
            .and_then(Value::as_str)
            .filter(|a| !a.is_empty())
            .map(str::to_owned);
        match entry
            .get("status_url")
            .and_then(Value::as_str)
            .map(listed_id)
        {
            Some(Ok(id)) if !listed.iter().any(|(x, _)| x.eq_ignore_ascii_case(&id)) => {
                listed.push((id, app));
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => bad.push(e),
            None => bad.push(format!("{entry} names no status_url")),
        }
    }
    (listed, bad)
}

/// Why a listed service that does not run needs no row of its own (#259).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// Its machine's `problems` name it now: the machine's row says it.
    Named,
    /// Switched off on purpose: nothing is wrong.
    Off,
    /// It stands aside, held back by its own start condition (#353) or
    /// because OBS has its place (#454): nothing is wrong.
    Aside,
}

/// The services of `machine`'s list that do not run and need no row of
/// their own, by the id they read at (#259, contract v2 §4): a service that
/// died keeps its row unless somebody else says the same. `active` (the
/// state of the service's main unit, as systemd says it) is a word for
/// stopped, the machine read neither a `state` nor a `health` of it, and
/// either it is switched off on purpose (`inactive`, its main unit
/// `disabled` or `masked`: tested first, whatever its other units do) or
/// the machine's `problems` name its main unit (an `<id>:` line with the
/// unit's name in it; a line of a side unit, or one that names no unit,
/// does not say that it does not run). mediabox-status names only a unit
/// that starts at boot (and one not installed or not read): a `static`
/// unit that failed, or one whose `enabled` it cannot read (OBS's, the
/// operator's user unit), is dead with no problem said, so it is asked and
/// says so itself. An `inactive` one that starts at boot and that it does
/// not name, though its answer carries the list `problems`, stands aside, held back by its own start condition (#353:
/// cam2's intercom while the rig stands in TEST): off on purpose too. One
/// whose status the machine read answers (switched off by its own state,
/// §3, or running outside its unit): its row is where it is seen and
/// switched on. A program whose place OBS has stands aside too
/// ([`obs_has_its_place`]).
pub fn not_running(machine: &svc::Service) -> Vec<(String, Stopped)> {
    let entries = machine.status.get("services").and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let why = stopped(e, machine)?;
            Some((listed_id(word(e, "status_url")?).ok()?, why))
        })
        .collect()
}

/// Why the entry `e` of `machine`'s list does not run and needs no row
/// ([`not_running`]); `None`: it is asked.
fn stopped(e: &Value, machine: &svc::Service) -> Option<Stopped> {
    let active = word(e, "active")?;
    let read = word(e, "state").is_some() || word(e, "health").is_some();
    if read || !STOPPED.contains(&active) {
        return None;
    }
    let listed = e.get("units").and_then(Value::as_array);
    let units: Vec<&Value> = listed.into_iter().flatten().collect();
    // The first of its units is its main one, whose state `active` is.
    let main = units.first();
    let enabled = main.and_then(|u| word(u, "enabled")).unwrap_or("");
    if active == "inactive" && matches!(enabled, "disabled" | "masked") {
        return Some(Stopped::Off);
    }
    let id = word(e, "id")?;
    let problems = &machine.problems;
    let of_it = problems
        .iter()
        .filter_map(|p| p.strip_prefix(id)?.strip_prefix(':'));
    let lines: Vec<&str> = of_it.collect();
    // A problem names it only when it names its main unit: one of a side
    // unit, or in words that name no unit, does not say that the service
    // does not run. With no main unit's name, any problem of it.
    let main = main.and_then(|u| word(u, "name"));
    if lines.iter().any(|l| main.is_none_or(|m| names(l, m))) {
        return Some(Stopped::Named);
    }
    // It stands aside only when its machine, which says its problems, says
    // none about it: no line at all has its main unit's name, and every
    // one of it names one of its other units (one in other words may be
    // about the service itself).
    let silent = |m: &str| !problems.iter().any(|p| names(p, m));
    let by_unit = |l: &&str| {
        units
            .iter()
            .any(|u| word(u, "name").is_some_and(|n| names(l, n)))
    };
    let aside = active == "inactive"
        && matches!(enabled, "enabled" | "enabled-runtime")
        && machine.status.get("problems").is_some_and(Value::is_array)
        && main.is_some_and(silent)
        && lines.iter().all(by_unit);
    (aside || (active == "inactive" && lines.is_empty() && obs_has_its_place(e, machine)))
        .then_some(Stopped::Aside)
}

/// Whether the entry `e` is a program that takes OBS's place on a computer
/// while `machine`, which says its problems, lists an OBS that runs there:
/// one of the two runs at a time, so the other stands aside (#454). Both are
/// the operator's user units, whose `enabled` the machine service cannot
/// read. Its unit must run too: OBS's own status says `on` after a crash.
fn obs_has_its_place(e: &Value, machine: &svc::Service) -> bool {
    let entries = machine.status.get("services").and_then(Value::as_array);
    let obs_on = |x: &Value| {
        word(x, "app") == Some(api::OBS)
            && word(x, "active") == Some("active")
            && word(x, "state") == Some("on")
    };
    matches!(word(e, "app"), Some(api::STREAMER | api::VSWITCHER))
        && machine.status.get("problems").is_some_and(Value::is_array)
        && entries.is_some_and(|all| all.iter().any(obs_on))
}

/// The text `k` of `v`.
fn word<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// `line` has `unit` as one of its words.
fn names(line: &str, unit: &str) -> bool {
    line.split_whitespace()
        .map(|w| w.trim_matches(|c| matches!(c, ':' | ',' | ';' | '(' | ')' | '"')))
        .any(|w| w == unit)
}

/// systemd's `ActiveState` words for a unit that does not run. One being
/// started (`activating`, also between the tries of one that keeps
/// failing) counts as running, as its machine service counts it.
const STOPPED: [&str; 3] = ["inactive", "failed", "deactivating"];

/// `GET /api/machines`: each machine service's id (by its `status_url`)
/// and its machine's name, each id once; the entries not taken, with why.
/// `Err` for an answer that is no list.
pub fn machines_listed(body: &Value) -> Venue {
    let all = body
        .as_array()
        .ok_or("the machines answer is no JSON list")?;
    let mut listed: Vec<Listed> = Vec::new();
    let mut bad = Vec::new();
    for m in all {
        match m.get("status_url").and_then(Value::as_str).map(listed_id) {
            Some(Ok(id)) if !listed.iter().any(|(x, _)| x.eq_ignore_ascii_case(&id)) => {
                let name = m.get("name").and_then(Value::as_str).map(str::to_owned);
                listed.push((id, name));
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => bad.push(e),
            None => bad.push(format!("{m} names no status_url")),
        }
    }
    Ok((listed, bad))
}

/// Whether the host of `id` is the machine of `lister`, a machine service:
/// its own host, or an address it says its machine has.
fn at_machine(lister: &svc::Service, id: &str) -> bool {
    let host = host_of(id);
    lister.host.eq_ignore_ascii_case(host)
        || lister
            .machine
            .as_ref()
            .is_some_and(|m| m.addresses.iter().any(|a| a.eq_ignore_ascii_case(host)))
}

impl Slot {
    /// A machine service's word on its services, and whether it is its
    /// answer now: `None` when it never listed any.
    fn word_now(&self) -> Option<(&Word, bool)> {
        if self.service.app.as_deref() != Some(svc::MACHINE_APP) {
            return None;
        }
        let w = self.word.as_ref()?;
        Some((w, self.service.error.is_none() && self.at == Some(w.at)))
    }

    /// Whether `by`'s `services` list found it.
    fn found_in_services_of(&self, by: &str) -> bool {
        self.found
            .as_ref()
            .is_some_and(|f| f.list == List::Services && f.by.eq_ignore_ascii_case(by))
    }
}

/// The found services that are asked and not shown (#259): one that does
/// not answer, while the newest word on it is its machine's (newer than its
/// own last answer) that it is switched off on purpose. Nothing is wrong
/// with it, so it has no row in trouble: not in the reads before it goes,
/// nor while its machine service, silent itself, leaves open whether it was
/// started since. Once it answers, the word on it is its own again.
/// One that stands aside only while its machine says so now: its condition
/// lifts by itself (TEST to EVENT), and one that then did not start would
/// have no voice (#355).
pub(super) fn unshown(slots: &[Slot]) -> Vec<String> {
    let mut out = Vec::new();
    for lister in slots.iter() {
        let Some((word, now)) = lister.word_now() else {
            continue;
        };
        let off = not_running(&word.service)
            .into_iter()
            .filter(|(_, why)| match why {
                Stopped::Off => true,
                Stopped::Aside => now,
                Stopped::Named => false,
            });
        for (id, _) in off {
            if slots.iter().any(|s| {
                s.service.id.eq_ignore_ascii_case(&id)
                    && s.found_in_services_of(&lister.service.id)
                    && s.service.error.is_some()
                    && s.at < Some(word.at)
            }) {
                out.push(id);
            }
        }
    }
    out
}

impl Services {
    /// The services to ask this round, in their order: every one, except
    /// a found one that stopped answering ([`MISSES`] in a row), asked only
    /// every [`DOWN_EVERY`]: a switched-off mediabox's services would
    /// otherwise hold every round up by their waits.
    pub(super) fn due(&self, now: Instant) -> Vec<String> {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| {
                s.found.is_none()
                    || s.misses < MISSES
                    || s.started
                        .is_none_or(|t| now.saturating_duration_since(t) >= DOWN_EVERY)
            })
            .map(|s| s.service.id.clone())
            .collect()
    }

    /// Takes in the `services` list of every machine service, as its word
    /// says it ([`Word`]).
    pub(super) fn find_listed(&self) {
        let listers: Vec<(svc::Service, Instant, bool)> = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|s| {
                let (w, now) = s.word_now()?;
                Some((w.service.clone(), w.at, now))
            })
            .collect();
        for (lister, at, now) in listers {
            let (listed, bad) = services_listed(&lister.status);
            // One that stopped answering, or answers with no list, says
            // nothing of now: all it listed last is asked.
            let stopped = if now {
                not_running(&lister)
            } else {
                Vec::new()
            };
            self.count_unasked(&lister.id, now.then_some(at), &listed, &stopped);
            let listed = self.settled(&lister, listed, &stopped);
            self.take_list(&lister.id, List::Services, &listed, &bad);
        }
    }

    /// Counts `by`'s answer of `at` as its word on each slot its `services`
    /// list found: whether it still asks for it (#259). An answer counts
    /// once, however often its list is taken in. `None`: it stopped
    /// answering or lists nothing, and the count starts anew with its next
    /// answer that lists.
    fn count_unasked(
        &self,
        by: &str,
        at: Option<Instant>,
        listed: &[Listed],
        stopped: &[(String, Stopped)],
    ) {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
        let Some(lister) = slots.iter_mut().find(|s| same(&s.service.id, by)) else {
            return;
        };
        if lister.counted == at {
            return;
        }
        lister.counted = at;
        if at.is_none() {
            for s in slots.iter_mut().filter(|s| s.found_in_services_of(by)) {
                s.unasked = 0;
            }
            return;
        }
        for s in slots.iter_mut().filter(|s| s.found_in_services_of(by)) {
            let id = &s.service.id;
            let asked = listed.iter().any(|(x, _)| same(x, id))
                && !stopped.iter().any(|(x, _)| same(x, id));
            s.unasked = if asked { 0 } else { s.unasked + 1 };
        }
    }

    /// What `lister`'s `services` list asks for (#259, one row per app and
    /// machine):
    ///
    /// - A service the config names is its own, as ever.
    /// - One on the lister's machine (its host, or an address it says)
    ///   whose app a service of the config says there too (there by its
    ///   address, or by the machine's name in its own word) is that service
    ///   listed at another address: the config's one stands for it (every
    ///   one of that app there: the config may name two on purpose). An app
    ///   is known once its service answered in this run, and kept while it
    ///   does not.
    /// - One of `stopped` is left out: its machine's problems say it, or
    ///   nothing is wrong.
    /// - A slot the list found goes only after [`MISSES`] answers in a row
    ///   that ask for it no more: one may land on a restart, or on a list
    ///   being written, and the slot's panel and what it remembers would go
    ///   with it. One the list still names, never while it answers itself.
    fn settled(
        &self,
        lister: &svc::Service,
        listed: Vec<Listed>,
        stopped: &[(String, Stopped)],
    ) -> Vec<Listed> {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        // The config's services on the lister's machine: only an entry that
        // is there too can be one of them.
        let here: Vec<&svc::Service> = slots
            .iter()
            // One known only from a run before (`seen.rs`) may be an entry
            // gone out of date.
            .filter(|s| s.found.is_none() && s.at.is_some())
            .map(|s| &s.service)
            .filter(|s| {
                at_machine(lister, &s.id)
                    || matches!((&s.machine, &lister.machine), (Some(a), Some(b)) if same(&a.name, &b.name))
            })
            .collect();
        let configured = |id: &str| {
            slots
                .iter()
                .any(|s| s.found.is_none() && same(&s.service.id, id))
        };
        let has = |all: &[Listed], id: &str| all.iter().any(|(x, _)| same(x, id));
        // The slots this list found that stay: one goes only once MISSES
        // answers in a row ask for it no more (`count_unasked`); one the
        // list still names never while it answers itself (it runs, whatever
        // its unit says).
        let kept: Vec<Listed> = slots
            .iter()
            .filter(|s| {
                let answers = s.service.error.is_none() && has(&listed, &s.service.id);
                s.found_in_services_of(&lister.id) && (s.unasked < MISSES || answers)
            })
            .map(|s| (s.service.id.clone(), s.service.app.clone()))
            .collect();
        let unlisted: Vec<Listed> = kept
            .iter()
            .filter(|(id, _)| !has(&listed, id))
            .cloned()
            .collect();
        let mut out: Vec<Listed> = Vec::new();
        let mut left = Vec::new();
        for (id, app) in listed {
            let stands: Vec<String> = if configured(&id) {
                vec![id]
            } else {
                let ours: Vec<String> = here
                    .iter()
                    .filter(|_| at_machine(lister, &id))
                    .filter(|s| matches!((&s.app, &app), (Some(a), Some(b)) if same(a, b)))
                    .map(|s| s.id.clone())
                    .collect();
                if let Some(first) = ours.first() {
                    left.push(format!("{id}: the config names it at {first}"));
                    ours
                } else {
                    match stopped.iter().find(|(s, _)| same(s, &id)).map(|s| s.1) {
                        _ if has(&kept, &id) => vec![id],
                        Some(Stopped::Named) => {
                            left.push(format!("{id}: its machine's problems say it does not run"));
                            Vec::new()
                        }
                        Some(Stopped::Off) => {
                            left.push(format!("{id}: switched off, its unit disabled"));
                            Vec::new()
                        }
                        Some(Stopped::Aside) => {
                            left.push(format!("{id}: held back by its own start condition"));
                            Vec::new()
                        }
                        None => vec![id],
                    }
                }
            };
            for id in stands {
                if !has(&out, &id) {
                    out.push((id, app.clone()));
                }
            }
        }
        out.extend(unlisted);
        drop(slots);
        for why in self.unsaid(&lister.id, "not asked", &left) {
            info!(service = %lister.id, why = %why, "services: a listed service is not asked");
        }
        out
    }

    /// Those of `lines` the log has not said of `by` yet, as `kind`; they
    /// are said now. One that holds no more is said again when it comes
    /// back.
    pub(super) fn unsaid(&self, by: &str, kind: &'static str, lines: &[String]) -> Vec<String> {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        let before = said
            .insert((by.to_lowercase(), kind), lines.to_vec())
            .unwrap_or_default();
        lines
            .iter()
            .filter(|l| !before.contains(l))
            .cloned()
            .collect()
    }

    /// Whether the venue's machine services are asked this round: every
    /// [`MACHINES_EVERY`].
    pub(super) fn machines_due(&self) -> bool {
        let mut at = self.machines_at.lock().unwrap_or_else(|e| e.into_inner());
        if at.is_some_and(|t| t.elapsed() < MACHINES_EVERY) {
            return false;
        }
        *at = Some(Instant::now());
        true
    }

    /// Whether `id` is a machine service the box's config names: the one
    /// asked for the venue's other machine services.
    pub(super) fn asks_venue(&self, id: &str) -> bool {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|s| {
                s.service.id == id
                    && s.found.is_none()
                    && s.service.app.as_deref() == Some(svc::MACHINE_APP)
            })
    }

    /// `id`'s `GET /api/machines`, asked now; `answered`: its status was
    /// read this round, else it is not asked (it would wait out its
    /// [`WAIT`] again) and reads as not read.
    pub(super) fn venue_of(&self, id: &str, answered: bool) -> Venue {
        if !answered {
            return Err("its status not read".to_owned());
        }
        json_of("machines", self.get(id, "/api/machines", WAIT))
            .and_then(|(v, _)| machines_listed(&v))
    }

    /// Takes in each configured machine service's venue list, as read
    /// ([`Self::venue_of`]), in the config's order: the venue's other
    /// machine services, without those of a machine whose machine service
    /// the config names at another address (#259). One it names no more
    /// goes after [`MISSES`] answers in a row ([`Self::count_machines`]);
    /// a machine service that does not answer keeps what it found.
    pub(super) fn take_venues(&self, read: Vec<(&str, Venue)>) {
        let configured: Vec<Listed> = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| {
                s.found.is_none()
                    && s.at.is_some()
                    && s.service.app.as_deref() == Some(svc::MACHINE_APP)
            })
            .map(|s| {
                let machine = s.service.machine.as_ref().map(|m| m.name.clone());
                (s.service.id.clone(), machine)
            })
            .collect();
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        // A machine service the config names, listed at another address.
        let again = |id: &str, name: Option<&str>| {
            !configured.iter().any(|(c, _)| same(c, id))
                && configured
                    .iter()
                    .any(|(_, m)| matches!((m, name), (Some(m), Some(n)) if same(m, n)))
        };
        for (by, read) in read {
            match read {
                Ok((all, bad)) => {
                    let kept = self.count_machines(by, Some(&all));
                    let listed: Vec<Listed> = all
                        .into_iter()
                        .filter(|(id, name)| !again(id, name.as_deref()))
                        .map(|(id, _)| (id, None))
                        .chain(kept)
                        .collect();
                    self.take_list(by, List::Machines, &listed, &bad);
                }
                Err(e) => {
                    debug!(service = %by, error = %e, "services: machines not read");
                    self.count_machines(by, None);
                }
            }
        }
    }

    /// Counts `by`'s answer to `GET /api/machines`, `all` it lists, on
    /// each machine service it found so (#259), as [`Self::count_unasked`]
    /// counts a `services` list: one goes only after [`MISSES`] answers in
    /// a row that name it no more. The ones not named that stay; `None`
    /// (not read): the count starts anew.
    fn count_machines(&self, by: &str, all: Option<&[Listed]>) -> Vec<Listed> {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let mut kept = Vec::new();
        let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
        let found = |s: &Slot| {
            s.found
                .as_ref()
                .is_some_and(|f| f.list == List::Machines && same(&f.by, by))
        };
        for s in slots.iter_mut().filter(|s| found(s)) {
            let Some(all) = all else {
                s.unasked = 0;
                continue;
            };
            if all.iter().any(|(id, _)| same(id, &s.service.id)) {
                s.unasked = 0;
                continue;
            }
            s.unasked += 1;
            if s.unasked < MISSES {
                kept.push((s.service.id.clone(), None));
            }
        }
        kept
    }

    /// Takes in `by`'s `list` as read: a slot for each id no slot has yet
    /// (up to [`MAX_FOUND`] found in all), sending the token of `by`'s; the
    /// slots it found and lists no more dropped, with all they found in
    /// turn; for its `services`, each listed slot knows its lister. The
    /// same list again changes nothing; a change is said in the log.
    fn take_list(&self, by: &str, list: List, listed: &[Listed], bad: &[String]) {
        let seen: Vec<String> = listed
            .iter()
            .map(|(id, app)| format!("{id} {}", app.as_deref().unwrap_or("")))
            .chain(bad.iter().cloned())
            .collect();
        {
            let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
            if lists.get(&key(by, list)) == Some(&seen) {
                return;
            }
            lists.insert(key(by, list), seen);
        }
        let kind = match list {
            List::Services => "service not read",
            List::Machines => "machine not read",
        };
        for why in self.unsaid(by, kind, bad) {
            warn!(service = %by, list = ?list, why = %why, "services: a listed entry is not read");
        }
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let named = |id: &str| listed.iter().any(|(x, _)| same(x, id));
        let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
        if list == List::Services {
            for s in slots.iter_mut() {
                if s.listed_by.as_deref().is_some_and(|l| same(l, by)) && !named(&s.service.id) {
                    s.listed_by = None;
                    s.service.listed_by = None;
                }
            }
        }
        // Listed no more: dropped, with what it found in turn.
        let mut gone: Vec<String> = slots
            .iter()
            .filter(|s| {
                s.found
                    .as_ref()
                    .is_some_and(|f| same(&f.by, by) && f.list == list)
                    && !named(&s.service.id)
            })
            .map(|s| s.service.id.clone())
            .collect();
        loop {
            let more: Vec<String> = slots
                .iter()
                .filter(|s| {
                    s.found
                        .as_ref()
                        .is_some_and(|f| gone.iter().any(|g| same(g, &f.by)))
                        && !gone.iter().any(|g| same(g, &s.service.id))
                })
                .map(|s| s.service.id.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            gone.extend(more);
        }
        let dropped = !gone.is_empty();
        if dropped {
            slots.retain(|s| !gone.iter().any(|g| same(g, &s.service.id)));
            for s in slots.iter_mut() {
                if s.listed_by
                    .as_deref()
                    .is_some_and(|l| gone.iter().any(|g| same(g, l)))
                {
                    s.listed_by = None;
                    s.service.listed_by = None;
                }
            }
            for id in &gone {
                info!(service = %id, by = %by, "services: listed no more, not read");
            }
        }
        // Newly listed. A service its machine service lists gets the token
        // of the entry that service was found through only at that machine
        // (its host, or an address it says the machine has); a machine
        // service of the venue's list gets it (one rig token).
        let lister = slots.iter().find(|s| same(&s.service.id, by));
        let token = lister.and_then(|s| s.token.clone());
        let at_lister = |id: &str| lister.is_some_and(|l| at_machine(&l.service, id));
        let given: Vec<bool> = listed
            .iter()
            .map(|(id, _)| list == List::Machines || at_lister(id))
            .collect();
        let mut found = slots.iter().filter(|s| s.found.is_some()).count();
        for ((id, app), give) in listed.iter().zip(given) {
            if let Some(s) = slots.iter_mut().find(|s| same(&s.service.id, id)) {
                if list == List::Services && s.listed_by.is_none() {
                    s.listed_by = Some(by.to_owned());
                    s.service.listed_by = Some(by.to_owned());
                }
                continue;
            }
            if found >= MAX_FOUND {
                warn!(service = %by, left = %id, most = MAX_FOUND, "services: too many found, the rest not read");
                break;
            }
            let mut slot = Slot::new(id);
            slot.found = Some(Found {
                by: by.to_owned(),
                list,
            });
            if give {
                slot.token.clone_from(&token);
            } else if token.is_some() {
                info!(service = %id, by = %by, "services: found at another host than its machine's, no token given");
            }
            if list == List::Services {
                slot.listed_by = Some(by.to_owned());
                slot.service.listed_by = Some(by.to_owned());
                // Its app as listed, until it answers itself.
                slot.service.app.clone_from(app);
            }
            info!(service = %id, by = %by, list = ?list, app = ?app, "services: found, read from now");
            slots.push(slot);
            found += 1;
        }
        drop(slots);
        // Something dropped: every list is taken in again on its next read,
        // so a slot another list still names (or one left out at the bound)
        // comes back.
        if dropped {
            self.lists.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.said
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(of, _), _| !gone.iter().any(|g| same(g, of)));
        }
    }
}

#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod tests;
