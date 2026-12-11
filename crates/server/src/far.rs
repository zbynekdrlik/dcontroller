//! The far senders' bridges (#190). A far sender (a PC on Wi-Fi with no
//! Dante leg, dsend `--bridge`) sends its audio over routed IP to a bridge
//! on this box; the bridge plays it into a Dante TX device of its own
//! (dstack's `dstack-far`, dstack #543).
//!
//! - **A process per bridge** (`dcontroller far-bridge <config> <sender>`,
//!   [`run`]), started by systemd's `dcontroller-far@<sender>.service`, so
//!   a deploy that restarts the server never cuts the audio.
//! - **Its status**: the process writes `<far_dir>/<sender>.json` every
//!   second ([`StatusFile`]); the server samples the files ([`start`]) and
//!   judges each bridge from its newest file and the last minute's counts
//!   ([`judge`]).
//! - **Control**: `POST /api/far` runs the config's `far_control` command
//!   (`systemctl <action> dcontroller-far@<sender>.service`), a confirmed,
//!   logged change ([`act`]).
//! - **Its name** (#217): the bridge owns its Dante name. It renames
//!   itself when its sender asks (dtray's Rename…, dstack v0.6.268) and
//!   keeps the name in its state file, as a Dante Controller rename. The
//!   process always starts it under the config's name `<sender>-bridge`
//!   with that state file, so the kept name wins (dstack's rule: the
//!   state's name under the same config name). The status file carries the
//!   name the device has now; with none, [`kept_name`] reads the state.
//!   The receivers a rename leaves on the old name are re-routed only on a
//!   user's confirmation ([`host`], `crate::reroute`).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use dcontroller_api as api;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

pub mod host;
pub mod run;

/// A file older than this is a bridge that does not run.
pub const STALE_MS: u64 = 5_000;
/// How often the server samples the status files.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(2);
/// The window of the last minute's counts.
pub const MINUTE_MS: u64 = 60_000;
/// The longest sender name: the device `<sender>-bridge` is at most 31
/// characters (Dante's limit).
pub const SENDER_LEN: usize = 31 - "-bridge".len();

/// One far sender's bridge in the box's config (site facts).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BridgeConfig {
    /// The far sender's name; the bridge's Dante device starts as
    /// `<sender>-bridge` (its config name) and keeps a rename (#217).
    pub sender: String,
    /// The far sender's address: only its datagrams are taken.
    pub sender_ip: IpAddr,
    /// The stream's listener, `ip:port`, on a routed address (LAN or
    /// tailscale), never on the Dante leg.
    pub stream: SocketAddr,
    /// The Dante device's control ports `[arc, cmc, flows]`, when another
    /// device on the leg's address holds Dante's defaults.
    #[serde(default)]
    pub ports: Option<[u16; 3]>,
    /// The device's process id (each device on an address needs its own).
    #[serde(default)]
    pub process_id: Option<u16>,
    /// TEST ONLY: `system` runs the device on this machine's clock (the
    /// E2E namespace has no PTP). Unset: the Dante clock (dsync).
    #[serde(default)]
    pub clock: Option<String>,
    /// The Dante device's rate, Hz (96 kHz when unset: dstack's
    /// `bridge::DANTE_RATE` since v0.6.257): a receiver subscribes only to a
    /// device at its own rate, so a bridge feeding a 48 kHz receiver sets
    /// 48000.
    #[serde(default)]
    pub dante_rate: Option<u32>,
}

impl BridgeConfig {
    /// The bridge's Dante device's config name: the name it is started
    /// under (and has until renamed, [`kept_name`]).
    pub fn device(&self) -> String {
        format!("{}-bridge", self.sender)
    }
}

/// The bridge's state file in `dir` (its Dante settings, dstack's format).
pub fn state_path(dir: &Path, b: &BridgeConfig) -> PathBuf {
    dir.join(format!("{}.state.toml", b.device()))
}

/// The name the bridge's device starts with (#217): its state file's name
/// when the state was made under its config name (or records none), as
/// dstack's `DeviceState::follow_config_name` decides; else, and with no
/// state file, the config's. Read only.
pub fn kept_name(dir: &Path, b: &BridgeConfig) -> String {
    let config = b.device();
    let path = state_path(dir, b);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return config;
    };
    match toml::from_str::<dstack::device::DeviceState>(&text) {
        Ok(s)
            if (s.config_name.is_empty() || s.config_name == config)
                && dstack::device::valid_device_name(&s.name) =>
        {
            s.name
        }
        Ok(_) => config,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "far bridge: state file does not parse");
            config
        }
    }
}

/// The bridge's device name now: its status file's (written every second
/// while it runs), else the name it keeps.
pub fn name_now(dir: &Path, b: &BridgeConfig) -> String {
    read_status(dir, &b.sender)
        .map(|f| f.device)
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| kept_name(dir, b))
}

/// The rates a bridge's Dante device can run at, Hz.
pub const DANTE_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

/// The default `far_dir`.
pub fn default_dir() -> PathBuf {
    PathBuf::from("/var/lib/dcontroller/far")
}

/// The default `far_control`: systemd's template unit.
pub fn default_control() -> Vec<String> {
    ["systemctl", "{action}", "dcontroller-far@{sender}.service"]
        .map(str::to_owned)
        .to_vec()
}

/// What is wrong with the far bridges' config, if anything.
pub fn check(bridges: &[BridgeConfig], control: &[String]) -> Result<(), String> {
    if control.is_empty() {
        return Err("far_control is empty".to_owned());
    }
    for (i, b) in bridges.iter().enumerate() {
        let s = &b.sender;
        if s.is_empty()
            || s.len() > SENDER_LEN
            || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || s.starts_with('-')
        {
            return Err(format!(
                "far bridge sender {s:?}: 1 to {SENDER_LEN} of A-Z a-z 0-9 and '-'"
            ));
        }
        if bridges[..i]
            .iter()
            .any(|o| o.sender.eq_ignore_ascii_case(s))
        {
            return Err(format!("far bridge sender {s:?} is listed twice"));
        }
        if b.stream.port() == 0 {
            return Err(format!(
                "far bridge {s}: the stream needs a fixed port (the sender is told it)"
            ));
        }
        if b.clock.as_deref().is_some_and(|c| c != "system") {
            return Err(format!("far bridge {s}: clock is \"system\" or unset"));
        }
        if b.dante_rate.is_some_and(|r| !DANTE_RATES.contains(&r)) {
            return Err(format!(
                "far bridge {s}: dante_rate is one of {DANTE_RATES:?} or unset"
            ));
        }
    }
    Ok(())
}

/// Whether `ip` lies on the Dante leg (`leg`/`mask`): the stream must not.
pub fn on_leg(ip: IpAddr, leg: Ipv4Addr, mask: Ipv4Addr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let m = u32::from(mask);
            u32::from(v4) & m == u32::from(leg) & m
        }
        IpAddr::V6(_) => false,
    }
}

/// The status file a bridge process writes every second.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusFile {
    pub sender: String,
    pub device: String,
    pub stream: String,
    pub sender_ip: String,
    /// When it was written, unix ms.
    pub at_ms: u64,
    /// Why the bridge ended by itself, when it did.
    pub ended: Option<String>,
    /// dstack-far's `BridgeStatus::json()`.
    pub status: BridgeJson,
}

/// The part of dstack-far's status JSON dcontroller reads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BridgeJson {
    #[serde(default)]
    pub far: FarJson,
    #[serde(default)]
    pub underruns: u64,
}

/// The far buffer's part of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FarJson {
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    pub buffer_ms: f64,
    #[serde(default)]
    pub fill_ms: f64,
    #[serde(default)]
    pub ppm: f64,
    #[serde(default)]
    pub received: u64,
    #[serde(default)]
    pub lost: u64,
    #[serde(default)]
    pub recovered: u64,
    #[serde(default)]
    pub too_late: u64,
    #[serde(default)]
    pub concealed: u64,
    /// Since dstack-far v0.6.286 (#249); none before.
    #[serde(default)]
    pub holds: u64,
}

impl StatusFile {
    /// Its counts.
    pub fn counts(&self) -> api::FarCounts {
        let f = &self.status.far;
        api::FarCounts {
            received: f.received,
            lost: f.lost,
            recovered: f.recovered,
            too_late: f.too_late,
            concealed: f.concealed,
            underruns: self.status.underruns,
            holds: f.holds,
        }
    }
}

/// The status file of `sender` in `dir`.
pub fn status_path(dir: &Path, sender: &str) -> PathBuf {
    dir.join(format!("{sender}.json"))
}

/// Reads `sender`'s status file; `None` when there is none or it does not
/// parse (logged).
pub fn read_status(dir: &Path, sender: &str) -> Option<StatusFile> {
    let path = status_path(dir, sender);
    let text = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str(&text) {
        Ok(s) => Some(s),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "far bridge: status file does not parse");
            None
        }
    }
}

/// `b` less `a`, each count (a restart's smaller count gives `b`'s own).
pub fn since(a: api::FarCounts, b: api::FarCounts) -> api::FarCounts {
    let d = |x: u64, y: u64| if y >= x { y - x } else { y };
    api::FarCounts {
        received: d(a.received, b.received),
        lost: d(a.lost, b.lost),
        recovered: d(a.recovered, b.recovered),
        too_late: d(a.too_late, b.too_late),
        concealed: d(a.concealed, b.concealed),
        underruns: d(a.underruns, b.underruns),
        holds: d(a.holds, b.holds),
    }
}

/// A bridge's state and note from its newest file `file` at `now_ms` and
/// its last minute's counts: not running or ended is `bad`; no stream is
/// `idle`; a stream with any packet too late or concealed, a hold (the
/// buffer waited: a gap), a dry player, or its buffer under half full is
/// `warn` (the audio is about to drop out or did).
pub fn judge(
    file: Option<&StatusFile>,
    now_ms: u64,
    minute: api::FarCounts,
) -> (&'static str, String) {
    let Some(f) = file.filter(|f| now_ms.saturating_sub(f.at_ms) <= STALE_MS) else {
        return ("bad", "not running".to_owned());
    };
    if let Some(e) = &f.ended {
        return ("bad", format!("ended: {e}"));
    }
    let far = &f.status.far;
    if !far.playing {
        return ("idle", "no stream".to_owned());
    }
    let mut wrong = Vec::new();
    if minute.too_late > 0 {
        wrong.push(format!("{} too late", minute.too_late));
    }
    if minute.concealed > 0 {
        wrong.push(format!("{} concealed", minute.concealed));
    }
    if minute.holds > 0 {
        wrong.push(format!("{} held", minute.holds));
    }
    if minute.underruns > 0 {
        wrong.push(format!("{} underruns", minute.underruns));
    }
    if far.buffer_ms > 0.0 && far.fill_ms < far.buffer_ms / 2.0 {
        wrong.push(format!(
            "buffer {:.0} of {:.0} ms",
            far.fill_ms, far.buffer_ms
        ));
    }
    if wrong.is_empty() {
        ("ok", String::new())
    } else {
        ("warn", wrong.join(", "))
    }
}

/// The samples the server keeps per sender: (unix ms, counts), the last
/// minute and a little more.
#[derive(Debug, Default)]
pub struct Watch {
    samples: Mutex<HashMap<String, VecDeque<(u64, api::FarCounts)>>>,
}

impl Watch {
    /// Adds `sender`'s file `file` (one sample per write time).
    pub fn sample(&self, sender: &str, file: &StatusFile) {
        let mut all = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        let q = all.entry(sender.to_owned()).or_default();
        if q.back().is_some_and(|(t, _)| *t >= file.at_ms) {
            return;
        }
        q.push_back((file.at_ms, file.counts()));
        while q
            .front()
            .is_some_and(|(t, _)| file.at_ms.saturating_sub(*t) > MINUTE_MS + 10_000)
        {
            q.pop_front();
        }
    }

    /// `sender`'s counts over the last minute up to `file`: from the oldest
    /// sample within the minute, else nothing.
    pub fn minute(&self, sender: &str, file: &StatusFile) -> api::FarCounts {
        let all = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        let from = all.get(sender).and_then(|q| {
            q.iter()
                .find(|(t, _)| file.at_ms.saturating_sub(*t) <= MINUTE_MS)
                .map(|(_, c)| *c)
        });
        from.map_or_else(api::FarCounts::default, |c| since(c, file.counts()))
    }

    /// The report of every configured bridge at `now_ms`.
    pub fn report(&self, bridges: &[BridgeConfig], dir: &Path, now_ms: u64) -> api::Far {
        api::Far {
            bridges: bridges
                .iter()
                .map(|b| {
                    let file = read_status(dir, &b.sender);
                    if let Some(f) = &file {
                        self.sample(&b.sender, f);
                    }
                    self.one(b, dir, file.as_ref(), now_ms)
                })
                .collect(),
        }
    }

    fn one(
        &self,
        b: &BridgeConfig,
        dir: &Path,
        file: Option<&StatusFile>,
        now_ms: u64,
    ) -> api::FarBridge {
        let minute = file.map(|f| self.minute(&b.sender, f)).unwrap_or_default();
        let (state, note) = judge(file, now_ms, minute);
        let running = !matches!((state, note.as_str()), ("bad", "not running"));
        let far = file.map(|f| f.status.far.clone()).unwrap_or_default();
        api::FarBridge {
            sender: b.sender.clone(),
            // The device's real name (#217): a rename is kept.
            device: file
                .map(|f| f.device.clone())
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| kept_name(dir, b)),
            sender_ip: b.sender_ip.to_string(),
            stream: b.stream.to_string(),
            running,
            ended: file.and_then(|f| f.ended.clone()),
            playing: running && far.playing,
            buffer_ms: far.buffer_ms,
            fill_ms: far.fill_ms,
            ppm: far.ppm,
            minute,
            total: file.map(StatusFile::counts).unwrap_or_default(),
            state: state.to_owned(),
            note,
        }
    }
}

/// Samples every configured bridge's file every [`SAMPLE_EVERY`] in a
/// thread of its own, so the last minute's counts are there when a page
/// asks. Nothing configured: no thread.
pub fn start(bridges: Vec<BridgeConfig>, dir: PathBuf, watch: Arc<Watch>, stop: Arc<AtomicBool>) {
    if bridges.is_empty() {
        return;
    }
    info!(count = bridges.len(), dir = %dir.display(), "far bridges: watching their status files");
    let spawned = std::thread::Builder::new()
        .name("far-watch".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                for b in &bridges {
                    if let Some(f) = read_status(&dir, &b.sender) {
                        watch.sample(&b.sender, &f);
                    }
                }
                std::thread::sleep(SAMPLE_EVERY);
            }
        });
    if let Err(e) = spawned {
        warn!(error = %e, "far bridges: the watch thread did not start");
    }
}

/// The control command for `action` on `sender`: `control` with `{action}`
/// and `{sender}` replaced.
pub fn command(control: &[String], action: &str, sender: &str) -> Vec<String> {
    control
        .iter()
        .map(|a| a.replace("{action}", action).replace("{sender}", sender))
        .collect()
}

/// Why `req` may not run, if it may not: an unknown sender or action, or a
/// start of a bridge whose name (the one it starts with, in `dir`: a
/// rename is kept, #217) another device on the network already has (at an
/// address other than ours, `leg`; #169).
pub fn refusal(
    bridges: &[BridgeConfig],
    dir: &Path,
    req: &api::FarAction,
    listed: &[api::Device],
    leg: Option<Ipv4Addr>,
) -> Option<String> {
    let Some(b) = bridges.iter().find(|b| b.sender == req.sender) else {
        return Some(format!("{} is not a configured far sender", req.sender));
    };
    if !["start", "stop", "restart"].contains(&req.action.as_str()) {
        return Some(format!("{} is not start, stop or restart", req.action));
    }
    if req.action == "stop" {
        return None;
    }
    let name = kept_name(dir, b);
    let ours = leg.map(|ip| ip.to_string());
    let host = |a: &str| a.rsplit_once(':').map_or(a, |(h, _)| h).to_owned();
    listed
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(&name) && Some(host(&d.address)) != ours)
        .map(|d| {
            format!(
                "{name} is already the name of a device at {}",
                host(&d.address)
            )
        })
}

/// Runs `req` (checked by [`refusal`]) with `control`; the answer and the
/// change entry for the log.
pub fn act(
    control: &[String],
    req: &api::FarAction,
    device: &str,
    who: &str,
) -> (api::FarReply, api::ChangeEntry) {
    let argv = command(control, &req.action, &req.sender);
    info!(sender = %req.sender, action = %req.action, command = ?argv, "far bridge: control");
    let out = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .output();
    let (ok, message) = match out {
        Ok(o) if o.status.success() => (true, format!("{}: {}", device, done_word(&req.action))),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
            (
                false,
                format!(
                    "{} not {}: {}",
                    device,
                    done_word(&req.action),
                    if err.is_empty() {
                        o.status.to_string()
                    } else {
                        err
                    }
                ),
            )
        }
        Err(e) => (
            false,
            format!(
                "{} not {}: {}: {e}",
                device,
                done_word(&req.action),
                argv[0]
            ),
        ),
    };
    if ok {
        info!(device, action = %req.action, "far bridge: control done");
    } else {
        warn!(device, action = %req.action, %message, "far bridge: control failed");
    }
    let entry = api::ChangeEntry {
        at: u64::try_from(crate::history::unix_now()).unwrap_or(0),
        user: who.to_owned(),
        kind: "far-bridge".to_owned(),
        what: req.action.clone(),
        rx_device: device.to_owned(),
        ok,
        message: message.clone(),
        ..api::ChangeEntry::default()
    };
    (api::FarReply { ok, message }, entry)
}

fn done_word(action: &str) -> &'static str {
    match action {
        "start" => "started",
        "stop" => "stopped",
        _ => "restarted",
    }
}

#[cfg(test)]
mod tests;
