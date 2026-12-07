//! One far sender's bridge as a process (`dcontroller far-bridge <config>
//! <sender>`, #190): the dstack-far bridge on the Dante leg, its status
//! written every second until SIGTERM, or until the bridge ends by itself
//! (then the process exits non-zero and systemd starts it again).

use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dstack_far::bridge::{Bridge, Options};
use tracing::{error, info};

use super::{BridgeConfig, BridgeJson, StatusFile, on_leg, status_path};
use crate::Config;

/// How often the status file is written.
pub const WRITE_EVERY: Duration = Duration::from_secs(1);

/// Unix ms now.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Writes `file` to `path` whole (a temporary file renamed over it), so a
/// reader never sees half of it.
pub fn write_status(path: &Path, file: &StatusFile) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(file).map_err(std::io::Error::other)?)?;
    f.sync_data()?;
    std::fs::rename(&tmp, path)
}

/// Runs `sender`'s bridge from `cfg` until `stop` (SIGTERM) or the bridge
/// ends by itself (an error).
pub fn run(cfg: &Config, sender: &str, stop: &Arc<AtomicBool>) -> anyhow::Result<()> {
    let b: &BridgeConfig = cfg
        .far_bridges
        .iter()
        .find(|b| b.sender == sender)
        .ok_or_else(|| anyhow::anyhow!("{sender} is not a far sender in the config"))?;
    let iface = cfg
        .dante_interface
        .clone()
        .ok_or_else(|| anyhow::anyhow!("no dante_interface: a bridge needs the Dante leg"))?;
    let leg = crate::dante::interface_ipv4(&iface).map_err(anyhow::Error::msg)?;
    if let Some(mask) = crate::dante::interface_netmask(&iface, leg)
        && on_leg(b.stream.ip(), leg, mask)
    {
        anyhow::bail!(
            "the stream {} lies on the Dante leg {iface}: only Dante goes there",
            b.stream
        );
    }
    std::fs::create_dir_all(&cfg.far_dir)
        .map_err(|e| anyhow::anyhow!("far_dir {}: {e}", cfg.far_dir.display()))?;
    let name = b.device();
    let mut options = Options::new(cfg.far_dir.join(format!("{name}.state.toml")));
    options.ports = b
        .ports
        .map(|[arc, cmc, flows]| dlink::Ports { arc, cmc, flows });
    options.process_id = b.process_id;
    if let Some(rate) = b.dante_rate {
        options.dante_rate = rate;
    }
    // The leg's address, not the interface: an interface may hold several.
    let place = dlink::Place::Ip(leg);
    let bridge = if b.clock.as_deref() == Some("system") {
        Bridge::start_on(
            &place,
            b.stream,
            b.sender_ip,
            &name,
            &options,
            dlink::Clock::System,
        )
    } else {
        Bridge::start(&place, b.stream, b.sender_ip, &name, &options)
    }
    .map_err(anyhow::Error::msg)?;
    let stream: SocketAddr = bridge.stream_addr();
    info!(device = %name, leg = %leg, stream = %stream, sender = %b.sender_ip, rate = options.dante_rate,
        "far bridge: running; the sender is told: dsend --bridge {stream}");
    let path = status_path(&cfg.far_dir, sender);
    let file = |ended: Option<String>, bridge: &Bridge| StatusFile {
        sender: sender.to_owned(),
        device: name.clone(),
        stream: stream.to_string(),
        sender_ip: b.sender_ip.to_string(),
        at_ms: now_ms(),
        ended,
        status: serde_json::from_value::<BridgeJson>(bridge.status().json()).unwrap_or_default(),
    };
    let mut failed_write = false;
    loop {
        let ended = bridge.ended();
        let f = file(ended.clone(), &bridge);
        match write_status(&path, &f) {
            Ok(()) => failed_write = false,
            Err(e) if !failed_write => {
                error!(path = %path.display(), error = %e, "far bridge: status not written");
                failed_write = true;
            }
            Err(_) => {}
        }
        if let Some(why) = ended {
            error!(device = %name, %why, "far bridge: ended by itself");
            let _ = bridge.stop();
            anyhow::bail!("the bridge ended: {why}");
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(WRITE_EVERY);
    }
    info!(device = %name, "far bridge: stopping");
    let _ = bridge.stop();
    // The page says "not running" at once, not after the file goes stale.
    let _ = std::fs::remove_file(&path);
    Ok(())
}
