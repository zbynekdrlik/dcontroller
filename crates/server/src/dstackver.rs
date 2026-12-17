//! Which dstack each Dante device runs, against the latest dstack release
//! (#277, dstack#616: seven versions on one rig and nothing showed it).
//! A device's version is its ARC record's `dstack_vers`; the latest is
//! dstack's GitHub `releases/latest`, read every [`EVERY`] and kept, with
//! the dstack this dcontroller is built with as its floor: with GitHub out
//! of reach the box still judges by its own pin, never by nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use dcontroller_api::DstackLatest;
use tracing::{info, warn};

use crate::tls::http_client::HttpClient;

/// How often the latest release is read.
pub const EVERY: Duration = Duration::from_secs(6 * 3600);
/// After a failed read, the next try.
const RETRY: Duration = Duration::from_secs(15 * 60);
/// dstack's latest release.
const URL: &str = "https://api.github.com/repos/zbynekdrlik/dstack/releases/latest";

/// The latest release's version as last read; `None` before a good read.
pub type Latest = Arc<RwLock<Option<String>>>;

/// The dstack version this dcontroller is built with: the `tag` of its
/// `dstack` dependency, without the `v`.
pub fn pinned() -> String {
    pin_in(include_str!("../Cargo.toml")).unwrap_or_default()
}

/// The `dstack` dependency's tag in a `Cargo.toml`'s text.
fn pin_in(toml: &str) -> Option<String> {
    let line = toml
        .lines()
        .find(|l| l.trim_start().starts_with("dstack = "))?;
    let tag = line.split("tag = \"").nth(1)?.split('"').next()?;
    Some(tag.trim_start_matches('v').to_owned())
}

/// A version's numbers (`0.6.298` → `[0, 6, 298]`); `None` for anything
/// else.
pub fn numbers(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().trim_start_matches('v');
    let parts: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// The version every device is judged by: the newer of the release read
/// (`release`) and this build's pin.
pub fn judge(release: Option<&str>) -> DstackLatest {
    let pin = pinned();
    match release.filter(|r| numbers(r).is_some()) {
        Some(r) if numbers(r) >= numbers(&pin) => DstackLatest {
            version: r.trim_start_matches('v').to_owned(),
            from: "release".to_owned(),
        },
        _ => DstackLatest {
            version: pin,
            from: "pin".to_owned(),
        },
    }
}

/// Reads the latest release every [`EVERY`] (after a failure every
/// [`RETRY`]) until `stop`.
pub fn start(latest: Latest, stop: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let client = match HttpClient::new() {
            Ok(c) => c,
            Err(e) => {
                warn!(error = %format!("{e:#}"), "dstack release: no HTTPS client, judging by this build's dstack only");
                return;
            }
        };
        while !stop.load(Ordering::Relaxed) {
            let wait = match read(&client).await {
                Ok(version) => {
                    let was = latest
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .replace(version.clone());
                    if was.as_deref() != Some(version.as_str()) {
                        info!(latest = %version, pinned = %pinned(), "dstack release: latest read");
                    }
                    EVERY
                }
                Err(e) => {
                    warn!(error = %e, pinned = %pinned(), "dstack release: the latest did not read, judging by the last read or this build's dstack");
                    RETRY
                }
            };
            sleep(wait, &stop).await;
        }
    });
}

/// One read of the latest release's tag.
async fn read(client: &HttpClient) -> Result<String, String> {
    let reply = client.get(URL).await.map_err(|e| format!("{e:#}"))?;
    if reply.status != 200 {
        return Err(format!("{URL}: HTTP {}: {}", reply.status, reply.snippet()));
    }
    tag_of(&reply.body)
}

/// The version in a `releases/latest` answer.
fn tag_of(body: &[u8]) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
    let tag = v
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or("no tag_name")?;
    numbers(tag)
        .map(|_| tag.trim_start_matches('v').to_owned())
        .ok_or_else(|| format!("tag_name {tag:?} is no version"))
}

/// Sleeps `d`, waking every second to see `stop`.
async fn sleep(d: Duration, stop: &AtomicBool) {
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

    #[test]
    fn the_pin_is_the_dstack_dependencys_tag() {
        assert_eq!(
            pin_in("[dependencies]\ndstack = { git = \"https://x\", tag = \"v0.6.298\" }\n"),
            Some("0.6.298".to_owned())
        );
        // dstack-far is not the dstack line.
        assert_eq!(
            pin_in("dstack-far = { git = \"x\", tag = \"v1.0.0\" }\n"),
            None
        );
        // This build's own pin reads as a version.
        assert!(numbers(&pinned()).is_some(), "{}", pinned());
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(numbers("0.6.280") < numbers("0.6.298"));
        assert!(numbers("0.6.298") < numbers("0.6.1000"));
        assert!(numbers("v0.7.0") > numbers("0.6.299"));
        assert_eq!(numbers("new"), None);
        assert_eq!(numbers(""), None);
    }

    #[test]
    fn the_latest_is_the_newer_of_the_release_and_the_pin() {
        let pin = pinned();
        assert_eq!(
            judge(None),
            DstackLatest {
                version: pin.clone(),
                from: "pin".into()
            }
        );
        assert_eq!(judge(Some("0.0.1")).from, "pin");
        assert_eq!(judge(Some("garbage")).from, "pin");
        assert_eq!(
            judge(Some("v99.0.0")),
            DstackLatest {
                version: "99.0.0".into(),
                from: "release".into()
            }
        );
    }

    #[test]
    fn a_release_answer_gives_its_tag() {
        assert_eq!(
            tag_of(br#"{"tag_name":"v0.6.299","name":"x"}"#),
            Ok("0.6.299".into())
        );
        assert!(tag_of(br#"{"name":"x"}"#).is_err());
        assert!(tag_of(br#"{"tag_name":"latest"}"#).is_err());
        assert!(tag_of(b"<html>").is_err());
    }
}
