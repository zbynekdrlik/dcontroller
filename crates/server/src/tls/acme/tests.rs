//! Tests of `acme.rs` (fohmixer's, #247): the real ACME client
//! (instant-acme) against the local ACME double and the Cloudflare DNS API
//! double (`tls::doubles`), the keeper, and its pure decisions.

use std::sync::Arc;
use std::time::Duration;

use instant_acme::RetryPolicy;

use super::*;
use crate::tls::cert::{CertInfo, CertStore};
use crate::tls::cloudflare::txt_comment;
use crate::tls::doubles::ca::{self as ca_double, SharedCa};
use crate::tls::doubles::cloudflare::{self as cf, Shared as CfApi};
use crate::tls::doubles::test_ca::TestCa;
use crate::tls::tests::handshake;

const NAME: &str = "dc.example.org";
const DAY: i64 = 86_400;

fn cf_secret() -> String {
    "c".repeat(24)
}

/// The `[tls]` config of NAME in `dir` (the store and the token file
/// there) pointed at the two doubles.
fn config(dir: &std::path::Path, directory: &str, cf_base: &str) -> crate::tls::Config {
    crate::tls::Config {
        listen: vec!["127.0.0.1:1".parse().unwrap()],
        proxied: Vec::new(),
        name: NAME.into(),
        token_file: dir.join("acme.token"),
        store: dir.join("tls"),
        directory: directory.into(),
        email: Some("owner@example.org".into()),
        propagation_s: 0,
        cloudflare_api: cf_base.into(),
    }
}

fn set_token(dir: &std::path::Path) {
    std::fs::write(dir.join("acme.token"), format!("{}\n", cf_secret())).unwrap();
}

/// The two doubles and an ACME client of NAME pointed at them, with the
/// Cloudflare token set in `dir` when `with_token`.
async fn setup(dir: &std::path::Path, with_token: bool) -> (Acme, CfApi, SharedCa) {
    let (cf_base, cf_api) = cf::start(&cf_secret(), &[("example.org", "zone-1")]).await;
    let (directory, ca) = ca_double::start(Arc::clone(&cf_api)).await;
    if with_token {
        set_token(dir);
    }
    let mut acme = Acme::new(
        &config(dir, &directory, &cf_base),
        HttpClient::new().unwrap(),
    );
    acme.retry = RetryPolicy::new()
        .initial_delay(Duration::from_millis(10))
        .timeout(Duration::from_secs(5));
    (acme, cf_api, ca)
}

fn count(ca: &SharedCa, request: &str) -> usize {
    ca.lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.as_str() == request)
        .count()
}

fn count_prefix(ca: &SharedCa, prefix: &str) -> usize {
    ca.lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.starts_with(prefix))
        .count()
}

/// The listeners on a free loopback port serving `first`.
fn https(first: &Pem) -> (Arc<Https>, std::net::SocketAddr) {
    let https = Arc::new(Https::new(first).unwrap());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    https.serve(listener, axum::Router::new()).unwrap();
    (https, addr)
}

/// A state serving a self-signed certificate (as the start does without a
/// stored one), and the listeners serving it.
fn self_signed_start() -> (Arc<State>, Arc<Https>, std::net::SocketAddr) {
    let state = Arc::new(State::new(&config(
        std::path::Path::new("/x"),
        "https://ca",
        "https://cf",
    )));
    let first = crate::tls::cert::self_signed(NAME).unwrap();
    state.serving(Source::SelfSigned, first.info.clone());
    let (https, addr) = https(&first);
    (state, https, addr)
}

#[tokio::test]
async fn a_certificate_comes_by_dns01_and_the_record_goes_again() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, cf_api, ca) = setup(dir.path(), true).await;
    let pem = acme.get().await.unwrap();
    assert_eq!(pem.info.names, vec![NAME.to_owned()]);
    assert!(pem.info.not_after > now_secs());
    assert!(pem.chain.contains("BEGIN CERTIFICATE"));
    assert!(pem.key.contains("PRIVATE KEY"));
    // The challenge record was written with this box's comment, checked by
    // the CA, and removed.
    {
        let cf_state = cf_api.lock().unwrap();
        assert!(cf_state.records.is_empty(), "no record stays");
        assert!(
            cf_state
                .calls
                .iter()
                .any(|c| c == "POST /zones/zone-1/dns_records"),
            "{:?}",
            cf_state.calls
        );
        assert!(
            cf_state
                .calls
                .iter()
                .any(|c| c.starts_with("DELETE /zones/zone-1/dns_records/rec"))
        );
    }
    let accounts = ca.lock().unwrap().new_accounts.clone();
    assert_eq!(accounts.len(), 1);
    assert_eq!(
        accounts[0]["contact"],
        serde_json::json!(["mailto:owner@example.org"])
    );
    assert!(acme.account_path().is_file(), "the account is stored");
    // A second certificate reuses the stored account, and the CA reuses
    // the account's valid authorization: no new record, no challenge.
    acme.get().await.unwrap();
    assert_eq!(count(&ca, "POST /new-account"), 1);
    assert_eq!(count(&ca, "POST /new-order"), 2);
    let posts = cf_api
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|c| *c == "POST /zones/zone-1/dns_records")
        .count();
    assert_eq!(posts, 1);
    assert_eq!(count_prefix(&ca, "POST /chall/"), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn the_store_and_the_account_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (acme, _cf, _ca) = setup(dir.path(), true).await;
    let (state, https, _) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Ok(None));
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&acme.account_path()), 0o600);
    assert_eq!(mode(&acme.store.path()), 0o600);
    assert_eq!(mode(&acme.store.dir().join(BOX_ID_FILE)), 0o600);
    assert_eq!(mode(acme.store.dir()), 0o700);
    https.stop(Duration::from_millis(10));
}

#[test]
fn each_box_keeps_its_own_id() {
    let dir = tempfile::tempdir().unwrap();
    let store = CertStore::new(&dir.path().join("snv"));
    let id = box_id(&store).unwrap();
    assert!(is_box_id(&id), "{id}");
    assert_eq!(box_id(&store).unwrap(), id, "kept");
    let other = box_id(&CertStore::new(&dir.path().join("pp"))).unwrap();
    assert_ne!(other, id);
    // A file that holds no id gets a new one.
    std::fs::write(store.dir().join(BOX_ID_FILE), "not an id").unwrap();
    let new = box_id(&store).unwrap();
    assert!(is_box_id(&new) && new != id);
    // One that cannot be read is an error.
    std::fs::remove_file(store.dir().join(BOX_ID_FILE)).unwrap();
    std::fs::create_dir(store.dir().join(BOX_ID_FILE)).unwrap();
    assert!(box_id(&store).unwrap_err().starts_with("reading "));
}

#[tokio::test]
async fn a_record_this_box_left_is_removed_first_and_the_other_boxs_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, cf_api, _ca) = setup(dir.path(), true).await;
    let fqdn = format!("_acme-challenge.{NAME}");
    let ours = txt_comment(&box_id(&acme.store).unwrap());
    cf_api
        .lock()
        .unwrap()
        .records
        .insert("stale".into(), (fqdn.clone(), "old-value".into(), ours));
    // The other rig box's challenge in flight, and another client's record.
    cf_api.lock().unwrap().records.insert(
        "other-box".into(),
        (
            fqdn.clone(),
            "theirs".into(),
            txt_comment("00000000ffffffff"),
        ),
    );
    cf_api.lock().unwrap().records.insert(
        "foreign".into(),
        (fqdn.clone(), "certbot's".into(), "certbot".into()),
    );
    acme.get().await.unwrap();
    let records = cf_api.lock().unwrap().records.clone();
    assert_eq!(
        records.keys().collect::<Vec<_>>(),
        vec!["foreign", "other-box"]
    );
    let calls = cf_api.lock().unwrap().calls.clone();
    assert!(calls.contains(&"DELETE /zones/zone-1/dns_records/stale".to_owned()));
    assert!(
        !calls
            .iter()
            .any(|c| c.ends_with("/other-box") || c.ends_with("/foreign"))
    );
}

#[tokio::test]
async fn a_refused_challenge_is_an_error_and_the_record_still_goes() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, cf_api, ca) = setup(dir.path(), true).await;
    ca.lock().unwrap().refuse_challenges = true;
    let error = acme.get().await.unwrap_err();
    assert!(error.starts_with("ACME challenge: "), "{error}");
    assert!(
        error.contains("no TXT record with the key authorization"),
        "{error}"
    );
    assert!(
        cf_api.lock().unwrap().records.is_empty(),
        "removed after the failure too"
    );
    assert!(!acme.store.path().exists());
}

#[tokio::test]
async fn a_record_of_a_cut_off_attempt_is_removed_after_the_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, cf_api, _ca) = setup(dir.path(), true).await;
    // The record is written, then the propagation wait outlasts the attempt.
    // The limit must cover every step before the record (account, order,
    // zone lookup, the write) on a loaded machine: 500 ms did not once
    // (15.12.2026, the record not yet written at the cut), so the limit is
    // seconds and the propagation wait far longer, never a race.
    acme.propagation = Duration::from_secs(3600);
    acme.attempt_limit = Duration::from_secs(3);
    let (state, https, _) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    assert_eq!(
        state.snapshot(now_secs()).error.as_deref(),
        Some("the attempt did not end within 3s")
    );
    let cf_state = cf_api.lock().unwrap();
    assert!(
        cf_state
            .calls
            .iter()
            .any(|c| c == "POST /zones/zone-1/dns_records"),
        "the record was written: {:?}",
        cf_state.calls
    );
    assert!(cf_state.records.is_empty(), "removed after the cut-off");
    drop(cf_state);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn without_a_token_nothing_is_asked_of_anyone() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, cf_api, ca) = setup(dir.path(), false).await;
    let error = acme.get().await.unwrap_err();
    assert!(error.starts_with(NO_TOKEN), "{error}");
    assert!(error.contains("acme.token is missing"), "{error}");
    assert!(cf_api.lock().unwrap().calls.is_empty());
    assert!(ca.lock().unwrap().requests.is_empty());
    assert!(!acme.store.dir().exists(), "nothing written");
}

#[tokio::test]
async fn cloudflare_errors_stop_the_attempt_before_the_ca() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, cf_api, ca) = setup(dir.path(), true).await;
    acme.name = "dc.elsewhere.org".into();
    let error = acme.get().await.unwrap_err();
    assert!(
        error.starts_with("no Cloudflare zone for dc.elsewhere.org"),
        "{error}"
    );
    acme.name = NAME.into();
    cf_api.lock().unwrap().fail = Some((500, "Internal error".into()));
    let error = acme.get().await.unwrap_err();
    assert!(error.ends_with("HTTP 500: Internal error"), "{error}");
    assert!(ca.lock().unwrap().requests.is_empty());
    // A token file that is no token.
    std::fs::write(&acme.token_file, b"no").unwrap();
    assert!(
        acme.get()
            .await
            .unwrap_err()
            .contains("does not hold a Cloudflare API token")
    );
}

#[tokio::test]
async fn another_directory_or_a_corrupt_file_gets_a_new_account() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, cf_api, ca) = setup(dir.path(), true).await;
    acme.email = None;
    acme.get().await.unwrap();
    let accounts = ca.lock().unwrap().new_accounts.clone();
    assert_eq!(accounts[0]["contact"], serde_json::json!([]));
    // Another CA (staging → production): a new account there.
    let (other, other_ca) = ca_double::start(Arc::clone(&cf_api)).await;
    acme.directory = other;
    acme.get().await.unwrap();
    assert_eq!(count(&other_ca, "POST /new-account"), 1);
    // Back to the first CA: the stored account is the other CA's now.
    let first = ca.lock().unwrap().base.clone();
    acme.directory = format!("{first}/directory");
    std::fs::write(acme.account_path(), b"{not json").unwrap();
    acme.get().await.unwrap();
    assert_eq!(count(&ca, "POST /new-account"), 2);
    // An account file that cannot be read is an error, never replaced.
    std::fs::remove_file(acme.account_path()).unwrap();
    std::fs::create_dir(acme.account_path()).unwrap();
    assert!(
        acme.get()
            .await
            .unwrap_err()
            .starts_with("reading the ACME account")
    );
}

#[test]
fn an_https_directory_uses_the_verified_client() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _inside = runtime.enter();
    let cfg = config(
        dir.path(),
        "https://acme-staging-v02.api.letsencrypt.org/directory",
        crate::tls::cloudflare::API,
    );
    let acme = Acme::new(&cfg, HttpClient::new().unwrap());
    assert!(acme.builder().is_ok());
    assert_eq!(
        crate::tls::LETS_ENCRYPT,
        "https://acme-v02.api.letsencrypt.org/directory"
    );
    assert_eq!(acme.attempt_limit, ATTEMPT_LIMIT);
}

#[tokio::test]
async fn the_keeper_gets_serves_and_stores_a_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, _cf, ca) = setup(dir.path(), true).await;
    let (state, https, addr) = self_signed_start();
    let store = acme.store.clone();
    let task = tokio::spawn(keep(Arc::new(acme), Arc::clone(&https), Arc::clone(&state)));
    for _ in 0..500 {
        if matches!(stored(&store, NAME), Stored::Serve(_)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    task.abort();
    let status = state.snapshot(now_secs());
    assert_eq!(status.source, Source::Issued);
    assert!(status.last_issued.is_some());
    assert!(status.last_attempt.is_some());
    assert_eq!((status.error, status.failures), (None, 0));
    assert_eq!((status.next_attempt, status.store_error), (None, None));
    let Stored::Serve(pem) = stored(&store, NAME) else {
        panic!("nothing stored")
    };
    assert_eq!(status.not_after, pem.info.not_after);
    // The listener serves the CA's certificate now (the self-signed one
    // fails a check that trusts only the CA).
    let ca_pem = ca.lock().unwrap().test_ca.pem.clone();
    let served = handshake(addr, NAME, &ca_pem).await.unwrap();
    assert_eq!(served, pem.info);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_failed_attempt_is_counted_and_keeps_the_served_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, cf_api, ca) = setup(dir.path(), false).await;
    // The old certificate, 10 days left, is stored and served.
    let old_ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = old_ca.leaf(&[NAME], now - 80 * DAY, now + 10 * DAY);
    let old = crate::tls::cert::checked(chain, key, NAME).unwrap();
    acme.store.save(&old).unwrap();
    let (https, addr) = https(&old);
    let state = State::new(&config(dir.path(), "https://ca", "https://cf"));
    state.serving(Source::Issued, old.info.clone());
    assert_eq!(plan(Source::Issued, &old.info, now), Plan::Obtain);
    // No token: retried every 5 minutes, the old certificate stays.
    assert_eq!(acme.renew(&https, &state).await, Err(NO_TOKEN_RETRY));
    assert_eq!(acme.renew(&https, &state).await, Err(NO_TOKEN_RETRY));
    let status = state.snapshot(now);
    assert!(status.error.as_deref().unwrap().starts_with(NO_TOKEN));
    assert_eq!(status.failures, 2);
    assert_eq!(
        (status.source, status.not_after),
        (Source::Issued, old.info.not_after)
    );
    let served = handshake(addr, NAME, &old_ca.pem).await.unwrap();
    assert_eq!(served.not_after, now + 10 * DAY);
    // With the token there, the next attempt succeeds, resets the count and
    // serves the CA's certificate.
    set_token(dir.path());
    assert_eq!(acme.renew(&https, &state).await, Ok(None));
    let status = state.snapshot(now);
    assert_eq!((status.failures, status.error.clone()), (0, None));
    let ca_pem = ca.lock().unwrap().test_ca.pem.clone();
    let served = handshake(addr, NAME, &ca_pem).await.unwrap();
    assert!(served.not_after > now + 30 * DAY, "{served:?}");
    assert_eq!(status.not_after, served.not_after);
    // A refused challenge (a new authorization: another account) is an
    // error retried after a minute, then two; the record goes, the new
    // certificate stays served and stored.
    std::fs::remove_file(acme.account_path()).unwrap();
    ca.lock().unwrap().refuse_challenges = true;
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    assert_eq!(acme.renew(&https, &state).await, Err(2 * FIRST_RETRY));
    assert!(cf_api.lock().unwrap().records.is_empty(), "no record stays");
    assert_eq!(handshake(addr, NAME, &ca_pem).await.unwrap(), served);
    let Stored::Serve(kept) = stored(&acme.store, NAME) else {
        panic!("the stored certificate went")
    };
    assert_eq!(kept.info, served);
    let status = state.snapshot(now);
    assert_eq!(status.failures, 2);
    assert!(status.error.unwrap().starts_with("ACME challenge: "));
    // The CA's rate limit: the same, the certificate stays.
    ca.lock().unwrap().refuse_challenges = false;
    ca.lock().unwrap().rate_limited = true;
    assert_eq!(acme.renew(&https, &state).await, Err(4 * FIRST_RETRY));
    let why = state.snapshot(now).error.unwrap();
    assert!(
        why.starts_with("ACME order: ") && why.contains("rateLimited"),
        "{why}"
    );
    assert_eq!(handshake(addr, NAME, &ca_pem).await.unwrap(), served);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_store_that_cannot_be_written_orders_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, cf_api, ca) = setup(dir.path(), true).await;
    // The store's folder would be under a file.
    std::fs::write(dir.path().join("file"), b"x").unwrap();
    acme.store = CertStore::new(&dir.path().join("file").join("tls"));
    let (state, https, _) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    let why = state.snapshot(now_secs()).error.unwrap();
    assert!(why.contains("cannot be written"), "{why}");
    assert!(ca.lock().unwrap().requests.is_empty(), "nothing ordered");
    assert!(cf_api.lock().unwrap().calls.is_empty());
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_certificate_the_store_refuses_is_served_kept_and_never_ordered_again() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, _cf, ca) = setup(dir.path(), true).await;
    // The store takes the probe, the box id and the account, but not the
    // certificate (its file's place is a folder).
    std::fs::create_dir_all(acme.store.path()).unwrap();
    let acme = Arc::new(acme);
    let (state, https, addr) = self_signed_start();
    let mut unsaved = None;
    // The first look orders one: served at once from memory.
    let wait = step(&acme, &https, &state, &mut unsaved).await;
    assert_eq!(wait, STORE_RETRY, "the store is tried again in minutes");
    assert!(unsaved.is_some());
    let ca_pem = ca.lock().unwrap().test_ca.pem.clone();
    let served = handshake(addr, NAME, &ca_pem).await.unwrap();
    let status = state.snapshot(now_secs());
    assert_eq!(
        (status.source, status.not_after),
        (Source::Issued, served.not_after)
    );
    assert!(
        status
            .store_error
            .as_deref()
            .unwrap()
            .starts_with("storing the certificate"),
        "{status:?}"
    );
    assert_eq!((status.error, status.failures), (None, 0));
    // The next looks plan from the served certificate: nothing ordered
    // again while the store still refuses it (5 per name in 7 days).
    for _ in 0..3 {
        assert_eq!(step(&acme, &https, &state, &mut unsaved).await, STORE_RETRY);
    }
    assert_eq!(count(&ca, "POST /new-order"), 1);
    assert_eq!(count_prefix(&ca, "POST /finalize/"), 1);
    // The store takes it once it can: stored, the error gone, still one order.
    std::fs::remove_dir(acme.store.path()).unwrap();
    assert_eq!(step(&acme, &https, &state, &mut unsaved).await, CHECK_EVERY);
    assert!(unsaved.is_none());
    let Stored::Serve(pem) = stored(&acme.store, NAME) else {
        panic!("not stored")
    };
    assert_eq!(pem.info, served);
    assert_eq!(state.snapshot(now_secs()).store_error, None);
    assert_eq!(count(&ca, "POST /new-order"), 1);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn an_attempt_cut_off_after_its_order_was_finalized_keeps_the_order() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, _cf, ca) = setup(dir.path(), true).await;
    // The CA is slow to issue: the attempt is cut off while it polls.
    ca.lock().unwrap().hold_certificates = true;
    acme.attempt_limit = Duration::from_millis(1500);
    let (state, https, addr) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    assert_eq!(count_prefix(&ca, "POST /finalize/"), 1);
    assert_eq!(state.snapshot(now_secs()).source, Source::SelfSigned);
    // The CA issues it now: the next attempt fetches that order's
    // certificate, with no new order and no new finalize.
    ca.lock().unwrap().hold_certificates = false;
    assert_eq!(acme.renew(&https, &state).await, Ok(None));
    assert_eq!(count(&ca, "POST /new-order"), 1);
    assert_eq!(count_prefix(&ca, "POST /finalize/"), 1);
    let ca_pem = ca.lock().unwrap().test_ca.pem.clone();
    let served = handshake(addr, NAME, &ca_pem).await.unwrap();
    assert_eq!(state.snapshot(now_secs()).not_after, served.not_after);
    assert!(!acme.order_path().exists(), "dropped once fetched");
    https.stop(Duration::from_millis(10));
}

/// A client of the same box (the same store and doubles) as `acme`, as
/// after a restart: nothing in memory.
fn restarted(acme: &Acme, dir: &std::path::Path) -> Acme {
    let mut again = Acme::new(
        &config(dir, &acme.directory, &acme.cloudflare_api),
        HttpClient::new().unwrap(),
    );
    again.retry = acme.retry;
    again
}

#[tokio::test]
async fn a_fetch_that_fails_keeps_the_order_and_a_restart_fetches_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, _cf, ca) = setup(dir.path(), true).await;
    // The CA is slow to issue, longer than the client polls: the fetch
    // fails (no cut-off: the attempt ends by itself).
    ca.lock().unwrap().hold_certificates = true;
    acme.retry = RetryPolicy::new()
        .initial_delay(Duration::from_millis(10))
        .timeout(Duration::from_millis(300));
    let (state, https, addr) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    let why = state.snapshot(now_secs()).error.unwrap();
    assert!(why.contains("the finalized order is kept"), "{why}");
    assert_eq!(count_prefix(&ca, "POST /finalize/"), 1);
    // Kept in the store, owner-only, without its key in any message.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(acme.order_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(!why.contains("PRIVATE KEY"));
    // Fails again: still the same order, none new.
    assert_eq!(acme.renew(&https, &state).await, Err(2 * FIRST_RETRY));
    assert_eq!(count(&ca, "POST /new-order"), 1);
    assert!(acme.order_path().is_file());
    // After a restart (nothing in memory) the CA issues it: the order in
    // the store is fetched, with no new order and no new finalize.
    ca.lock().unwrap().hold_certificates = false;
    let again = restarted(&acme, dir.path());
    assert_eq!(again.renew(&https, &state).await, Ok(None));
    assert_eq!(count(&ca, "POST /new-order"), 1);
    assert_eq!(count_prefix(&ca, "POST /finalize/"), 1);
    let ca_pem = ca.lock().unwrap().test_ca.pem.clone();
    let served = handshake(addr, NAME, &ca_pem).await.unwrap();
    assert_eq!(state.snapshot(now_secs()).not_after, served.not_after);
    assert!(!again.order_path().exists(), "dropped once fetched");
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn an_order_the_ca_lost_is_dropped_and_one_ordered_anew() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, _cf, ca) = setup(dir.path(), true).await;
    ca.lock().unwrap().hold_certificates = true;
    acme.retry = RetryPolicy::new()
        .initial_delay(Duration::from_millis(10))
        .timeout(Duration::from_millis(300));
    let (state, https, _) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    assert!(acme.order_path().is_file());
    // The CA no longer knows it (a 404): dropped, and a new one ordered.
    ca.lock().unwrap().forget_orders();
    ca.lock().unwrap().hold_certificates = false;
    assert_eq!(acme.renew(&https, &state).await, Ok(None));
    assert_eq!(count(&ca, "POST /new-order"), 2);
    assert!(!acme.order_path().exists());
    assert_eq!(state.snapshot(now_secs()).source, Source::Issued);
    https.stop(Duration::from_millis(10));
}

#[test]
fn the_cas_answers_tell_a_lost_order_from_a_passing_trouble() {
    let problem = |status: Option<u16>, kind: &str| {
        instant_acme::Error::Api(instant_acme::Problem {
            r#type: Some(format!("urn:ietf:params:acme:error:{kind}")),
            detail: None,
            status,
            subproblems: Vec::new(),
        })
    };
    assert!(gone(&problem(Some(404), "malformed")));
    assert!(gone(&problem(Some(403), "unauthorized")));
    assert!(gone(&problem(None, "malformed")));
    assert!(gone(&instant_acme::Error::Str(
        "no certificates received from ACME CA"
    )));
    assert!(!gone(&problem(Some(429), "rateLimited")));
    assert!(!gone(&problem(Some(500), "serverInternal")));
    assert!(!gone(&instant_acme::Error::Timeout(None)));
}

#[tokio::test]
async fn an_attempt_that_never_ends_is_cut_off_and_serves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut acme, _cf, _ca) = setup(dir.path(), true).await;
    // A CA that takes the connection and never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    acme.directory = format!("http://{}/directory", silent.local_addr().unwrap());
    acme.attempt_limit = Duration::from_millis(300);
    let (state, https, _) = self_signed_start();
    assert_eq!(acme.renew(&https, &state).await, Err(FIRST_RETRY));
    let status = state.snapshot(now_secs());
    assert_eq!(
        status.error.as_deref(),
        Some("the attempt did not end within 300ms")
    );
    assert_eq!((status.failures, status.source), (1, Source::SelfSigned));
    assert!(!acme.store.path().exists());
    drop(silent);
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn an_attempt_that_panics_is_a_failed_attempt_with_backoff() {
    let (state, https, _) = self_signed_start();
    let outcome = guarded(async { panic!("a test attempt panics") }, &state, NAME).await;
    assert_eq!(outcome, Err(FIRST_RETRY));
    let status = state.snapshot(now_secs());
    assert_eq!(status.failures, 1);
    let why = status.error.unwrap();
    assert!(
        why.starts_with("the attempt failed: ") && why.contains("panicked"),
        "{why}"
    );
    // The next one waits longer; one that works goes through.
    let outcome = guarded(async { panic!("again") }, &state, NAME).await;
    assert_eq!(outcome, Err(2 * FIRST_RETRY));
    assert_eq!(guarded(async { Ok(None) }, &state, NAME).await, Ok(None));
    https.stop(Duration::from_millis(10));
}

#[tokio::test]
async fn a_stored_certificate_that_is_not_served_is_swapped_in_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (acme, _cf, ca) = setup(dir.path(), true).await;
    // Put by hand (or stored by another run): 60 days left.
    let own_ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = own_ca.leaf(&[NAME], now - DAY, now + 60 * DAY);
    let by_hand = crate::tls::cert::checked(chain, key, NAME).unwrap();
    acme.store.save(&by_hand).unwrap();
    let acme = Arc::new(acme);
    let (state, https, addr) = self_signed_start();
    let mut unsaved = None;
    assert_eq!(step(&acme, &https, &state, &mut unsaved).await, CHECK_EVERY);
    assert_eq!(
        handshake(addr, NAME, &own_ca.pem).await.unwrap(),
        by_hand.info
    );
    let status = state.snapshot(now);
    assert_eq!(
        (status.source, status.not_after),
        (Source::Issued, by_hand.info.not_after)
    );
    assert!(ca.lock().unwrap().requests.is_empty(), "nothing ordered");
    // Another one with another end replaces it at the next look.
    let (chain, key) = own_ca.leaf(&[NAME], now - DAY, now + 70 * DAY);
    let newer = crate::tls::cert::checked(chain, key, NAME).unwrap();
    acme.store.save(&newer).unwrap();
    step(&acme, &https, &state, &mut unsaved).await;
    assert_eq!(
        handshake(addr, NAME, &own_ca.pem).await.unwrap(),
        newer.info
    );
    https.stop(Duration::from_millis(10));
}

#[test]
fn failed_attempts_are_retried_after_a_minute_doubling_to_six_hours() {
    let min = |m: u64| Duration::from_secs(60 * m);
    assert_eq!(retry_delay(0), min(1));
    assert_eq!(retry_delay(1), min(1));
    assert_eq!(retry_delay(2), min(2));
    assert_eq!(retry_delay(3), min(4));
    assert_eq!(retry_delay(9), min(256));
    assert_eq!(retry_delay(10), min(360));
    assert_eq!(retry_delay(u32::MAX), min(360));
    assert_eq!(FIRST_RETRY, min(1));
    assert_eq!(MAX_RETRY, min(360));
    assert_eq!(CHECK_EVERY, min(720));
    assert_eq!(STORE_RETRY, min(5));
}

#[test]
fn an_attempt_is_cut_off_far_beyond_a_slow_one_that_works() {
    assert_eq!(CA_CHECK, Duration::from_secs(120));
    assert_eq!(ATTEMPT_LIMIT, Duration::from_secs(1800));
    let slowest = Duration::from_secs(crate::tls::MAX_PROPAGATION_S)
        + 2 * CA_CHECK
        + 10 * crate::tls::http_client::TIMEOUT;
    assert!(ATTEMPT_LIMIT > slowest, "{slowest:?}");
    assert_eq!(
        cut_off(ATTEMPT_LIMIT),
        "the attempt did not end within 1800s"
    );
}

#[test]
fn a_missing_token_is_looked_for_every_five_minutes_and_warned_of_once() {
    let why = no_token(std::path::Path::new("/etc/dcontroller/acme.token"));
    assert!(why.starts_with(NO_TOKEN));
    assert_eq!(NO_TOKEN_RETRY, Duration::from_secs(300));
    assert_eq!(next_attempt(&why, 1), NO_TOKEN_RETRY);
    assert_eq!(next_attempt(&why, 12), NO_TOKEN_RETRY);
    assert_eq!(next_attempt("HTTP 500", 1), FIRST_RETRY);
    assert_eq!(next_attempt("HTTP 500", 12), MAX_RETRY);
    assert!(warns(&why, false));
    assert!(!warns(&why, true));
    assert!(warns("HTTP 500", true));
    assert!(warns("HTTP 500", false));
}

#[test]
fn a_stored_account_counts_for_its_own_directory_only() {
    let directory = "https://ca.example/directory";
    let bytes = serde_json::to_vec(&serde_json::json!({
        "directory": directory,
        "credentials": {
            "id": "https://ca.example/acct/1",
            "key_pkcs8": "AAAA",
            "directory": directory,
        },
    }))
    .unwrap();
    assert!(stored_account(&bytes, directory).is_some());
    assert!(stored_account(&bytes, "https://other.example/directory").is_none());
    assert!(stored_account(b"{not json", directory).is_none());
    // The key in a file of another shape never reaches the log.
    let quoted = "QUOTEDVALUE";
    let odd = format!(r#"{{"directory": "{directory}", "credentials": "{quoted}"}}"#);
    let error = serde_json::from_str::<StoredAccount>(&odd)
        .err()
        .expect("a string is no account");
    assert!(
        error.to_string().contains(quoted),
        "serde quotes it: {error}"
    );
    let problem = parse_problem(&error);
    assert!(!problem.contains(quoted), "{problem}");
    assert!(
        problem.starts_with("Data error at line 1 column "),
        "{problem}"
    );
}

#[test]
fn the_served_certificate_is_kept_until_thirty_days_are_left() {
    let now = 1_000_000_000;
    let info = |days: i64| CertInfo {
        names: vec![NAME.into()],
        not_after: now + days * DAY,
    };
    assert_eq!(plan(Source::Issued, &info(60), now), Plan::Keep);
    assert_eq!(plan(Source::Issued, &info(30), now), Plan::Keep);
    assert_eq!(plan(Source::Issued, &info(29), now), Plan::Obtain);
    // A self-signed one is never kept, however long it runs.
    assert_eq!(plan(Source::SelfSigned, &info(365), now), Plan::Obtain);
}

#[test]
fn a_stored_certificate_is_swapped_in_when_it_is_not_what_is_served() {
    let now = 1_000_000_000;
    let pem = |days: i64| Pem {
        chain: String::new(),
        key: String::new(),
        info: CertInfo {
            names: vec![NAME.into()],
            not_after: now + days * DAY,
        },
    };
    let served = pem(60).info;
    assert!(swap_in(&pem(60), Source::SelfSigned, &served, now));
    assert!(!swap_in(&pem(60), Source::Issued, &served, now), "the same");
    assert!(swap_in(&pem(70), Source::Issued, &served, now));
    assert!(
        swap_in(&pem(10), Source::Issued, &served, now),
        "another end"
    );
    assert!(
        !swap_in(&pem(-1), Source::SelfSigned, &served, now),
        "expired"
    );
}

#[test]
fn the_store_tells_missing_from_unusable() {
    let dir = tempfile::tempdir().unwrap();
    let store = CertStore::new(&dir.path().join("tls"));
    assert_eq!(stored(&store, NAME), Stored::Missing);
    let ca = TestCa::new();
    let now = now_secs();
    let (chain, key) = ca.leaf(&["other.example.org"], now - DAY, now + 90 * DAY);
    std::fs::create_dir_all(store.dir()).unwrap();
    std::fs::write(store.path(), format!("{key}{chain}")).unwrap();
    let Stored::Unusable(why) = stored(&store, NAME) else {
        panic!("another name's certificate is served")
    };
    assert!(why.contains("not dc.example.org"), "{why}");
}
