//! Which dstack each Dante device runs, against the version pinned for it
//! in the rig (#277). The rig runs pinned apps, not the latest releases:
//! camera-box's pin files name the dstack of the OBS and intercom builds
//! it installs. Each `[[dstack_pins]]` of the box's config names one such
//! file, the key to read in it and the model of the devices it pins. The
//! file itself is read (every [`EVERY`]), never a copy of its value. A
//! file that cannot be reached keeps the last value; one that answers and
//! names no such pin any more drops it. A device no pin names is not
//! judged.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::Deserialize;
use tracing::{info, warn};

use axum::http::{Request, StatusCode, Uri, header};
use bytes::Bytes;
use http_body_util::Full;
use wstack_https::http::{self, Http};

/// How long one exchange (the request and the whole answer) may take.
const TIMEOUT: Duration = Duration::from_secs(10);

/// How often the pin files are read.
const EVERY: Duration = Duration::from_secs(15 * 60);
/// After a round with a failed read the next one comes sooner, then twice
/// as late each time up to [`EVERY`].
const RETRY: Duration = Duration::from_secs(60);

/// Why an entry's pin was not read.
#[derive(Debug, PartialEq, Eq)]
enum Miss {
    /// No answer, or the server's own trouble: the last pin stays.
    Unreachable(String),
    /// The file is not there, or has no such version: there is no pin.
    Gone(String),
}

/// One `[[dstack_pins]]` entry.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The devices it pins: their model, as `/api/devices` says it
    /// (`dante-input`, `intercom-hub`), case aside.
    pub model: String,
    /// The pin file: `https://…` (or `http://` on loopback), lines
    /// `KEY=value`.
    pub url: String,
    /// The line to read: `OBS_RELEASE_DSTACK_VERSION`.
    pub key: String,
}

/// Each pinned model (lower case) and the dstack version its pin names, as
/// last read; a model whose file was never read is not in it.
pub type Pins = Arc<RwLock<BTreeMap<String, String>>>;

/// Whether the server may fetch `url`: `https://…`, or `http://` to a
/// loopback address (a test's), never plain http across a network.
fn url_allowed(url: &str) -> bool {
    let Ok(uri) = url.parse::<Uri>() else {
        return false;
    };
    let host = uri.host().unwrap_or("");
    match uri.scheme_str() {
        Some("https") => !host.is_empty(),
        Some("http") => {
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            host.eq_ignore_ascii_case("localhost")
                || bare
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }
        _ => false,
    }
}

/// Checks the config's entries.
pub fn check(entries: &[Entry]) -> Result<(), String> {
    let mut seen: Vec<String> = Vec::new();
    for e in entries {
        let model = e.model.trim().to_lowercase();
        if model.is_empty() || e.key.trim().is_empty() {
            return Err("[[dstack_pins]] needs a model and a key".into());
        }
        if !url_allowed(&e.url) {
            return Err(format!(
                "[[dstack_pins]] url {:?}: https, or http on loopback",
                e.url
            ));
        }
        if seen.contains(&model) {
            return Err(format!("[[dstack_pins]] names the model {model:?} twice"));
        }
        seen.push(model);
    }
    Ok(())
}

/// The pin of a device of `model`, when one is read.
pub fn pin_of(pins: &BTreeMap<String, String>, model: Option<&str>) -> Option<String> {
    pins.get(&model?.trim().to_lowercase()).cloned()
}

/// The version on the `key=` line of a pin file, without its `v`.
fn value_in(text: &str, key: &str) -> Result<String, String> {
    let mut found = text.lines().filter_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_owned())
    });
    let value = found.next().ok_or_else(|| format!("no line {key}="))?;
    if found.next().is_some() {
        return Err(format!("{key} stands there twice"));
    }
    let version = value.trim_start_matches('v');
    let numbers = version
        .split('.')
        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if !numbers {
        return Err(format!("{key}={value:?} is no version"));
    }
    Ok(version.to_owned())
}

/// One read of an entry's pin file.
async fn read(client: &Http<Full<Bytes>>, e: &Entry) -> Result<String, Miss> {
    let question = Request::get(&e.url)
        .header(
            header::USER_AGENT,
            format!("dcontroller/{}", crate::VERSION),
        )
        .body(Full::default())
        .map_err(|e| Miss::Unreachable(e.to_string()))?;
    let (status, body) = http::exchange(client, question, TIMEOUT)
        .await
        .map_err(Miss::Unreachable)?;
    let text = String::from_utf8_lossy(&body);
    match status {
        StatusCode::OK => value_in(&text, e.key.trim()).map_err(Miss::Gone),
        StatusCode::NOT_FOUND | StatusCode::GONE => Err(Miss::Gone(format!("HTTP {status}"))),
        _ => {
            let start: String = text.chars().take(200).collect();
            Err(Miss::Unreachable(format!("HTTP {status}: {start}")))
        }
    }
}

/// Reads every entry's pin file every [`EVERY`] until `stop`; nothing
/// without entries.
pub fn start(entries: Vec<Entry>, pins: Pins, stop: Arc<AtomicBool>) {
    if entries.is_empty() {
        info!("dstack pins: none in the config, no device's version is judged");
        return;
    }
    tokio::spawn(async move {
        let client = match http::client() {
            Ok(c) => c,
            Err(error) => {
                warn!(%error, "dstack pins: no HTTPS client, no device's version is judged");
                return;
            }
        };
        let mut retry = RETRY;
        while !stop.load(Ordering::Relaxed) {
            let wait = if round(&client, &entries, &pins).await {
                retry = RETRY;
                EVERY
            } else {
                let now = retry;
                retry = (retry * 2).min(EVERY);
                now
            };
            sleep(wait, &stop).await;
        }
    });
}

/// Reads every entry once; whether all were read.
async fn round(client: &Http<Full<Bytes>>, entries: &[Entry], pins: &Pins) -> bool {
    let mut all = true;
    for e in entries {
        let model = e.model.trim().to_lowercase();
        match read(client, e).await {
            Ok(version) => {
                let was = pins
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(model.clone(), version.clone());
                if was.as_deref() != Some(version.as_str()) {
                    info!(%model, pin = %version, was = ?was, url = %e.url, "dstack pins: read");
                }
            }
            Err(Miss::Unreachable(error)) => {
                all = false;
                let kept = pin_of(
                    &pins.read().unwrap_or_else(|e| e.into_inner()),
                    Some(&model),
                );
                warn!(%model, key = %e.key, url = %e.url, %error, ?kept, "dstack pins: not reached, the last one stays");
            }
            Err(Miss::Gone(error)) => {
                all = false;
                let was = pins
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&model);
                warn!(%model, key = %e.key, url = %e.url, %error, ?was, "dstack pins: no such pin there, the model is not judged");
            }
        }
    }
    all
}

/// Sleeps `d`, waking every second to see `stop`.
pub(crate) async fn sleep(d: Duration, stop: &AtomicBool) {
    let mut left = d;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let step = left.min(Duration::from_secs(1));
        tokio::time::sleep(step).await;
        left -= step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str =
        "# the OBS build\nOBS_RELEASE_TAG=v0.4.87\nOBS_RELEASE_DSTACK_VERSION=v0.6.298\n";

    fn entry(model: &str, url: &str) -> Entry {
        Entry {
            model: model.into(),
            url: url.into(),
            key: "OBS_RELEASE_DSTACK_VERSION".into(),
        }
    }

    #[test]
    fn a_pin_files_line_gives_its_version() {
        assert_eq!(
            value_in(PIN, "OBS_RELEASE_DSTACK_VERSION"),
            Ok("0.6.298".into())
        );
        // No such line, the key twice, a value that is no version.
        assert!(value_in(PIN, "INTERCOM_RELEASE_DSTACK_VERSION").is_err());
        assert!(value_in("A=v1.2\nA=v1.3\n", "A").is_err());
        for bad in ["A=latest", "A=", "A=v1..2"] {
            assert!(value_in(bad, "A").is_err(), "{bad}");
        }
    }

    #[test]
    fn the_config_names_each_model_once_at_an_https_file() {
        let https = "https://example.org/obs.pin";
        assert_eq!(check(&[]), Ok(()));
        assert_eq!(check(&[entry("dante-input", https)]), Ok(()));
        assert!(check(&[entry("dante-input", "http://example.org/obs.pin")]).is_err());
        assert!(check(&[entry(" ", https)]).is_err());
        assert!(check(&[entry("dante-input", https), entry("Dante-Input", https)]).is_err());
    }

    #[test]
    fn a_pin_file_is_read_over_https_or_from_this_box() {
        for url in [
            "https://raw.example.org/obs.pin",
            "http://127.0.0.1:1/x",
            "http://[::1]:1/x",
            "http://localhost/x",
        ] {
            assert!(url_allowed(url), "{url}");
        }
        for url in [
            "http://10.0.0.1/x",
            "http://example.org/x",
            "https://",
            "not a url",
            "ftp://x",
        ] {
            assert!(!url_allowed(url), "{url}");
        }
    }

    #[test]
    fn only_a_device_of_a_pinned_model_has_a_pin() {
        let pins = BTreeMap::from([("dante-input".to_owned(), "0.6.298".to_owned())]);
        assert_eq!(
            pin_of(&pins, Some("Dante-Input")).as_deref(),
            Some("0.6.298")
        );
        assert_eq!(pin_of(&pins, Some("dasio")), None);
        assert_eq!(pin_of(&pins, None), None);
    }

    #[tokio::test]
    async fn a_failed_read_keeps_the_last_pin_a_moved_one_is_taken_and_one_gone_is_dropped() {
        use axum::routing::get;
        let served = Arc::new(RwLock::new(Ok(PIN.to_owned())));
        let body = Arc::clone(&served);
        let app = axum::Router::new().route(
            "/obs.pin",
            get(move || {
                let body = body.read().unwrap().clone();
                async move { body }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/obs.pin", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = http::client().unwrap();
        let entries = [entry("dante-input", &url)];
        let pins = Pins::default();
        let pin = |p: &Pins| pin_of(&p.read().unwrap(), Some("dante-input"));
        assert!(round(&client, &entries, &pins).await);
        assert_eq!(pin(&pins).as_deref(), Some("0.6.298"));
        *served.write().unwrap() = Err(StatusCode::BAD_GATEWAY);
        assert!(!round(&client, &entries, &pins).await);
        assert_eq!(pin(&pins).as_deref(), Some("0.6.298"));
        *served.write().unwrap() = Ok(PIN.replace("0.6.298", "0.6.305"));
        assert!(round(&client, &entries, &pins).await);
        assert_eq!(pin(&pins).as_deref(), Some("0.6.305"));
        // The file answers and names no such pin any more (its key renamed,
        // the file moved): the old value would judge a moved rig wrongly.
        for gone in [
            Ok(PIN.replace("OBS_RELEASE_DSTACK_VERSION", "OBS_DSTACK")),
            Err(StatusCode::NOT_FOUND),
        ] {
            *served.write().unwrap() = Ok(PIN.to_owned());
            assert!(round(&client, &entries, &pins).await);
            *served.write().unwrap() = gone;
            assert!(!round(&client, &entries, &pins).await);
            assert_eq!(pin(&pins), None);
        }
    }
}
