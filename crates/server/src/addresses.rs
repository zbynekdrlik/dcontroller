//! How the rig's boxes are reached (#345, owner 25.12.2026: a PC on the Map
//! says the name it answers to, a service its page): `GET /api/addresses`.
//!
//! - **Names**: the venue's DNS is asked (PTR) for every address the
//!   readers know: the Dante devices', the services' machines', the video
//!   nodes'. An address with several names says one, always the same
//!   ([`pick`]).
//! - **Pages**: a rig service that answers `GET /` with a web page has one
//!   at its own address; what is no rig service (or whose page is
//!   elsewhere) is named by the box's config, `[[pages]] on, name, url`
//!   (site facts).
//!
//! A name or page is asked again every [`EVERY`], a new address or service
//! within a round ([`ROUND`]). A DNS server or a service that does not
//! answer keeps what was last read.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::State;
use dcontroller_api as api;
use hickory_resolver::TokioResolver;
use hickory_resolver::net::NetError;
use hickory_resolver::proto::rr::RData;
use tracing::{info, warn};

use crate::services::host_of;

const ROUND: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(10 * 60);
/// How long a service's page may take.
const WAIT: Duration = Duration::from_secs(3);

/// Something read, and when it was last asked for.
struct Read<T> {
    at: Instant,
    got: T,
}

#[derive(Default)]
struct Found {
    /// An address → every name the DNS gives it.
    names: BTreeMap<Ipv4Addr, Read<Vec<String>>>,
    /// A service's id → its page, `None` for one with none.
    pages: BTreeMap<String, Read<Option<String>>>,
    /// The addresses the DNS last answered with an error.
    refused: BTreeSet<Ipv4Addr>,
    /// Why the DNS last gave no answer at all, while it gives none.
    trouble: Option<String>,
}

/// The names and pages as last read, and the config's pages.
#[derive(Default)]
pub struct Addresses {
    pages: Vec<api::Page>,
    found: RwLock<Found>,
}

/// Checks the config's pages: each on a named box, at an `http(s)://…`.
pub fn check(pages: &[api::Page]) -> Result<(), String> {
    for p in pages {
        let plain = |t: &str| !t.chars().any(char::is_control);
        if p.on.trim().is_empty() || !plain(&p.on) || !plain(&p.name) {
            return Err(format!("[[pages]] on {:?} names no box", p.on));
        }
        let host = ["http://", "https://"]
            .iter()
            .find_map(|s| p.url.strip_prefix(s))
            .unwrap_or("");
        let bad = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>');
        if host.is_empty() || host.starts_with('/') || p.url.contains(bad) {
            return Err(format!(
                "[[pages]] url {:?} is no http:// or https:// address",
                p.url
            ));
        }
    }
    Ok(())
}

/// Whether what was read at `at` is to be asked again.
fn old(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) >= EVERY
}

/// The one of an address's `names` to say: its machine's own (`machine`,
/// whole or without the domain), else one the box's config reaches a
/// service by (`used`), else the shortest, then the first by letter: the
/// DNS gives them in any order. A name with no domain, or mDNS's `.local`,
/// is the DNS server's own machine talking of itself: none.
fn pick(names: &[String], machine: Option<&str>, used: &[&str]) -> Option<String> {
    let mut good: Vec<&String> = names
        .iter()
        .filter(|n| n.contains('.') && !n.ends_with(".local"))
        .collect();
    good.sort_by_key(|n| (n.len(), n.to_lowercase()));
    let first = |n: &str| n.split('.').next().unwrap_or(n).to_owned();
    let mine = machine.and_then(|m| {
        good.iter()
            .find(|n| n.eq_ignore_ascii_case(m) || first(n).eq_ignore_ascii_case(m))
    });
    let known = || {
        good.iter()
            .find(|n| used.iter().any(|u| u.eq_ignore_ascii_case(n)))
    };
    mine.or_else(known)
        .or(good.first())
        .map(|n| (*n).to_owned())
}

/// What the readers know of the rig's addresses now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    pub ips: BTreeSet<Ipv4Addr>,
    /// An address → the machine its services say it is of.
    pub machines: BTreeMap<Ipv4Addr, String>,
    /// The answering services' ids (`host:port`).
    pub services: Vec<String>,
    /// The names the services are reached by.
    pub used: Vec<String>,
}

impl Known {
    pub fn of(
        d: &api::Devices,
        services: &[api::service::Service],
        video: &[api::VideoNode],
    ) -> Known {
        let mut k = Known::default();
        let mut host = |h: &str| {
            if let Ok(ip) = h.parse() {
                k.ips.insert(ip);
            } else if !h.is_empty() && !k.used.iter().any(|u| u.eq_ignore_ascii_case(h)) {
                k.used.push(h.to_owned());
            }
        };
        for x in &d.devices {
            host(host_of(&x.address));
        }
        for s in services {
            host(&s.host);
        }
        for v in video {
            host(v.host.as_deref().unwrap_or(""));
        }
        for s in services {
            if s.error.is_none() {
                k.services.push(s.id.clone());
            }
            if let Some(m) = &s.machine {
                for ip in m.addresses.iter().filter_map(|a| a.parse().ok()) {
                    k.ips.insert(ip);
                    k.machines.entry(ip).or_insert_with(|| m.name.clone());
                }
            }
        }
        k
    }
}

impl Addresses {
    pub fn new(pages: Vec<api::Page>) -> Self {
        Self {
            pages,
            ..Self::default()
        }
    }

    fn found(&self) -> std::sync::RwLockReadGuard<'_, Found> {
        self.found.read().unwrap_or_else(|e| e.into_inner())
    }

    fn found_mut(&self) -> std::sync::RwLockWriteGuard<'_, Found> {
        self.found.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The name said for each address `k` knows.
    fn names(&self, k: &Known) -> BTreeMap<String, String> {
        let used: Vec<&str> = k.used.iter().map(String::as_str).collect();
        self.found()
            .names
            .iter()
            .filter(|(ip, _)| k.ips.contains(ip))
            .filter_map(|(ip, r)| {
                let machine = k.machines.get(ip).map(String::as_str);
                Some((ip.to_string(), pick(&r.got, machine, &used)?))
            })
            .collect()
    }

    /// `GET /api/addresses`: the config's pages before a service's own.
    pub fn now(&self, k: &Known) -> api::Addresses {
        let own = self
            .found()
            .pages
            .iter()
            .filter(|(id, _)| k.services.contains(id))
            .filter(|(id, _)| !self.pages.iter().any(|p| p.on.eq_ignore_ascii_case(id)))
            .filter_map(|(id, r)| {
                Some(api::Page {
                    on: id.clone(),
                    name: String::new(),
                    url: r.got.clone()?,
                })
            })
            .collect::<Vec<_>>();
        api::Addresses {
            names: self.names(k),
            pages: self.pages.iter().cloned().chain(own).collect(),
        }
    }

    /// A round of the names: `dns` is made by `build` (the box's own
    /// settings) while there is none, and made again after a round it did
    /// not answer: the box may have learned its DNS server, or another one,
    /// since.
    async fn name_round<E: std::fmt::Display>(
        &self,
        dns: &mut Option<TokioResolver>,
        build: impl Fn() -> Result<TokioResolver, E>,
        k: &Known,
        now: Instant,
    ) {
        let asked = match dns.take().map_or_else(build, Ok) {
            Ok(d) => {
                let read = self.read_names(&d, k, now).await;
                read.map(|()| d).map_err(|e| e.to_string())
            }
            Err(e) => Err(e.to_string()),
        };
        // Its trouble once, not every round.
        let mut f = self.found_mut();
        match asked {
            Ok(d) => {
                *dns = Some(d);
                if f.trouble.take().is_some() {
                    info!("addresses: the DNS answers again");
                }
            }
            Err(e) if f.trouble.as_ref() != Some(&e) => {
                warn!(error = %e, "addresses: the DNS does not answer, the last names stay");
                f.trouble = Some(e);
            }
            Err(_) => {}
        }
    }

    /// Asks the DNS for the names of `k`'s addresses not read lately. An
    /// address it answers with an error keeps its last name and is asked
    /// again the next round; `Err` when it does not answer at all: the
    /// others would wait as long for the same server.
    async fn read_names(
        &self,
        dns: &TokioResolver,
        k: &Known,
        now: Instant,
    ) -> Result<(), NetError> {
        let due: Vec<Ipv4Addr> = {
            let f = self.found();
            k.ips
                .iter()
                .filter(|ip| f.names.get(ip).is_none_or(|r| old(r.at, now)))
                .copied()
                .collect()
        };
        for ip in due {
            let got = match dns.reverse_lookup(IpAddr::V4(ip)).await {
                Ok(l) => l
                    .answers()
                    .iter()
                    .filter_map(|r| match &r.data {
                        RData::PTR(n) => Some(n.0.to_ascii().trim_end_matches('.').to_lowercase()),
                        _ => None,
                    })
                    .collect(),
                Err(e) if e.is_no_records_found() => Vec::new(),
                Err(NetError::Dns(e)) => {
                    if self.found_mut().refused.insert(ip) {
                        warn!(%ip, error = %e, "addresses: the DNS answers with an error, the last name stays");
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            self.found_mut().refused.remove(&ip);
            let was = self.found_mut().names.insert(
                ip,
                Read {
                    at: now,
                    got: got.clone(),
                },
            );
            if was.is_none_or(|w| BTreeSet::from_iter(w.got) != got.iter().cloned().collect()) {
                info!(%ip, names = ?got, "addresses: named");
            }
        }
        Ok(())
    }

    /// Asks each of `k`'s services not asked lately for its page.
    fn read_pages(&self, agent: &ureq::Agent, k: &Known, now: Instant) {
        let due: Vec<&String> = {
            let f = self.found();
            k.services
                .iter()
                .filter(|id| f.pages.get(*id).is_none_or(|r| old(r.at, now)))
                .collect()
        };
        let names = self.names(k);
        for id in due {
            let named = names
                .get(host_of(id))
                .map(|n| id.replacen(host_of(id), n, 1));
            // By its name first: that is what a person types. A server may
            // take its address only.
            let mut said = Err(String::new());
            for at in named.iter().chain([id]) {
                said = page(agent, at);
                if matches!(said, Ok(Some(_))) {
                    break;
                }
            }
            let Ok(got) = said else {
                continue;
            };
            let was = self.found_mut().pages.insert(
                id.clone(),
                Read {
                    at: now,
                    got: got.clone(),
                },
            );
            if was.map(|w| w.got).unwrap_or_default() != got {
                info!(service = %id, page = ?got, "addresses: a service's page");
            }
        }
    }
}

/// The page at `http://<at>/`, `None` when it has none there (another
/// status, no HTML); `Err` when nothing answered.
fn page(agent: &ureq::Agent, at: &str) -> Result<Option<String>, String> {
    let url = format!("http://{}/", at.trim_end_matches(":80"));
    match agent.get(&url).timeout(WAIT).call() {
        Ok(r) => Ok((r.status() == 200 && r.content_type() == "text/html").then_some(url)),
        Err(ureq::Error::Status(..)) => Ok(None),
        Err(ureq::Error::Transport(t)) => Err(crate::noanswer::words(&t)),
    }
}

/// `GET /api/addresses`.
pub async fn route(State(s): State<crate::Shared>) -> axum::Json<api::Addresses> {
    axum::Json(s.addresses.now(&known(&s)))
}

fn known(s: &crate::Shared) -> Known {
    Known::of(
        &crate::dante::snapshot(&s.dante),
        &s.services.snapshot(Instant::now()),
        &crate::video::live(&s.video).1,
    )
}

/// Reads the names and the pages every [`ROUND`] until `stop`.
pub fn start(s: crate::Shared, stop: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let mut dns = None;
        let system = || TokioResolver::builder_tokio().and_then(|b| b.build());
        let agent = crate::noanswer::agent().build();
        while !stop.load(Ordering::Relaxed) {
            let k = known(&s);
            let now = Instant::now();
            s.addresses.name_round(&mut dns, system, &k, now).await;
            let (addresses, agent) = (Arc::clone(&s.addresses), agent.clone());
            let read = tokio::task::spawn_blocking(move || addresses.read_pages(&agent, &k, now));
            if let Err(e) = read.await {
                warn!(error = %e, "addresses: the pages were not read");
            }
            crate::dstackver::sleep(ROUND, &stop).await;
        }
    });
}

#[cfg(test)]
mod tests;
