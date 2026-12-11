//! The certificate of the `[tls]` name from an ACME CA (#247, fohmixer's
//! `acme.rs`): Let's Encrypt by DNS-01 through the Cloudflare DNS API, in
//! the server itself.
//!
//! [`keep`] runs for the server's life: a stored certificate with 30 days
//! or more left is kept (checked every [`CHECK_EVERY`]); otherwise one
//! attempt orders a new one, writes the challenge record, lets it reach
//! Cloudflare's name servers (`[tls] propagation_s`), answers the
//! challenge, removes the record (always, also after a failure), stores the
//! certificate and its key and swaps them into the listeners. A failed
//! attempt is logged with its reason, shown in `/healthz` and retried after
//! [`next_attempt`] (1 min doubling to 6 h; every 5 min while no token is
//! there, logged once); the old certificate keeps being served meanwhile.
//!
//! The ACME account's key is `<store>/acme_account.json` (owner-only); the
//! Cloudflare token is `[tls] token_file`, read at each attempt.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use instant_acme::{
    Account, AccountBuilder, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier,
    NewAccount, NewOrder, Order, OrderStatus, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::cert::{CertStore, Pem};
use super::cloudflare::Dns;
use super::http_client::HttpClient;
use super::listen::Https;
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

/// What the keeper finds in the store for the name.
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
        Err(e) => Stored::Unusable(format!("reading {}: {e}", store.cert_path().display())),
    }
}

/// What the keeper does with the stored certificate at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// It has 30 days or more: keep it.
    Keep,
    /// None, unusable or due: get a new one.
    Obtain,
}

/// The plan for `stored` at `now`.
pub fn plan(stored: &Stored, now: i64) -> Plan {
    match stored {
        Stored::Serve(pem) if !pem.info.renewal_due(now) => Plan::Keep,
        _ => Plan::Obtain,
    }
}

/// The account on disk: the directory it belongs to and its credentials.
#[derive(Serialize, Deserialize)]
struct StoredAccount {
    directory: String,
    credentials: AccountCredentials,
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
        }
    }

    fn account_path(&self) -> PathBuf {
        self.store.dir().join(ACCOUNT_FILE)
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

    /// One attempt: a new certificate for the name, checked.
    pub async fn issue(&self) -> Result<Pem, String> {
        let token =
            super::token::load(&self.token_file)?.ok_or_else(|| no_token(&self.token_file))?;
        let dns = Dns::new(&self.http, &self.cloudflare_api, &token);
        let zone = dns.zone_id(&self.name).await?;
        info!(name = %self.name, %zone, "ACME: Cloudflare zone found");
        let fqdn = format!("_acme-challenge.{}", self.name);
        // A record an interrupted attempt left behind.
        for id in dns.txt_records(&zone, &fqdn).await? {
            dns.delete(&zone, &id).await?;
            info!(record = %id, %fqdn, "ACME: removed a challenge record an earlier attempt left");
        }
        let account = self.account().await?;
        let mut order = account
            .new_order(&NewOrder::new(&[Identifier::Dns(self.name.clone())]))
            .await
            .map_err(|e| format!("ACME order: {e}"))?;
        info!(name = %self.name, "ACME: order created");
        let mut records = Vec::new();
        let authorized = self.authorize(&mut order, &dns, &zone, &mut records).await;
        for id in &records {
            match dns.delete(&zone, id).await {
                Ok(()) => info!(record = %id, "ACME: challenge record removed"),
                Err(why) => warn!(record = %id, "ACME: the challenge record stays: {why}"),
            }
        }
        authorized?;
        let key = order
            .finalize()
            .await
            .map_err(|e| format!("ACME finalize: {e}"))?;
        let chain = order
            .poll_certificate(&self.retry)
            .await
            .map_err(|e| format!("ACME certificate: {e}"))?;
        let pem = super::cert::checked(chain, key, &self.name)?;
        info!(name = %self.name, not_after = pem.info.not_after, "ACME: certificate received");
        Ok(pem)
    }

    /// A new certificate, stored and served.
    async fn obtain(&self, https: &Https, state: &State) -> Result<Pem, String> {
        let pem = self.issue().await?;
        self.store
            .save(&pem)
            .map_err(|e| format!("storing the certificate: {e}"))?;
        info!(store = %self.store.dir().display(), "ACME: certificate stored");
        https.set_cert(&pem)?;
        state.serving(Source::Issued, pem.info.clone());
        Ok(pem)
    }

    /// One attempt that stores and serves what it gets, cut off at the
    /// limit: `Err(the wait before the next one)` when it fails.
    pub async fn renew(&self, https: &Https, state: &State) -> Result<(), Duration> {
        state.attempt(now_secs());
        info!(name = %self.name, directory = %self.directory, "ACME: getting a certificate");
        // Only `issue` awaits before the store, so a cut-off attempt has
        // stored and served nothing; a challenge record it leaves goes at
        // the next attempt.
        let attempt = tokio::time::timeout(self.attempt_limit, self.obtain(https, state));
        match attempt
            .await
            .unwrap_or_else(|_| Err(cut_off(self.attempt_limit)))
        {
            Ok(pem) => {
                state.acme_ok(now_secs());
                info!(name = %self.name, not_after = pem.info.not_after, "ACME: new certificate served");
                Ok(())
            }
            Err(why) => {
                let (failures, repeated) = state.acme_failed(why.clone());
                let wait = next_attempt(&why, failures);
                if warns(&why, repeated) {
                    warn!(name = %self.name, failures, retry_s = wait.as_secs(),
                        "ACME: no certificate: {why}");
                } else {
                    debug!(name = %self.name, failures, "ACME: still no certificate: {why}");
                }
                Err(wait)
            }
        }
    }
}

/// Keeps the name's certificate for the server's life (see the module doc).
pub async fn keep(acme: Acme, https: Arc<Https>, state: Arc<State>) {
    loop {
        let now = now_secs();
        let found = stored(&acme.store, &acme.name);
        let wait = match plan(&found, now) {
            Plan::Keep => {
                debug!(name = %acme.name, "ACME: the stored certificate is kept");
                state.set_next_attempt(None);
                CHECK_EVERY
            }
            Plan::Obtain => match acme.renew(&https, &state).await {
                Ok(()) => {
                    state.set_next_attempt(None);
                    CHECK_EVERY
                }
                Err(wait) => {
                    let secs = i64::try_from(wait.as_secs()).unwrap_or(i64::MAX);
                    state.set_next_attempt(Some(now_secs().saturating_add(secs)));
                    wait
                }
            },
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
#[path = "acme/tests.rs"]
mod tests;
