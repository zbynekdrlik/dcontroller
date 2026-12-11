//! The certificate of the `[tls]` name from an ACME CA (#247, fohmixer's
//! `acme.rs`): Let's Encrypt by DNS-01 through the Cloudflare DNS API, in
//! the server itself.
//!
//! [`keep`] runs for the server's life. Each [`step`] plans from the
//! certificate the listeners SERVE: one with 30 days or more left is kept
//! (checked every [`CHECK_EVERY`]). A usable stored certificate that is not
//! what is served (a self-signed one is, or another end) is swapped in
//! first. Otherwise one attempt ([`Acme::renew`], in a task of its own: a
//! panic is a failed attempt) proves the store can be written, orders a
//! certificate, writes this box's challenge record, lets it reach
//! Cloudflare's name servers (`[tls] propagation_s`), answers the challenge
//! and removes the record after the check (also after a failure or a
//! cut-off; one whose removal fails stays until the next attempt finds it
//! by this box's comment). The certificate is swapped into the listeners
//! and kept in memory FIRST, then stored: one the store refuses is served
//! anyway and stored again every few minutes, never ordered again (Let's
//! Encrypt allows 5 certificates per name in 7 days, shared by both rig
//! boxes). An attempt cut off after its order was finalized keeps the
//! order and its key, and the next attempt fetches that certificate. A
//! failed attempt is logged with its reason, shown in `/healthz` and retried
//! after [`next_attempt`] (1 min doubling to 6 h; every 5 min while no token
//! is there, logged once); the old certificate keeps being served meanwhile.
//!
//! The ACME account's key is `<store>/acme_account.json` and this box's id
//! for its records `<store>/box_id` (both owner-only); the Cloudflare token
//! is `[tls] token_file`, read at each attempt.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use instant_acme::{
    Account, AccountBuilder, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier,
    NewAccount, NewOrder, Order, OrderStatus, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info, warn};

use super::cert::{CertInfo, CertStore, Pem};
use super::cloudflare::Dns;
use super::http_client::HttpClient;
use super::listen::Https;
use super::token::CfToken;
use super::{Config, Source, State, now_secs};

/// How often a kept certificate is looked at again.
pub const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
/// The wait after a first failed attempt.
pub const FIRST_RETRY: Duration = Duration::from_secs(60);
/// The longest wait between two failed attempts.
pub const MAX_RETRY: Duration = Duration::from_secs(6 * 60 * 60);
/// The wait while no token is there: the check is local (nothing is asked
/// of anyone), so a token put there later is used within minutes.
pub const NO_TOKEN_RETRY: Duration = Duration::from_secs(5 * 60);
/// The wait before a served certificate the store refused is stored again.
pub const STORE_RETRY: Duration = Duration::from_secs(5 * 60);
/// How long the CA's checks (the DNS record's, then the certificate's) are
/// each polled.
pub const CA_CHECK: Duration = Duration::from_secs(120);
/// The longest one attempt may take: far beyond a slow one that works (the
/// propagation wait, at most `MAX_PROPAGATION_S`, the two [`CA_CHECK`]s
/// and a few Cloudflare exchanges of `http_client::TIMEOUT` each). A CA
/// that never answers (instant-acme's requests have no time limit of their
/// own) ends the attempt there.
pub const ATTEMPT_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The account file in the store.
pub const ACCOUNT_FILE: &str = "acme_account.json";
/// This box's id for its challenge records, in the store.
pub const BOX_ID_FILE: &str = "box_id";
/// Why nothing happens without a token (the start of the reason).
pub const NO_TOKEN: &str = "no Cloudflare API token";

/// The reason of an attempt without a token at `path`.
fn no_token(path: &std::path::Path) -> String {
    format!(
        "{NO_TOKEN}: {} is missing (a token with Zone > DNS > Edit on the name's zone)",
        path.display()
    )
}

/// The wait before the next attempt after `failures` failed ones in a row:
/// [`FIRST_RETRY`] doubling, at most [`MAX_RETRY`].
pub fn retry_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    FIRST_RETRY.saturating_mul(1 << doublings).min(MAX_RETRY)
}

/// The wait before the next attempt after `failures` failed ones in a row,
/// the last because of `why`.
pub fn next_attempt(why: &str, failures: u32) -> Duration {
    if why.starts_with(NO_TOKEN) {
        NO_TOKEN_RETRY
    } else {
        retry_delay(failures)
    }
}

/// Whether a failure is logged as a warning: always, except the missing
/// token again (every 5 min; the first one was a warning and `/healthz`
/// keeps showing it).
pub fn warns(why: &str, repeated: bool) -> bool {
    !repeated || !why.starts_with(NO_TOKEN)
}

/// Why an attempt cut off at `limit` failed.
fn cut_off(limit: Duration) -> String {
    format!("the attempt did not end within {limit:?}")
}

/// Whether `id` is a box id: 16 hex digits.
fn is_box_id(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// This box's id for its challenge records (`cloudflare::txt_comment`):
/// `<store>/box_id`, 16 random hex digits made once and kept, so the two
/// rig boxes that get a certificate for one name never remove each other's
/// record. A file that holds no id is replaced by a new one.
pub fn box_id(store: &CertStore) -> Result<String, String> {
    let path = store.dir().join(BOX_ID_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) if is_box_id(text.trim()) => return Ok(text.trim().to_owned()),
        Ok(_) => {
            warn!(path = %path.display(), "ACME: the box id file holds no id; making a new one")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    }
    let mut bytes = [0u8; 8];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| "no random bytes for the box id".to_owned())?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    super::cert::make_private_dir(store.dir())
        .and_then(|()| super::cert::replace(&path, format!("{id}\n").as_bytes(), 0o600))
        .map_err(|e| format!("storing the box id {}: {e}", path.display()))?;
    info!(box_id = %id, "ACME: this box's id for its challenge records");
    Ok(id)
}

/// The stored account when it belongs to `directory`. A file that does not
/// parse is logged ([`parse_problem`]) and replaced by a new account.
fn stored_account(bytes: &[u8], directory: &str) -> Option<StoredAccount> {
    match serde_json::from_slice::<StoredAccount>(bytes) {
        Ok(account) => (account.directory == directory).then_some(account),
        Err(e) => {
            let problem = parse_problem(&e);
            warn!("ACME: the stored account does not parse ({problem}); making a new one");
            None
        }
    }
}

/// What is logged of a stored account that does not parse: the kind and
/// place of the error, never serde's text (it can quote a value: the key).
fn parse_problem(e: &serde_json::Error) -> String {
    format!(
        "{:?} error at line {} column {}",
        e.classify(),
        e.line(),
        e.column()
    )
}

/// What the store holds for the name.
#[derive(Debug, PartialEq, Eq)]
pub enum Stored {
    /// A usable certificate.
    Serve(Box<Pem>),
    /// None stored yet.
    Missing,
    /// It cannot be served (the reason).
    Unusable(String),
}

/// The stored certificate of `name` in `store`.
pub fn stored(store: &CertStore, name: &str) -> Stored {
    match store.load(name) {
        Ok(Some(Ok(pem))) => Stored::Serve(Box::new(pem)),
        Ok(None) => Stored::Missing,
        Ok(Some(Err(why))) => Stored::Unusable(why),
        Err(e) => Stored::Unusable(format!("reading {}: {e}", store.path().display())),
    }
}

/// What the keeper does at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// The served certificate is issued and has 30 days or more: keep it.
    Keep,
    /// A self-signed one is served, or the issued one is due: get a new one.
    Obtain,
}

/// The plan for the certificate served (`source`, `served`) at `now`.
pub fn plan(source: Source, served: &CertInfo, now: i64) -> Plan {
    if source == Source::Issued && !served.renewal_due(now) {
        Plan::Keep
    } else {
        Plan::Obtain
    }
}

/// Whether the stored `pem` should replace what is served at `now`: it is
/// not expired, and a self-signed certificate is served or one with another
/// end.
pub fn swap_in(pem: &Pem, source: Source, served: &CertInfo, now: i64) -> bool {
    pem.info.not_after > now
        && (source == Source::SelfSigned || pem.info.not_after != served.not_after)
}

/// The account on disk: the directory it belongs to and its credentials.
#[derive(Serialize, Deserialize)]
struct StoredAccount {
    directory: String,
    credentials: AccountCredentials,
}

/// A finalized order whose certificate was not fetched yet: its URL and
/// the certificate's key.
#[derive(Clone)]
struct Finalized {
    url: String,
    key: String,
}

/// The ACME client of the `[tls]` name.
pub struct Acme {
    pub name: String,
    pub directory: String,
    pub email: Option<String>,
    pub propagation: Duration,
    /// The Cloudflare API (`cloudflare::API`; a double in the tests).
    pub cloudflare_api: String,
    pub token_file: PathBuf,
    pub store: CertStore,
    pub http: HttpClient,
    /// How long the CA's checks are polled.
    pub retry: RetryPolicy,
    /// Where an attempt is cut off ([`ATTEMPT_LIMIT`]; shorter in the tests).
    pub attempt_limit: Duration,
    /// An order a cut-off attempt finalized (kept in memory only: the key
    /// of a certificate never issued is worth nothing after a restart).
    finalized: Mutex<Option<Finalized>>,
}

impl Acme {
    /// The client of `cfg`.
    pub fn new(cfg: &Config, http: HttpClient) -> Self {
        Self {
            name: cfg.name.clone(),
            directory: cfg.directory.clone(),
            email: cfg.email.clone(),
            propagation: Duration::from_secs(cfg.propagation_s),
            cloudflare_api: cfg.cloudflare_api.clone(),
            token_file: cfg.token_file.clone(),
            store: CertStore::new(&cfg.store),
            http,
            retry: RetryPolicy::new().timeout(CA_CHECK),
            attempt_limit: ATTEMPT_LIMIT,
            finalized: Mutex::new(None),
        }
    }

    fn account_path(&self) -> PathBuf {
        self.store.dir().join(ACCOUNT_FILE)
    }

    fn finalized(&self) -> std::sync::MutexGuard<'_, Option<Finalized>> {
        self.finalized
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The HTTP client for the CA: the verified HTTPS default, plain http
    /// only for a loopback directory (`tls::url_allowed`: a test double).
    fn builder(&self) -> Result<AccountBuilder, String> {
        if self.directory.starts_with("http://") {
            let plain =
                hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                    .build_http::<instant_acme::BodyWrapper<bytes::Bytes>>();
            return Ok(Account::builder_with_http(Box::new(plain)));
        }
        Account::builder().map_err(|e| format!("the ACME HTTP client: {e}"))
    }

    /// The account: the stored one of this directory, else a new one
    /// (stored at once, owner-only).
    async fn account(&self) -> Result<Account, String> {
        let path = self.account_path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("reading the ACME account {}: {e}", path.display())),
        };
        if let Some(account) = bytes.and_then(|b| stored_account(&b, &self.directory)) {
            return self
                .builder()?
                .from_credentials(account.credentials)
                .await
                .map_err(|e| format!("the ACME account: {e}"));
        }
        let contact = self.email.as_ref().map(|email| format!("mailto:{email}"));
        let contacts: Vec<&str> = contact.iter().map(String::as_str).collect();
        let (account, credentials) = self
            .builder()?
            .create(
                &NewAccount {
                    contact: &contacts,
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                self.directory.clone(),
                None,
            )
            .await
            .map_err(|e| format!("creating the ACME account: {e}"))?;
        let record = StoredAccount {
            directory: self.directory.clone(),
            credentials,
        };
        let json = serde_json::to_vec(&record).map_err(|e| format!("the ACME account: {e}"))?;
        super::cert::make_private_dir(self.store.dir())
            .and_then(|()| super::cert::replace(&path, &json, 0o600))
            .map_err(|e| format!("storing the ACME account {}: {e}", path.display()))?;
        info!(directory = %self.directory, path = %path.display(), "ACME: created an account");
        Ok(account)
    }

    /// Writes the DNS-01 record of every pending authorization and answers
    /// its challenge; the record ids go to `records` as they are made.
    async fn authorize(
        &self,
        order: &mut Order,
        dns: &Dns<'_>,
        zone: &str,
        records: &mut Vec<String>,
    ) -> Result<(), String> {
        let mut authorizations = order.authorizations();
        while let Some(next) = authorizations.next().await {
            let mut authz = next.map_err(|e| format!("ACME authorization: {e}"))?;
            match authz.status {
                AuthorizationStatus::Pending => {}
                AuthorizationStatus::Valid => {
                    info!(name = %self.name, "ACME: the CA still holds a valid authorization");
                    continue;
                }
                other => return Err(format!("ACME authorization is {other:?}")),
            }
            let mut challenge = authz
                .challenge(ChallengeType::Dns01)
                .ok_or("the CA offers no DNS-01 challenge")?;
            let fqdn = format!("_acme-challenge.{}", challenge.identifier());
            let value = challenge.key_authorization().dns_value();
            let id = dns.add_txt(zone, &fqdn, &value).await?;
            info!(record = %id, %fqdn, "ACME: challenge record written");
            records.push(id);
            info!(
                wait_s = self.propagation.as_secs(),
                "ACME: waiting for the record to propagate"
            );
            tokio::time::sleep(self.propagation).await;
            challenge
                .set_ready()
                .await
                .map_err(|e| format!("ACME challenge: {e}"))?;
            info!(%fqdn, "ACME: challenge answered");
        }
        let status = order
            .poll_ready(&self.retry)
            .await
            .map_err(|e| format!("ACME check of the DNS record: {e}"))?;
        if status == OrderStatus::Ready {
            info!(name = %self.name, "ACME: the CA accepted the record");
            Ok(())
        } else {
            Err(format!(
                "the CA did not accept the DNS record (order {status:?})"
            ))
        }
    }

    /// The certificate of an order a cut-off attempt finalized.
    async fn fetch(&self, account: &Account, finalized: Finalized) -> Result<Pem, String> {
        let mut order = account
            .order(finalized.url.clone())
            .await
            .map_err(|e| format!("ACME order {}: {e}", finalized.url))?;
        let chain = order
            .poll_certificate(&self.retry)
            .await
            .map_err(|e| format!("ACME certificate: {e}"))?;
        super::cert::checked(chain, finalized.key, &self.name)
    }

    /// Deletes the records in `records` (`zone`); the ones whose removal
    /// failed stay in it.
    async fn remove_records(&self, dns: &Dns<'_>, zone: &str, records: &mut Vec<String>) {
        let mut left = Vec::new();
        for id in records.drain(..) {
            match dns.delete(zone, &id).await {
                Ok(()) => info!(record = %id, "ACME: challenge record removed"),
                Err(why) => {
                    warn!(record = %id, "ACME: the challenge record stays: {why}");
                    left.push(id);
                }
            }
        }
        *records = left;
    }

    /// The ACME part of one attempt: a checked certificate for the name.
    /// `zone` gets the zone's id once found and `records` each challenge
    /// record's id while it exists, so the caller removes what a cut-off
    /// left.
    async fn issue(
        &self,
        dns: &Dns<'_>,
        zone: &mut Option<String>,
        records: &mut Vec<String>,
    ) -> Result<Pem, String> {
        let zone_id = dns.zone_id(&self.name).await?;
        info!(name = %self.name, zone = %zone_id, "ACME: Cloudflare zone found");
        *zone = Some(zone_id.clone());
        let fqdn = format!("_acme-challenge.{}", self.name);
        // A record of this box an interrupted attempt left behind.
        for id in dns.txt_records(&zone_id, &fqdn).await? {
            dns.delete(&zone_id, &id).await?;
            info!(record = %id, %fqdn, "ACME: removed a challenge record an earlier attempt left");
        }
        let account = self.account().await?;
        // An order a cut-off attempt finalized: its certificate first.
        let earlier = self.finalized().take();
        if let Some(finalized) = earlier {
            info!(order = %finalized.url, "ACME: fetching the certificate of an order finalized before");
            match self.fetch(&account, finalized).await {
                Ok(pem) => return Ok(pem),
                Err(why) => warn!(
                    "ACME: the order finalized before gave no certificate ({why}); ordering anew"
                ),
            }
        }
        let mut order = account
            .new_order(&NewOrder::new(&[Identifier::Dns(self.name.clone())]))
            .await
            .map_err(|e| format!("ACME order: {e}"))?;
        info!(name = %self.name, order = %order.url(), "ACME: order created");
        let authorized = self.authorize(&mut order, dns, &zone_id, records).await;
        self.remove_records(dns, &zone_id, records).await;
        authorized?;
        let key = order
            .finalize()
            .await
            .map_err(|e| format!("ACME finalize: {e}"))?;
        // Kept until the certificate is fetched: a cut-off from here on
        // costs no new order.
        *self.finalized() = Some(Finalized {
            url: order.url().to_owned(),
            key: key.clone(),
        });
        info!(order = %order.url(), "ACME: order finalized");
        let chain = order
            .poll_certificate(&self.retry)
            .await
            .map_err(|e| format!("ACME certificate: {e}"))?;
        self.finalized().take();
        super::cert::checked(chain, key, &self.name)
    }

    /// What an attempt needs before it asks anyone: the token, a store that
    /// can be written (before anything is ordered) and this box's id.
    fn prepare(&self) -> Result<(CfToken, String), String> {
        let token =
            super::token::load(&self.token_file)?.ok_or_else(|| no_token(&self.token_file))?;
        self.store.writable()?;
        Ok((token, box_id(&self.store)?))
    }

    /// The certificate an attempt got, before its end and its records.
    async fn get(&self) -> Result<Pem, String> {
        let (token, box_id) = self.prepare()?;
        let dns = Dns::new(&self.http, &self.cloudflare_api, &token, &box_id);
        let mut zone = None;
        let mut records = Vec::new();
        let got = tokio::time::timeout(
            self.attempt_limit,
            self.issue(&dns, &mut zone, &mut records),
        )
        .await
        .unwrap_or_else(|_| Err(cut_off(self.attempt_limit)));
        // A record the attempt left (cut off, or a removal that failed) is
        // removed now; one that still fails goes at the next attempt.
        if let Some(zone) = zone
            && !records.is_empty()
        {
            self.remove_records(&dns, &zone, &mut records).await;
        }
        got
    }

    /// One attempt: a new certificate, served and kept in memory first,
    /// then stored. `Ok(Some(pem))`: served, but the store refused it (the
    /// keeper stores it again); `Err(the wait before the next attempt)`
    /// when it failed.
    pub async fn renew(&self, https: &Https, state: &State) -> Result<Option<Pem>, Duration> {
        state.attempt(now_secs());
        info!(name = %self.name, directory = %self.directory, "ACME: getting a certificate");
        let served = self.get().await.and_then(|pem| {
            https.set_cert(&pem)?;
            state.serving(Source::Issued, pem.info.clone());
            Ok(pem)
        });
        match served {
            Ok(pem) => {
                state.acme_ok(now_secs());
                info!(name = %self.name, not_after = pem.info.not_after, "ACME: new certificate served");
                match self.store.save(&pem) {
                    Ok(()) => {
                        state.set_store_error(None);
                        info!(path = %self.store.path().display(), "ACME: certificate stored");
                        Ok(None)
                    }
                    Err(e) => {
                        let why = format!(
                            "storing the certificate {}: {e}",
                            self.store.path().display()
                        );
                        warn!(name = %self.name, "ACME: {why}; it is served from memory and stored again in {} s", STORE_RETRY.as_secs());
                        state.set_store_error(Some(why));
                        Ok(Some(pem))
                    }
                }
            }
            Err(why) => Err(failed(state, &self.name, why)),
        }
    }
}

/// Records a failed attempt (`why`) and logs it: the wait before the next.
fn failed(state: &State, name: &str, why: String) -> Duration {
    let (failures, repeated) = state.acme_failed(why.clone());
    let wait = next_attempt(&why, failures);
    if warns(&why, repeated) {
        warn!(
            name,
            failures,
            retry_s = wait.as_secs(),
            "ACME: no certificate: {why}"
        );
    } else {
        debug!(name, failures, "ACME: still no certificate: {why}");
    }
    wait
}

/// Runs one attempt in a task of its own: one that panics is a failed
/// attempt (logged, shown, retried with backoff), never the keeper's end.
pub async fn guarded<F>(attempt: F, state: &State, name: &str) -> Result<Option<Pem>, Duration>
where
    F: Future<Output = Result<Option<Pem>, Duration>> + Send + 'static,
{
    match tokio::spawn(attempt).await {
        Ok(outcome) => outcome,
        Err(e) => {
            let why = format!("the attempt failed: {e}");
            error!(name, "ACME: {why}");
            Err(failed(state, name, why))
        }
    }
}

/// One look at the certificate (see the module doc): the wait before the
/// next. `unsaved` holds a served certificate the store refused.
pub async fn step(
    acme: &Arc<Acme>,
    https: &Arc<Https>,
    state: &Arc<State>,
    unsaved: &mut Option<Pem>,
) -> Duration {
    if let Some(pem) = unsaved.as_ref() {
        match acme.store.save(pem) {
            Ok(()) => {
                info!(path = %acme.store.path().display(), "ACME: the served certificate is stored now");
                state.set_store_error(None);
                *unsaved = None;
            }
            Err(e) => {
                let why = format!(
                    "storing the certificate {}: {e}",
                    acme.store.path().display()
                );
                debug!(name = %acme.name, "ACME: still not stored: {why}");
                state.set_store_error(Some(why));
            }
        }
    }
    let now = now_secs();
    if unsaved.is_none() {
        let (source, served) = state.served();
        match stored(&acme.store, &acme.name) {
            Stored::Serve(pem) if swap_in(&pem, source, &served, now) => match https.set_cert(&pem)
            {
                Ok(()) => {
                    info!(name = %acme.name, not_after = pem.info.not_after,
                        "ACME: the stored certificate is served now");
                    state.serving(Source::Issued, pem.info.clone());
                }
                Err(why) => {
                    warn!(name = %acme.name, "ACME: the stored certificate is not served: {why}")
                }
            },
            Stored::Unusable(why) => state.set_cert_error(why),
            _ => {}
        }
    }
    let (source, served) = state.served();
    let wait = match plan(source, &served, now) {
        Plan::Keep => {
            debug!(name = %acme.name, "ACME: the served certificate is kept");
            state.set_next_attempt(None);
            CHECK_EVERY
        }
        Plan::Obtain => {
            let attempt = {
                let (acme, https, state) = (Arc::clone(acme), Arc::clone(https), Arc::clone(state));
                async move { acme.renew(&https, &state).await }
            };
            match guarded(attempt, state, &acme.name).await {
                Ok(None) => {
                    state.set_next_attempt(None);
                    CHECK_EVERY
                }
                Ok(Some(pem)) => {
                    *unsaved = Some(pem);
                    state.set_next_attempt(None);
                    CHECK_EVERY
                }
                Err(wait) => {
                    let secs = i64::try_from(wait.as_secs()).unwrap_or(i64::MAX);
                    state.set_next_attempt(Some(now_secs().saturating_add(secs)));
                    wait
                }
            }
        }
    };
    if unsaved.is_some() {
        wait.min(STORE_RETRY)
    } else {
        wait
    }
}

/// Keeps the name's certificate for the server's life (see the module doc).
pub async fn keep(acme: Arc<Acme>, https: Arc<Https>, state: Arc<State>) {
    let mut unsaved = None;
    loop {
        let wait = step(&acme, &https, &state, &mut unsaved).await;
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
#[path = "acme/tests.rs"]
mod tests;
