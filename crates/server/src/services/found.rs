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

use super::*;

/// How often the venue's machine services are asked (`GET /api/machines`),
/// from the machine services the box's config names.
pub const MACHINES_EVERY: Duration = Duration::from_secs(30);
/// The most services found through machine services, beside the config's.
pub const MAX_FOUND: usize = 64;
/// How often a found service that stopped answering is asked again.
pub const DOWN_EVERY: Duration = Duration::from_secs(15);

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
pub fn services_listed(status: &Value) -> (Vec<(String, Option<String>)>, Vec<String>) {
    let mut listed: Vec<(String, Option<String>)> = Vec::new();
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

/// `GET /api/machines`: each machine service's id (by its `status_url`),
/// each once; the entries not taken, with why. `Err` for an answer that is
/// no list.
pub fn machines_listed(body: &Value) -> Result<(Vec<String>, Vec<String>), String> {
    let all = body
        .as_array()
        .ok_or("the machines answer is no JSON list")?;
    let (mut ids, mut bad): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for m in all {
        match m.get("status_url").and_then(Value::as_str).map(listed_id) {
            Some(Ok(id)) if !ids.iter().any(|x| x.eq_ignore_ascii_case(&id)) => ids.push(id),
            Some(Ok(_)) => {}
            Some(Err(e)) => bad.push(e),
            None => bad.push(format!("{m} names no status_url")),
        }
    }
    Ok((ids, bad))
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

    /// Takes in the `services` list of every machine service that answers.
    pub(super) fn find_listed(&self) {
        let lists: Vec<(String, Value)> = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| s.at.is_some() && s.service.app.as_deref() == Some(svc::MACHINE_APP))
            .map(|s| (s.service.id.clone(), s.service.status.clone()))
            .collect();
        for (by, status) in lists {
            let (listed, bad) = services_listed(&status);
            self.take_list(&by, List::Services, &listed, &bad);
        }
    }

    /// Every [`MACHINES_EVERY`], asks each machine service the box's
    /// config names for the venue's other machine services and takes them
    /// in. A machine service that does not answer it keeps what it found.
    pub(super) fn find_machines(&self) {
        {
            let mut at = self.machines_at.lock().unwrap_or_else(|e| e.into_inner());
            if at.is_some_and(|t| t.elapsed() < MACHINES_EVERY) {
                return;
            }
            *at = Some(Instant::now());
        }
        let configured: Vec<String> = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|s| {
                s.found.is_none()
                    && s.at.is_some()
                    && s.service.app.as_deref() == Some(svc::MACHINE_APP)
            })
            .map(|s| s.service.id.clone())
            .collect();
        for by in configured {
            let read = json_of("machines", self.get(&by, "/api/machines", WAIT))
                .and_then(|(v, _)| machines_listed(&v));
            match read {
                Ok((ids, bad)) => {
                    let listed: Vec<(String, Option<String>)> =
                        ids.into_iter().map(|id| (id, None)).collect();
                    self.take_list(&by, List::Machines, &listed, &bad);
                }
                Err(e) => debug!(service = %by, error = %e, "services: machines not read"),
            }
        }
    }

    /// Takes in `by`'s `list` as read: a slot for each id no slot has yet
    /// (up to [`MAX_FOUND`] found in all), sending the token of `by`'s; the
    /// slots it found and lists no more dropped, with all they found in
    /// turn; for its `services`, each listed slot knows its lister. The
    /// same list again changes nothing; a change is said in the log.
    fn take_list(&self, by: &str, list: List, listed: &[(String, Option<String>)], bad: &[String]) {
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
        for why in bad {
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
        let at_lister = |id: &str| {
            let host = host_of(id);
            lister.is_some_and(|l| {
                same(host_of(&l.service.id), host)
                    || l.service
                        .machine
                        .as_ref()
                        .is_some_and(|m| m.addresses.iter().any(|a| same(a, host)))
            })
        };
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
        }
    }
}

#[cfg(test)]
mod tests;
