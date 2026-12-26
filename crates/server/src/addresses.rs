//! How the rig's boxes are reached (#345, owner 25.12.2026: a PC on the Map
//! says the name it answers to, a service its page): `GET /api/addresses`.
//!
//! - **Names**: the venue's DNS is asked (PTR) for every address the
//!   readers know: the Dante devices', the services' machines', the video
//!   nodes'. An address with several names says one, always the same
//!   ([`pick`]).
//! - **Pages**: the box's config names the published address of each,
//!   `[[pages]] on, url` (site facts). Beside it stand the ways to the same
//!   page inside the rig's own network, for when the published name does
//!   not answer (owner, 25.12.2026): a rig service is asked for its page by
//!   its machine's name and by its address, what is no rig service has its
//!   `local` in the config.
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
use hickory_resolver::net::NetError;
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use hickory_resolver::proto::rr::RData;
use hickory_resolver::{ResolverBuilder, TokioResolver};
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
    /// A service's id → the ways its page answered, none for one with none.
    pages: BTreeMap<String, Read<Vec<String>>>,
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

/// Checks the config's pages: each on a named box, at an `http(s)://…`,
/// published, local or both.
pub fn check(pages: &[api::Page]) -> Result<(), String> {
    for p in pages {
        let plain = |t: &str| !t.chars().any(char::is_control);
        if p.on.trim().is_empty() || !plain(&p.on) || !plain(&p.name) {
            return Err(format!("[[pages]] on {:?} names no box", p.on));
        }
        if p.ways().next().is_none() {
            return Err(format!("[[pages]] on {:?} has no url and no local", p.on));
        }
        let bad = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>');
        for url in p.ways() {
            let (_, at, _) = parts(url).unwrap_or_default();
            if at.is_empty() || url.contains(bad) {
                return Err(format!(
                    "[[pages]] address {url:?} is no http:// or https:// address"
                ));
            }
        }
    }
    Ok(())
}

/// A web address cut before and after its host: `http://`, `mbc.lan`,
/// `:8490/`.
fn parts(url: &str) -> Option<(&str, &str, &str)> {
    let from = ["http://", "https://"]
        .iter()
        .find(|s| url.starts_with(**s))?
        .len();
    let to = url[from..].find([':', '/']).map_or(url.len(), |n| from + n);
    Some((&url[..from], &url[from..to], &url[to..]))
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

/// The resolver `b` describes, as every one here is built: the system picks
/// the port of each question (#383). The library's own pick is any from 1024
/// up, a port of a Dante device that starts on this box just then too.
fn build(mut b: ResolverBuilder<TokioRuntimeProvider>) -> Result<TokioResolver, NetError> {
    b.options_mut().os_port_selection = true;
    b.build()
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

    /// `url` by its host's name and by its address, as far as the DNS said
    /// them: the name first.
    fn by_name_and_ip(&self, url: &str, names: &BTreeMap<String, String>) -> Vec<String> {
        let Some((scheme, host, rest)) = parts(url) else {
            return vec![url.to_owned()];
        };
        let with = |h: &str| format!("{scheme}{h}{rest}");
        if host.parse::<Ipv4Addr>().is_ok() {
            let named = names.get(host).map(|n| with(n));
            return named.into_iter().chain([url.to_owned()]).collect();
        }
        let ip = (self.found().names.iter())
            .find(|(_, r)| r.got.iter().any(|n| n.eq_ignore_ascii_case(host)))
            .map(|(ip, _)| with(&ip.to_string()));
        [url.to_owned()].into_iter().chain(ip).collect()
    }

    /// `GET /api/addresses`: the config's pages, then those of the services
    /// it does not name.
    pub fn now(&self, k: &Known) -> api::Addresses {
        let names = self.names(k);
        let found = |id: &str| -> Vec<String> {
            (self.found().pages.iter())
                .filter(|(at, _)| k.services.contains(at))
                .find(|(at, _)| at.eq_ignore_ascii_case(id))
                .map(|(_, r)| r.got.clone())
                .unwrap_or_default()
        };
        let mut pages: Vec<api::Page> = (self.pages.iter())
            .map(|p| api::Page {
                local: match p.local.as_slice() {
                    [] => found(&p.on),
                    own => own.to_vec(),
                },
                ..p.clone()
            })
            .collect();
        for id in &k.services {
            let local = found(id);
            if !local.is_empty() && !pages.iter().any(|p| p.on.eq_ignore_ascii_case(id)) {
                pages.push(api::Page {
                    on: id.clone(),
                    local,
                    ..api::Page::default()
                });
            }
        }
        api::Addresses { names, pages }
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
            let was = (self.found().pages.get(id)).map_or_else(Vec::new, |r| r.got.clone());
            let url = format!("http://{}/", id.trim_end_matches(":80"));
            // Each way for itself: a server may take its address only.
            let ways = self.by_name_and_ip(&url, &names);
            let said: Vec<_> = ways.iter().map(|u| page(agent, u)).collect();
            if said.iter().all(Result::is_err) {
                continue;
            }
            // One that gives no answer now (the DNS is down) stays as it was.
            let got: Vec<String> = (ways.into_iter().zip(said))
                .filter(|(u, s)| s.clone().unwrap_or_else(|_| was.contains(u)))
                .map(|(u, _)| u)
                .collect();
            if was != got {
                info!(service = %id, page = ?got, "addresses: a service's page");
            }
            (self.found_mut().pages).insert(id.clone(), Read { at: now, got });
        }
    }
}

/// Whether there is a web page at `url` (another status or no HTML: none);
/// `Err` when nothing answered.
fn page(agent: &ureq::Agent, url: &str) -> Result<bool, String> {
    match agent.get(url).timeout(WAIT).call() {
        Ok(r) => Ok(r.status() == 200 && r.content_type() == "text/html"),
        Err(ureq::Error::Status(..)) => Ok(false),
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
        let system = || TokioResolver::builder_tokio().and_then(build);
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
