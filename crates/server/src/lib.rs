//! mcontrol server: serves the built PWA and a small JSON API.

pub mod address;
pub mod addresses;
pub mod alarms;
pub mod asked;
pub mod bridge;
pub mod carriage;
pub mod carry;
pub mod change;
pub mod clocks;
pub mod dante;
pub mod dstackver;
pub mod dsync;
pub mod events;
pub mod far;
pub mod flows;
pub mod history;
pub mod infopoll;
pub mod known;
pub mod latency;
pub mod lipsync;
pub mod locks;
pub mod losses;
pub mod machine;
pub mod mapshow;
pub mod maychange;
pub mod mdns;
pub mod meters;
pub mod netcfg;
pub mod noanswer;
pub mod othernet;
pub mod readiness;
pub mod reroute;
pub mod resend;
pub mod rigtest;
pub mod samename;
pub mod scenes;
pub mod services;
pub mod sni;
pub mod switches;
pub mod tiers;
pub mod tls;
pub mod unwell;
pub mod video;
pub mod who;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::{HeaderValue, header};
use axum::routing::{any, get, post};
use serde::{Deserialize, Serialize};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use scenes::http::{
    scene_apply, scene_delete, scene_draft, scene_last, scene_list, scene_preview, scene_rename,
    scene_save, scene_services,
};

/// This build's version, the same string the dashboard shows.
pub const VERSION: &str = env!("DC_VERSION");

/// Server settings, from `~/.config/mcontrol/config.toml` (private, never in the repo).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Address the HTTP server binds.
    #[serde(default = "default_bind")]
    pub bind: SocketAddr,
    /// Directory holding the built PWA (trunk's `dist`).
    pub web_dir: PathBuf,
    /// Network interface on the Dante network: discovery and channel reads
    /// run from its IPv4 address. Unset = no Dante discovery.
    #[serde(default)]
    pub dante_interface: Option<String>,
    /// Allow a non-loopback `bind`. The server has no login of its own: it
    /// must sit behind Cloudflare Access (cloudflared on the same box reaches
    /// it on loopback), so a public bind is refused unless set explicitly.
    #[serde(default)]
    pub allow_remote: bool,
    /// The changes log: every subscription change, one JSON line each.
    #[serde(default = "default_changes_log")]
    pub changes_log: PathBuf,
    /// The latency history (SQLite), recorded for every receiver.
    #[serde(default = "default_history_db")]
    pub history_db: PathBuf,
    /// The PCs' dsync clock services to watch, `host` or `host:port`
    /// (dsync's 8898), asked over the LAN (dcontroller #124). Site facts:
    /// they live in the box's config, not in the repo.
    #[serde(default)]
    pub dsync_nodes: Vec<String>,
    /// camera-box's video node list (`…/video-nodes.json`, dcontroller #124
    /// phase 1). A site fact: it lives in the box's config. Unset = no
    /// video network read.
    #[serde(default)]
    pub video_nodes_url: Option<String>,
    /// Other networks the box hears Dante devices on (#188): interfaces
    /// (the untagged LAN), listened on with mDNS queries only, never used
    /// for control. A device remembered but now heard there shows as "seen
    /// on another network". A site fact: in the box's config.
    #[serde(default)]
    pub other_networks: Vec<String>,
    /// The far senders' bridges this box hosts (#190), one process each
    /// (`mcontrol-far@<sender>.service`). Site facts: in the box's config.
    #[serde(default)]
    pub far_bridges: Vec<far::BridgeConfig>,
    /// Where each bridge writes its status and keeps its Dante settings.
    #[serde(default = "far::default_dir")]
    pub far_dir: PathBuf,
    /// The command that starts, stops or restarts a bridge, `{action}` and
    /// `{sender}` replaced (default: systemctl on the template unit).
    #[serde(default = "far::default_control")]
    pub far_control: Vec<String>,
    /// The rig services under the common contract (#197), `[[services]]
    /// address = "host[:port]"`. Site facts: in the box's config.
    #[serde(default)]
    pub services: Vec<services::Entry>,
    /// The switch ports (#215): `[switches] community = "..."` (a site
    /// fact) turns on reading every MikroTik MNDP finds on the LAN.
    #[serde(default)]
    pub switches: Option<switches::Config>,
    /// The web UI's own TLS on the rig LAN (#247): `[tls]` names the
    /// listen addresses (site facts) and the certificate's name; the plain
    /// `bind` stays. Without it nothing listens with TLS.
    #[serde(default)]
    pub tls: Option<tls::Config>,
    /// The box's SNI proxy on :443 (#247): `[sni]` names its listen
    /// addresses and the app of each TLS name (site facts); `install.sh`
    /// writes HAProxy's config from it (`--sni-config`). Without it
    /// nothing of the proxy is installed or touched.
    #[serde(default)]
    pub sni: Option<sni::Config>,
    /// The rig's pin files that name a dstack version (#277),
    /// `[[dstack_pins]] model, url, key`: a device of that model running
    /// another version is said on the Map. Site facts: in the box's config.
    #[serde(default)]
    pub dstack_pins: Vec<dstackver::Entry>,
    /// The published addresses of the rig's web pages (#345), `[[pages]] on,
    /// url`, on a rig service, a machine or a Dante device; `local` lists
    /// the page's addresses on the rig's own network where `on` is no rig
    /// service (a service is asked for them). Site facts.
    #[serde(default)]
    pub pages: Vec<mcontrol_api::Page>,
    /// The cameras whose tally light may run on WiFi (#292, owner
    /// 18.12.2026: "niektore tally budu cez wifi cam1 cam3 a cam4"),
    /// `tally_wifi = ["cam1", ...]`: a WiFi light is no warning for them.
    /// Site facts: in the box's config.
    #[serde(default)]
    pub tally_wifi: Vec<String>,
    /// The Dante senders whose late packets are accepted (#351, first a
    /// fallback on a PC whose own work must not wait for it),
    /// `late_accepted = ["<device>", ...]`: their lines get no colour for
    /// them. Site facts: in the box's config.
    #[serde(default)]
    pub late_accepted: Vec<String>,
    /// The venue's event set (#294): every machine and screen an event
    /// needs, `[[event]] name` with one read (`service`, `device`, `video`,
    /// `video_line`, `screen` or `link`), judged by `GET /api/readiness`. Site facts: in
    /// the box's config.
    #[serde(default)]
    pub event: Vec<readiness::Entry>,
    /// The on-demand rig test (#259 step 3): `[rig_test] url, venue,
    /// token_file` names dev1's rig server, this box's venue and the
    /// bearer token's file; the page starts the venue's test through it
    /// and reads its reports. Site facts: in the box's config. Without it
    /// the page says there is no rig test here.
    #[serde(default)]
    pub rig_test: Option<rigtest::Config>,
    /// The venue's alarms (#259 step 5): `[alarms] production = { service,
    /// pointer, equals }` names the one read that says a production runs;
    /// during one the box judges by itself what it reads and keeps each
    /// alarm. A site fact: in the box's config. Without it nothing is
    /// judged.
    #[serde(default)]
    pub alarms: Option<alarms::Config>,
    /// Who measures whether the broadcast's sound fits its picture (#457):
    /// `[lipsync] service, venue`. Site facts: in the box's config. Without
    /// it the Map says nothing of it.
    #[serde(default)]
    pub lipsync: Option<lipsync::Config>,
    /// What only one works in at a time (#406): `[[lock]] id, name,
    /// machine`, a set of the hall's sound computer. Site facts: in the
    /// box's config. Without one there is nothing to lock.
    #[serde(default)]
    pub lock: Vec<mcontrol_api::LockSpec>,
}

fn default_history_db() -> PathBuf {
    PathBuf::from("/var/lib/mcontrol/history.db")
}

fn default_changes_log() -> PathBuf {
    PathBuf::from("/var/lib/mcontrol/changes.jsonl")
}

fn default_bind() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8080))
}

impl Config {
    /// Parses a config file's text.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let cfg: Self = toml::from_str(text)?;
        far::check(&cfg.far_bridges, &cfg.far_control).map_err(anyhow::Error::msg)?;
        let service_ids = services::check(&cfg.services).map_err(anyhow::Error::msg)?;
        readiness::check(&cfg.event, &service_ids).map_err(anyhow::Error::msg)?;
        if let Some(e) = cfg.event.iter().find(|e| e.link.is_some())
            && cfg.switches.is_none()
        {
            anyhow::bail!(
                "event {:?}: a link is read from the switches, and there is no [switches]",
                e.name
            );
        }
        if let Some(a) = &cfg.alarms {
            a.production
                .check(&service_ids)
                .map_err(anyhow::Error::msg)?;
        }
        if let Some(l) = &cfg.lipsync {
            let on_air = (cfg.alarms.as_ref()).is_some_and(|a| a.production.on_air.is_some());
            lipsync::check(l, &service_ids, on_air).map_err(anyhow::Error::msg)?;
        }
        mcontrol_api::check_locks(&cfg.lock).map_err(anyhow::Error::msg)?;
        dstackver::check(&cfg.dstack_pins).map_err(anyhow::Error::msg)?;
        addresses::check(&cfg.pages).map_err(anyhow::Error::msg)?;
        if let Some(sw) = &cfg.switches {
            switches::check(sw, cfg.dante_interface.as_deref()).map_err(anyhow::Error::msg)?;
        }
        if let Some(t) = &cfg.tls {
            tls::check(t, cfg.bind).map_err(anyhow::Error::msg)?;
        }
        if let Some(r) = &cfg.rig_test {
            rigtest::check(r).map_err(anyhow::Error::msg)?;
        }
        if let Some(proxy) = &cfg.sni {
            let others = sni::Others::new(cfg.bind, cfg.tls.as_ref());
            sni::check(proxy, others).map_err(anyhow::Error::msg)?;
        }
        if !cfg.bind.ip().is_loopback() && !cfg.allow_remote {
            anyhow::bail!(
                "bind {} is not loopback; the server has no login of its own and must sit behind \
                 Cloudflare Access (set allow_remote = true only if something else guards it)",
                cfg.bind
            );
        }
        Ok(cfg)
    }

    /// Checks what parsing cannot: the web build is present.
    pub fn validate(&self) -> anyhow::Result<()> {
        if !self.web_dir.join("index.html").is_file() {
            anyhow::bail!(
                "web_dir {} has no index.html (build the web app first)",
                self.web_dir.display()
            );
        }
        Ok(())
    }

    /// Reads and parses the config file at `path`.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("read config {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| anyhow::anyhow!("parse config {}: {e}", path.display()))
    }
}

/// `GET /healthz` body.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Health {
    pub status: String,
    pub version: String,
    /// The certificate's state with `[tls]` (#247), absent without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<tls::Status>,
}

async fn version() -> &'static str {
    VERSION
}

async fn api_not_found() -> StatusCode {
    StatusCode::NOT_FOUND
}

/// What the API handlers share.
#[derive(Clone)]
pub struct Shared {
    pub dante: dante::Shared,
    pub changes: std::sync::Arc<change::Changes>,
    pub history: std::sync::Arc<history::Store>,
    pub meters: std::sync::Arc<meters::Watches>,
    pub mdns: std::sync::Arc<mdns::Watch>,
    /// Every dstack device's newest clock figures (#124).
    pub clocks: clocks::Latest,
    /// Every dstack device's newest loss figures (#340).
    pub losses: losses::Latest,
    /// Every configured dsync service node's newest status (#124).
    pub dsync: dsync::Latest,
    pub video: video::Latest,
    /// Dante patch scene switches, one at a time (#168).
    pub scenes: std::sync::Arc<scenes::Scenes>,
    /// Carried device renames, one at a time (#164).
    pub carry: std::sync::Arc<carry::Carry>,
    /// Re-routes of a renamed device's receivers, one at a time (#217).
    pub reroute: std::sync::Arc<reroute::Reroute>,
    /// Dante devices heard on the other networks (#188).
    pub elsewhere: othernet::Heard,
    /// The far senders' bridges (#190): their config, status files and
    /// samples.
    pub far: std::sync::Arc<FarSetup>,
    /// The rig services under the common contract (#197).
    pub services: std::sync::Arc<services::Services>,
    /// The switch reader's state (#215).
    pub switches: switches::Latest,
    /// Every answering dstack receiver's newest resend state (#219).
    pub resend: resend::Latest,
    /// Resend link switches, one at a time (#219).
    pub resend_switch: std::sync::Arc<resend::Switcher>,
    /// Devices' addressing sets and reboots, one at a time (#224).
    pub netcfg: std::sync::Arc<netcfg::NetCfg>,
    /// The certificate's state with `[tls]` (#247).
    pub tls: Option<std::sync::Arc<tls::State>>,
    /// The dstack the rig's pins name, per device model (#277).
    pub dstack_pins: dstackver::Pins,
    /// The rig's names and pages (#345).
    pub addresses: std::sync::Arc<addresses::Addresses>,
    /// The cameras whose tally light may run on WiFi (#292, config
    /// `tally_wifi`), given with the video report.
    pub tally_wifi: std::sync::Arc<Vec<String>>,
    /// The senders whose late packets are accepted (#351, config
    /// `late_accepted`), marked on their lines by `/api/links`.
    pub late_accepted: std::sync::Arc<Vec<String>>,
    /// The venue's event set and what the log last said of it (#294).
    pub readiness: std::sync::Arc<readiness::Event>,
    /// The rig test's forwarding to dev1's rig server (#259 step 3).
    pub rigtest: std::sync::Arc<rigtest::RigTest>,
    /// The venue's alarms as the box judges them (#259 step 5).
    pub alarms: std::sync::Arc<alarms::Alarms>,
    /// Whether the broadcast's sound fits its picture (#457).
    pub lipsync: std::sync::Arc<lipsync::Lipsync>,
    /// What only one works in at a time (#406, config `[[lock]]`).
    pub locks: std::sync::Arc<Vec<mcontrol_api::LockSpec>>,
}

/// `GET /api/services`: every configured rig service as last read (#197).
async fn services_now(State(s): State<Shared>) -> axum::Json<Vec<mcontrol_api::service::Service>> {
    axum::Json(s.services.snapshot(std::time::Instant::now()))
}

/// `GET /api/services/{id}/config`: the config with its ETag, the schema
/// and the picker lists, read from the service now (#197).
async fn service_form(
    State(s): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::Json<mcontrol_api::service::ServiceForm>, StatusCode> {
    tokio::task::spawn_blocking(move || s.services.form(&id))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "service form: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `PUT /api/services/{id}/config`: a confirmed save, sent with
/// `If-Match`, read back and logged (#197). A refusal is `ok: false`.
async fn service_save(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(req): axum::Json<mcontrol_api::service::ServiceSave>,
) -> Result<axum::Json<mcontrol_api::service::ServiceSaved>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.services.save(&id, &req, &who, &s.changes))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "service save: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `POST /api/services/{id}/tally`: a confirmed tally light number, sent
/// over the service's WebSocket, read back and logged (#246). A refusal is
/// `ok: false`.
async fn service_tally(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(req): axum::Json<mcontrol_api::service::TallySet>,
) -> Result<axum::Json<mcontrol_api::service::TallySetReply>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.services.set_tally(&id, &req, &who, &s.changes))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "service tally: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `POST /api/services/{id}/state`: a confirmed switch on or off, sent
/// with the entry's token, read back and logged (#260 step 3). A refusal
/// is `ok: false` in the service's own words.
async fn service_state(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(req): axum::Json<mcontrol_api::service::StateSet>,
) -> Result<axum::Json<mcontrol_api::service::StateReply>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.services.set_state(&id, &req, &who, &s.changes))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "service state: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// The far bridges' part of the config and their samples (#190).
#[derive(Debug, Default)]
pub struct FarSetup {
    pub bridges: Vec<far::BridgeConfig>,
    pub dir: PathBuf,
    pub control: Vec<String>,
    pub watch: std::sync::Arc<far::Watch>,
}

/// `GET /api/far`: every configured far sender's bridge (#190).
async fn far_report(State(s): State<Shared>) -> Result<axum::Json<mcontrol_api::Far>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        s.far
            .watch
            .report(&s.far.bridges, &s.far.dir, far::run::now_ms())
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// `POST /api/far`: start, stop or restart a far sender's bridge (#190), a
/// confirmed, logged change. A refusal is `ok: false`, logged too.
async fn far_action(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::FarAction>,
) -> Result<axum::Json<mcontrol_api::FarReply>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || {
        let snap = dante::snapshot(&s.dante);
        let leg = snap
            .interface
            .as_deref()
            .and_then(|i| dante::interface_ipv4(i).ok());
        let device = s
            .far
            .bridges
            .iter()
            .find(|b| b.sender == req.sender)
            .map_or_else(|| req.sender.clone(), |b| far::name_now(&s.far.dir, b));
        if let Some(why) = far::refusal(&s.far.bridges, &s.far.dir, &req, &snap.devices, leg) {
            tracing::warn!(sender = %req.sender, action = %req.action, %why, "far bridge: refused");
            s.changes.log_made(&mcontrol_api::ChangeEntry {
                at: u64::try_from(history::unix_now()).unwrap_or(0),
                user: who,
                kind: "far-bridge".to_owned(),
                what: req.action.clone(),
                rx_device: device,
                ok: false,
                message: format!("refused: {why}"),
                ..mcontrol_api::ChangeEntry::default()
            });
            return mcontrol_api::FarReply {
                ok: false,
                message: why,
            };
        }
        let (reply, entry) = far::act(&s.far.control, &req, &device, &who);
        s.changes.log_made(&entry);
        reply
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far action: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

async fn devices(State(s): State<Shared>) -> axum::Json<mcontrol_api::Devices> {
    let mut d = dante::snapshot(&s.dante);
    let listed = d.devices.clone();
    let shared = s.clone();
    (d.absent, d.renamed) = tokio::task::spawn_blocking(move || remembered(&shared, &listed))
        .await
        .unwrap_or_else(|e| {
            tracing::error!(error = %e, "known devices: task failed");
            (Vec::new(), Vec::new())
        });
    {
        let pins = s.dstack_pins.read().unwrap_or_else(|e| e.into_inner());
        for x in &mut d.devices {
            x.dstack_pin = dstackver::pin_of(&pins, x.model.as_deref());
        }
    }
    axum::Json(d)
}

/// What the box remembers beside the devices listed now (`listed`): what
/// was listed before and is not now (#122: its box stays on the Map), each
/// marked where it is heard on another network instead (#188); and what
/// was renamed outside mcontrol with receivers left on the old name
/// (#217: shown with a confirmed re-route, never moved by itself). One
/// read of the remembered devices for both. Blocking: the history DB.
fn remembered(
    s: &Shared,
    listed: &[mcontrol_api::Device],
) -> (Vec<mcontrol_api::Absent>, Vec<mcontrol_api::Renamed>) {
    let (mut absent, renamed) = known::absent_and_renamed(&s.history, listed, history::unix_now());
    othernet::mark(
        &mut absent,
        &s.elsewhere.read().unwrap_or_else(|e| e.into_inner()),
    );
    (absent, renamed)
}

/// The devices as `GET /api/devices` gives them: those listed now and
/// what the box remembers ([`remembered`]). Blocking: the history DB.
pub fn devices_now(s: &Shared) -> mcontrol_api::Devices {
    let mut d = dante::snapshot(&s.dante);
    let listed = d.devices.clone();
    (d.absent, d.renamed) = remembered(s, &listed);
    d
}

/// `POST /api/forget`: a device that is gone for good leaves the Map, and
/// its place with it; logged with the changes.
async fn forget(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::Forget>,
) -> Result<StatusCode, (StatusCode, String)> {
    let who = user(&headers);
    if req.device.is_empty() || req.device.chars().count() > 64 {
        return Err((StatusCode::BAD_REQUEST, "not a device name".to_owned()));
    }
    let listed = dante::snapshot(&s.dante)
        .devices
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(&req.device));
    if listed {
        return Err((
            StatusCode::CONFLICT,
            format!(
                "{} is on the network: only a device that is gone is forgotten",
                req.device
            ),
        ));
    }
    let name = req.device.clone();
    tokio::task::spawn_blocking(move || {
        let done = s.history.forget(&req.device);
        s.changes.log_made(&mcontrol_api::ChangeEntry {
            at: u64::try_from(history::unix_now()).unwrap_or(0),
            user: who,
            kind: "place".to_owned(),
            what: "forget".to_owned(),
            rx_device: req.device.clone(),
            ok: done.as_ref().is_ok_and(|n| *n),
            message: match &done {
                Ok(true) => "forgotten: off the Map until it is on the network again".to_owned(),
                Ok(false) => "not known: nothing to forget".to_owned(),
                Err(e) => format!("not forgotten: {e}"),
            },
            ..mcontrol_api::ChangeEntry::default()
        });
        done
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "forget: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
    .and_then(|known| {
        if known {
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err((StatusCode::NOT_FOUND, format!("{name} is not known")))
        }
    })
}

/// `POST /api/video/leave-out` (#182): a video node leaves the Map, or
/// comes back; logged with the changes. It stays read: only the Map leaves
/// it out.
async fn leave_out(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::LeaveOut>,
) -> Result<StatusCode, (StatusCode, String)> {
    let who = user(&headers);
    if req.node.is_empty() || req.node.chars().count() > 64 {
        return Err((StatusCode::BAD_REQUEST, "not a video node name".to_owned()));
    }
    tokio::task::spawn_blocking(move || {
        let at = history::unix_now();
        let done = s.history.set_left_out(&req.node, req.out, at, &who);
        let what = if req.out { "leave out of the Map" } else { "put back on the Map" };
        tracing::info!(node = %req.node, out = req.out, user = %who, result = ?done, "video: {what}");
        s.changes.log_made(&mcontrol_api::ChangeEntry {
            at: u64::try_from(at).unwrap_or(0),
            user: who,
            kind: "video".to_owned(),
            what: what.to_owned(),
            rx_device: req.node.clone(),
            ok: done.is_ok(),
            message: match &done {
                Ok(true) if req.out => "left out: no box, no line, no warning on the Map".to_owned(),
                Ok(true) => "back on the Map".to_owned(),
                Ok(false) => "no change: it was so already".to_owned(),
                Err(e) => format!("not changed: {e}"),
            },
            ..mcontrol_api::ChangeEntry::default()
        });
        done
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "leave-out: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map(|_| StatusCode::NO_CONTENT)
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// The user Cloudflare Access let in (its header); a LAN client on a TLS
/// listener by its address (`lan:<ip>`, #247: `tls::peer` removed any
/// Access header it sent); `local` otherwise. The plain `bind` is loopback
/// only, so there only the tunnel sets the Access header.
fn user(headers: &axum::http::HeaderMap) -> String {
    if let Some(ip) = tls::peer::lan(headers) {
        return format!("lan:{ip}");
    }
    headers
        .get("cf-access-authenticated-user-email")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .unwrap_or("local")
        .to_owned()
}

async fn subscription(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::SubscriptionChange>,
) -> Result<axum::Json<mcontrol_api::ChangeResult>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.changes.apply(&s.dante, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "change: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn multicast(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::MulticastCreate>,
) -> Result<axum::Json<mcontrol_api::ChangeResult>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.changes.multicast(&s.dante, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "multicast: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn multicast_delete(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::MulticastDelete>,
) -> Result<axum::Json<mcontrol_api::ChangeResult>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.changes.multicast_delete(&s.dante, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "multicast delete: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn tx_flows(
    State(s): State<Shared>,
    axum::extract::Path(device): axum::extract::Path<String>,
) -> Result<axum::Json<mcontrol_api::TxFlows>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || flows::list(&s.dante, &device))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "flows: task failed");
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
        })?
        .map(axum::Json)
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))
}

async fn overview(
    State(s): State<Shared>,
) -> Result<axum::Json<mcontrol_api::Overview>, StatusCode> {
    let now = history::unix_now();
    tokio::task::spawn_blocking(move || s.history.overview(now))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "overview: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "overview: read failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn clocks_now(State(s): State<Shared>) -> axum::Json<mcontrol_api::Clocks> {
    let now = std::time::Instant::now();
    axum::Json(mcontrol_api::Clocks {
        services: dsync::snapshot(&s.dsync, now),
        ..clocks::snapshot(&s.clocks, now)
    })
}

async fn losses_now(State(s): State<Shared>) -> axum::Json<mcontrol_api::losses::Losses> {
    axum::Json(losses::snapshot(&s.losses, std::time::Instant::now()))
}

/// A page or thing opened (#142): kept so the design can follow use.
async fn record_use(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(e): axum::Json<mcontrol_api::UseEvent>,
) -> StatusCode {
    let who = user(&headers);
    if e.automated {
        // #223: a Playwright run or a post-deploy check is no use.
        tracing::debug!(user = %who, view = %e.view, "usage: an automated browser's open not recorded");
        return StatusCode::NO_CONTENT;
    }
    let now = history::unix_now();
    tracing::info!(user = %who, view = %e.view, target = %e.target, "opened");
    match tokio::task::spawn_blocking(move || s.history.record_use(now, &who, &e)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT,
        Ok(Err(err)) => {
            tracing::error!(error = %err, "usage: not recorded");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        Err(err) => {
            tracing::error!(error = %err, "usage: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// Controls used in the page (#200): a batch, kept so each control's
/// place in the layout can follow its use.
async fn record_controls(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(b): axum::Json<mcontrol_api::ControlEvents>,
) -> StatusCode {
    let who = user(&headers);
    let sent = b.events.len();
    if b.automated {
        // #223: a Playwright run or a post-deploy check is no use.
        tracing::debug!(user = %who, sent, "usage: an automated browser's controls not recorded");
        return StatusCode::NO_CONTENT;
    }
    let now = history::unix_now();
    match tokio::task::spawn_blocking(move || s.history.record_controls(now, &who, &b.events)).await
    {
        Ok(Ok(n)) => {
            if n < sent {
                tracing::warn!(
                    sent,
                    stored = n,
                    "usage: controls past the batch limit or unnamed dropped"
                );
            } else {
                tracing::debug!(stored = n, "usage: controls recorded");
            }
            StatusCode::NO_CONTENT
        }
        Ok(Err(err)) => {
            tracing::error!(error = %err, "usage: controls not recorded");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        Err(err) => {
            tracing::error!(error = %err, "usage: controls task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// `?days=` of `/api/usage` (#200): how far back, 30 when not given, at
/// most a year.
#[derive(Debug, Deserialize)]
pub struct UsageQuery {
    pub days: Option<u32>,
}

async fn usage(
    State(s): State<Shared>,
    axum::extract::Query(q): axum::extract::Query<UsageQuery>,
) -> Result<axum::Json<mcontrol_api::Usage>, StatusCode> {
    let now = history::unix_now();
    tokio::task::spawn_blocking(move || s.history.usage(now, q.days))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "usage: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "usage: read failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn links(State(s): State<Shared>) -> Result<axum::Json<mcontrol_api::Links>, StatusCode> {
    let now = history::unix_now();
    tokio::task::spawn_blocking(move || {
        let mut l = s.history.links(now)?;
        for line in &mut l.links {
            let named = |n: &String| n.eq_ignore_ascii_case(&line.from);
            line.late_accepted = s.late_accepted.iter().any(named);
        }
        // The resend links (#219): each line's state and windows.
        let (listed, hardware) = {
            let d = s.dante.read().unwrap_or_else(|e| e.into_inner());
            (d.names(), d.hardware())
        };
        // Its error never takes the Map's other figures with it.
        match resend::links_part(&s.resend, &s.history, &listed, &hardware, now) {
            Ok(part) => (l.resend, l.resend_devices) = part,
            Err(e) => tracing::error!(error = %e, "links: the resend part not read"),
        }
        Ok::<_, String>(l)
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "links: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "links: read failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// `?from=&to=` of `/api/history`, unix seconds; `to` defaults to now and
/// `from` to an hour before `to`.
#[derive(Debug, Deserialize)]
pub struct Range {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

async fn history_report(
    State(s): State<Shared>,
    axum::extract::Path(device): axum::extract::Path<String>,
    axum::extract::Query(r): axum::extract::Query<Range>,
) -> Result<axum::Json<mcontrol_api::History>, StatusCode> {
    let now = history::unix_now();
    let to = r.to.unwrap_or(now);
    let from = r.from.unwrap_or(to.saturating_sub(3600));
    tokio::task::spawn_blocking(move || {
        let mut h = s.history.history(&device, from, to, now)?;
        // The resend counts on the same buckets (#219); their error never
        // takes the latency history with it.
        if let Err(e) = s.history.resend_series(&mut h) {
            tracing::error!(%device, error = %e, "history: the resend counts not read");
        }
        Ok::<_, String>(h)
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "history: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "history: read failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// A bridge device's own figures over a range (dcontroller #108).
async fn bridge_report(
    State(s): State<Shared>,
    axum::extract::Path(device): axum::extract::Path<String>,
    axum::extract::Query(r): axum::extract::Query<Range>,
) -> Result<axum::Json<mcontrol_api::Bridge>, StatusCode> {
    let now = history::unix_now();
    let to = r.to.unwrap_or(now);
    let from = r.from.unwrap_or(to.saturating_sub(3600));
    tokio::task::spawn_blocking(move || s.history.bridge(&device, from, to))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "bridge: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "bridge: read failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// The video network now (#124 phase 1): the nodes and every connection
/// with its windows.
async fn video_now(
    State(s): State<Shared>,
) -> Result<axum::Json<mcontrol_api::VideoReport>, StatusCode> {
    let now = history::unix_now();
    let wifi = s.tally_wifi.clone();
    tokio::task::spawn_blocking(move || {
        video::report(&s.video, &s.history, now).map(|mut r| {
            r.tally_wifi = wifi.to_vec();
            r
        })
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "video: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "video: read failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// A video connection's reads over a range (#124 phase 1).
async fn video_report(
    State(s): State<Shared>,
    axum::extract::Path(conn): axum::extract::Path<String>,
    axum::extract::Query(r): axum::extract::Query<Range>,
) -> Result<axum::Json<mcontrol_api::VideoHistory>, StatusCode> {
    let now = history::unix_now();
    let to = r.to.unwrap_or(now);
    let from = r.from.unwrap_or(to.saturating_sub(3600));
    tokio::task::spawn_blocking(move || {
        let mut h = s.history.video(&conn, from, to)?;
        // With what its receiver's PC lost then (#283).
        let node = video::receiver(&s.video.read().unwrap_or_else(|e| e.into_inner()), &conn);
        if let Some(node) = node {
            // Beside a picture lost at the range's edges too.
            let near = video::NEAR_S;
            h.before = s.history.video_before(&conn, from)?;
            let first = h.before.unwrap_or(from);
            h.losses = s.history.video_losses(&node, first - near, to + near)?;
            h.measured = s.history.video_measured(&node, first, to)?;
            let back = now - mcontrol_api::LOSS_DAYS_S;
            h.recent = video::losses_by_minute(&s.history.video_losses(&node, back, now)?);
            h.recent_points =
                video::pictures_by_minute(&s.history.video_rows(&conn, back, now, true)?);
            let most = mcontrol_api::LOSS_MOST;
            h.recent.drain(..h.recent.len().saturating_sub(most));
            h.recent_points
                .drain(..h.recent_points.len().saturating_sub(most));
        }
        Ok::<_, String>(h)
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "video history: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "video history: read failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// A dsync service node's states over a range (#124 2c), the node as the
/// box's config names it (`host:port`).
async fn dsync_report(
    State(s): State<Shared>,
    axum::extract::Path(node): axum::extract::Path<String>,
    axum::extract::Query(r): axum::extract::Query<Range>,
) -> Result<axum::Json<mcontrol_api::DsyncHistory>, StatusCode> {
    let now = history::unix_now();
    let to = r.to.unwrap_or(now);
    let from = r.from.unwrap_or(to.saturating_sub(3600));
    tokio::task::spawn_blocking(move || s.history.dsync(&node, from, to))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "dsync history: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "dsync history: read failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn meter_report(
    State(s): State<Shared>,
    axum::extract::Path(device): axum::extract::Path<String>,
) -> Result<axum::Json<mcontrol_api::MeterReport>, StatusCode> {
    tokio::task::spawn_blocking(move || s.meters.report(&s.dante, &device))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "meters: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `?devices=a,b,…` of `GET /api/levels`.
#[derive(Debug, Deserialize)]
pub struct LevelsQuery {
    #[serde(default)]
    pub devices: String,
}

/// The meter reports of several devices in one answer (the routing
/// matrix's bars): each starts or keeps its device's watch, as
/// `/api/meters/{device}` does; the watches it starts are waited for once,
/// up to `meters::FIRST_FRAME` for all of them together (#178).
async fn levels_report(
    State(s): State<Shared>,
    axum::extract::Query(q): axum::extract::Query<LevelsQuery>,
) -> Result<axum::Json<Vec<mcontrol_api::MeterReport>>, StatusCode> {
    let names = meters::names(&q.devices);
    tokio::task::spawn_blocking(move || s.meters.reports(&s.dante, &names))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "levels: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

async fn rename(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::Rename>,
) -> Result<axum::Json<mcontrol_api::ChangeResult>, StatusCode> {
    let (who, since) = (user(&headers), std::time::Instant::now());
    tokio::task::spawn_blocking(move || {
        carry::rxlabel::rename(&s, asked::Asked { user: &who, since }, &req)
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "rename: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

async fn setting(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::SettingChange>,
) -> Result<axum::Json<mcontrol_api::ChangeResult>, StatusCode> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.changes.setting(&s.dante, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "setting: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// Whether `name` can name a box on the Map (a place's or a setting's
/// device, #122/#255): 1 to 64 characters, no control character.
pub fn is_box_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// What is wrong with a place asked for, if anything.
pub fn validate_place(req: &mcontrol_api::Place) -> Result<(), String> {
    let bad = |s: &str| s.chars().any(char::is_control);
    if !is_box_name(&req.device) {
        return Err("not a device name".to_owned());
    }
    if req
        .before
        .as_ref()
        .is_some_and(|b| b.chars().count() > 64 || bad(b))
    {
        return Err("not a device name to stand before".to_owned());
    }
    if req.place != req.place.trim() || bad(&req.place) {
        return Err("a place is plain text with no space at its ends".to_owned());
    }
    if req.place.chars().count() > mcontrol_api::PLACE_LEN {
        return Err(format!(
            "a place has at most {} characters",
            mcontrol_api::PLACE_LEN
        ));
    }
    Ok(())
}

/// `GET /api/places`: where the owner put each device on the Map (#122).
async fn places(State(s): State<Shared>) -> Result<axum::Json<mcontrol_api::Places>, StatusCode> {
    tokio::task::spawn_blocking(move || s.history.places())
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "places: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "places: not read");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `POST /api/place`: puts a device in a place (empty: in none), and logs
/// it with the changes.
async fn place(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::Place>,
) -> Result<axum::Json<mcontrol_api::Places>, (StatusCode, String)> {
    let who = user(&headers);
    validate_place(&req).map_err(|e| {
        // Quoted (`?`): a refused name may hold control characters.
        tracing::warn!(user = %who, device = ?req.device, place = ?req.place, error = %e, "place: refused");
        (StatusCode::BAD_REQUEST, e)
    })?;
    tokio::task::spawn_blocking(move || {
        let done = s
            .history
            .set_place(&req.device, &req.place, req.before.as_deref());
        let asked = (!req.place.is_empty()).then(|| req.place.clone());
        s.changes.log_made(&mcontrol_api::ChangeEntry {
            at: u64::try_from(history::unix_now()).unwrap_or(0),
            user: who,
            kind: "place".to_owned(),
            what: "place".to_owned(),
            rx_device: req.device.clone(),
            name_before: done.as_ref().ok().and_then(Clone::clone),
            name_asked: asked.clone(),
            name_after: if done.is_ok() { asked } else { None },
            ok: done.is_ok(),
            message: match &done {
                Ok(_) => "place on the Map set".to_owned(),
                Err(e) => format!("not stored: {e}"),
            },
            ..mcontrol_api::ChangeEntry::default()
        });
        done.and_then(|_| s.history.places())
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "place: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "place: not stored");
        (StatusCode::INTERNAL_SERVER_ERROR, e)
    })
}

/// `POST /api/place-order`: puts a place before another among the places,
/// and logs it with the changes.
async fn place_order(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<mcontrol_api::PlaceOrder>,
) -> Result<axum::Json<mcontrol_api::Places>, (StatusCode, String)> {
    let who = user(&headers);
    let long = |t: &str| t.chars().count() > mcontrol_api::PLACE_LEN;
    if req.place.is_empty() || long(&req.place) || long(&req.before) {
        return Err((StatusCode::BAD_REQUEST, "not a place's name".to_owned()));
    }
    tokio::task::spawn_blocking(move || {
        let done = s.history.order_place(&req.place, &req.before);
        s.changes.log_made(&mcontrol_api::ChangeEntry {
            at: u64::try_from(history::unix_now()).unwrap_or(0),
            user: who,
            kind: "place".to_owned(),
            what: "order".to_owned(),
            rx_label: req.place.clone(),
            name_asked: Some(if req.before.is_empty() {
                format!("{} last", req.place)
            } else {
                format!("{} before {}", req.place, req.before)
            }),
            name_after: done.as_ref().ok().map(|n| n.join(" · ")),
            ok: done.is_ok(),
            message: match &done {
                Ok(_) => "order of the places on the Map set".to_owned(),
                Err(e) => format!("not stored: {e}"),
            },
            ..mcontrol_api::ChangeEntry::default()
        });
        done.and_then(|_| s.history.places())
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "place order: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::warn!(error = %e, "place order: not stored");
        (StatusCode::BAD_REQUEST, e)
    })
}

async fn changes(
    State(s): State<Shared>,
) -> Result<axum::Json<Vec<mcontrol_api::ChangeEntry>>, StatusCode> {
    s.changes.list().map(axum::Json).map_err(|e| {
        tracing::error!(error = %e, "changes log: read failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// `GET /api/mdns`: the mDNS senders on the Dante leg (the last minute).
async fn mdns_report(State(s): State<Shared>) -> axum::Json<mcontrol_api::Mdns> {
    axum::Json(s.mdns.view())
}

async fn healthz(State(s): State<Shared>) -> axum::Json<Health> {
    axum::Json(Health {
        status: "ok".into(),
        version: VERSION.into(),
        tls: s.tls.as_ref().map(|t| t.snapshot(tls::now_secs())),
    })
}

/// The whole HTTP app: API routes (unknown `/api/*` is 404), then the PWA
/// from `web_dir` with `index.html` as the fallback for client-side routes.
/// Nothing is cached by the browser, so a deploy shows at once. `shared`
/// holds the Dante state ([`dante::start`]) and the changes log.
pub fn app(web_dir: &Path, shared: Shared) -> Router {
    let index = web_dir.join("index.html");
    let spa = ServeDir::new(web_dir).fallback(ServeFile::new(index));
    Router::new()
        .route("/api/version", get(version))
        .route("/api/devices", get(devices))
        .route("/api/subscription", axum::routing::post(subscription))
        .route("/api/rename", axum::routing::post(rename))
        .route("/api/rename/device/plan", post(carry::plan_route))
        .route("/api/rename/device", post(carry::run_route))
        .route("/api/rename/channel/plan", post(carry::channel::plan_route))
        .route("/api/rename/channel", post(carry::channel::run_route))
        .route("/api/reroute", post(reroute::reroute_route))
        .route("/api/far/plan", post(reroute::far_plan_route))
        .route("/api/far/reroute", post(reroute::far_reroute_route))
        .route("/api/resend", post(resend::switch_route))
        .route("/api/addressing", post(netcfg::set_route))
        .route("/api/reboot", post(netcfg::reboot_route))
        .route("/api/ports", post(netcfg::ports::route))
        .route("/api/leader", post(netcfg::leader::route))
        .route("/api/setting", axum::routing::post(setting))
        .route("/api/changes", get(changes))
        .route("/api/multicast", axum::routing::post(multicast))
        .route(
            "/api/multicast/delete",
            axum::routing::post(multicast_delete),
        )
        .route("/api/flows/{device}", get(tx_flows))
        .route("/api/history/{device}", get(history_report))
        .route("/api/bridge/{device}", get(bridge_report))
        .route("/api/dsync/{node}", get(dsync_report))
        .route("/api/video", get(video_now))
        .route("/api/video/leave-out", axum::routing::post(leave_out))
        .route("/api/video/{conn}", get(video_report))
        .route("/api/overview", get(overview))
        .route("/api/links", get(links))
        .route("/api/places", get(places))
        .route("/api/place", axum::routing::post(place))
        .route("/api/map-show", axum::routing::post(mapshow::map_show))
        .route("/api/machine", axum::routing::post(machine::machine_set))
        .route("/api/forget", axum::routing::post(forget))
        .route("/api/place-order", axum::routing::post(place_order))
        .route("/api/usage", get(usage).post(record_use))
        .route("/api/usage/controls", post(record_controls))
        .route("/api/clocks", get(clocks_now))
        .route("/api/losses", get(losses_now))
        .route("/api/meters/{device}", get(meter_report))
        .route("/api/levels", get(levels_report))
        .route("/api/mdns", get(mdns_report))
        .route("/api/far", get(far_report).post(far_action))
        .route("/api/services", get(services_now))
        .route("/api/readiness", get(readiness::route))
        .route("/api/lipsync", get(lipsync::route))
        .route("/api/lipsync/fix", axum::routing::post(lipsync::fix))
        .route("/api/addresses", get(addresses::route))
        .route("/api/alarms", get(alarms::route))
        // The plan of the venue's events (#386).
        .route("/api/events", get(events::read).post(events::set))
        .route("/api/locks", get(locks::read))
        .route("/api/locks/take", axum::routing::post(locks::take))
        .route("/api/locks/give", axum::routing::post(locks::give))
        .route("/api/locks/person", axum::routing::post(locks::person))
        .route("/api/may-change/give", post(maychange::give))
        .route("/api/may-change/{computer}", get(maychange::read))
        .route("/api/may-change/{computer}/take", post(maychange::take))
        .route("/api/rigtest", get(rigtest::now_route))
        .route("/api/rigtest/start", post(rigtest::start_route))
        .route("/api/switches", get(switches::api::report_route))
        .route("/api/switches/port", get(switches::api::port_route))
        .route("/api/switches/devices", get(switches::api::devices_route))
        .route(
            "/api/services/{id}/config",
            get(service_form).put(service_save),
        )
        .route(
            "/api/services/{id}/tally",
            axum::routing::post(service_tally),
        )
        .route(
            "/api/services/{id}/state",
            axum::routing::post(service_state),
        )
        .route("/api/scenes", get(scene_list))
        .route("/api/scenes/last", get(scene_last))
        .route("/api/scenes/services", get(scene_services))
        .route("/api/scenes/draft", axum::routing::post(scene_draft))
        .route("/api/scenes/save", axum::routing::post(scene_save))
        .route("/api/scenes/preview", axum::routing::post(scene_preview))
        .route("/api/scenes/apply", axum::routing::post(scene_apply))
        .route("/api/scenes/delete", axum::routing::post(scene_delete))
        .route("/api/scenes/rename", axum::routing::post(scene_rename))
        .route("/api", any(api_not_found))
        .route("/api/", any(api_not_found))
        .route("/api/{*rest}", any(api_not_found))
        .route("/healthz", get(healthz))
        .with_state(shared)
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(TraceLayer::new_for_http())
}

#[cfg(test)]
mod user_tests {
    use super::user;

    #[test]
    fn the_user_is_the_access_user_a_lan_clients_address_or_local() {
        let mut h = axum::http::HeaderMap::new();
        assert_eq!(user(&h), "local");
        h.insert(
            "cf-access-authenticated-user-email",
            "op@example.org".parse().unwrap(),
        );
        assert_eq!(user(&h), "op@example.org");
        // A LAN client on a TLS listener (#247): its forged Access header
        // goes, its address names it.
        crate::tls::peer::mark(
            &mut h,
            crate::tls::peer::Peer {
                remote: "10.77.9.31:50000".parse().unwrap(),
                local: None,
            },
        );
        assert_eq!(user(&h), "lan:10.77.9.31");
    }
}
