use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use dcontroller::{Config, VERSION, app};
use tracing::info;

fn config_path(arg: Option<std::ffi::OsString>) -> anyhow::Result<PathBuf> {
    if let Some(p) = arg {
        return Ok(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME").context("HOME not set and no config path given")?;
    Ok(PathBuf::from(home).join(".config/dcontroller/config.toml"))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    // `--check-config <path>`: parse the config, print its bind address, exit.
    // The installer uses it to trust only a config the server accepts.
    if first.as_deref() == Some(std::ffi::OsStr::new("--check-config")) {
        let path = config_path(args.next())?;
        let cfg = Config::load(&path)?;
        println!("{}", cfg.bind);
        return Ok(());
    }
    // `--sni-config <path>`: the SNI proxy's HAProxy config from `[sni]`
    // (#247), nothing without it: the installer writes `sni.cfg` from it.
    if first.as_deref() == Some(std::ffi::OsStr::new("--sni-config")) {
        let cfg = Config::load(&config_path(args.next())?)?;
        if let Some(proxy) = &cfg.sni {
            print!("{}", dcontroller::sni::render(proxy));
        }
        return Ok(());
    }
    // `--far-senders <path>`: the far senders the config hosts bridges for,
    // one a line (#190): the installer enables their units.
    if first.as_deref() == Some(std::ffi::OsStr::new("--far-senders")) {
        let cfg = Config::load(&config_path(args.next())?)?;
        for b in &cfg.far_bridges {
            println!("{}", b.sender);
        }
        return Ok(());
    }
    // `far-bridge <path> <sender>`: one far sender's bridge (#190), run by
    // `dcontroller-far@<sender>.service`.
    if first.as_deref() == Some(std::ffi::OsStr::new("far-bridge")) {
        let path = config_path(args.next())?;
        let sender = args
            .next()
            .and_then(|s| s.into_string().ok())
            .context("far-bridge <config> <sender>: no sender")?;
        return far_bridge(&path, &sender);
    }
    serve(config_path(first)?)
}

fn far_bridge(path: &std::path::Path, sender: &str) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cfg = Config::load(path)?;
    info!(version = VERSION, config = %path.display(), sender, "far bridge: starting");
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    std::thread::Builder::new()
        .name("far-signal".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the signal wait");
            rt.block_on(shutdown_signal());
            info!("far bridge: SIGTERM");
            flag.store(true, Ordering::Relaxed);
        })
        .context("the signal thread")?;
    dcontroller::far::run::run(&cfg, sender, &stop)
}

#[tokio::main]
async fn serve(path: PathBuf) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tower_http=info".into()),
        )
        .init();
    let cfg = Config::load(&path)?;
    info!(version = VERSION, config = %path.display(), bind = %cfg.bind,
        web_dir = %cfg.web_dir.display(), dante_interface = ?cfg.dante_interface, "starting");
    cfg.validate()?;
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .with_context(|| format!("bind {}", cfg.bind))?;
    info!(addr = %listener.local_addr()?, "listening");
    let stop = Arc::new(AtomicBool::new(false));
    info!(changes_log = %cfg.changes_log.display(), "changes log");
    let changes = Arc::new(dcontroller::change::Changes::new(cfg.changes_log.clone()));
    let sink: dcontroller::dante::ChangeSink = {
        let changes = Arc::clone(&changes);
        Arc::new(move |found: &[dcontroller_api::ChangeEntry]| changes.log_detected(found))
    };
    let dante = dcontroller::dante::start(
        cfg.dante_interface.clone(),
        Arc::clone(&stop),
        Arc::clone(&sink),
    );
    let mdns = Arc::new(dcontroller::mdns::Watch::default());
    dcontroller::mdns::start(
        Arc::clone(&dante),
        Arc::clone(&mdns),
        sink,
        Arc::clone(&stop),
    );
    let history = Arc::new(
        dcontroller::history::Store::open(&cfg.history_db)
            .map_err(|e| anyhow::anyhow!("history {}: {e}", cfg.history_db.display()))?,
    );
    info!(history_db = %cfg.history_db.display(), "history");
    let (pulse, pulses) = std::sync::mpsc::channel();
    dcontroller::latency::start(
        Arc::clone(&dante),
        Arc::clone(&history),
        pulse,
        Arc::clone(&stop),
    );
    dcontroller::bridge::start(Arc::clone(&dante), Arc::clone(&history), Arc::clone(&stop));
    // Carried renames (#164): the known devices leave the stored names to
    // one that runs (#217).
    let carry = Arc::new(dcontroller::carry::Carry::default());
    dcontroller::known::start(
        Arc::clone(&dante),
        Arc::clone(&history),
        Arc::clone(&carry),
        Arc::clone(&changes),
        Arc::clone(&stop),
    );
    // The rig services under the common contract (#197); the config was
    // checked when it was read. What has to outlive a restart (who each one
    // is, #345, the tally drivers last seen, #246) is kept beside the
    // history DB.
    let services = Arc::new(
        dcontroller::services::Services::new(
            &dcontroller::services::check(&cfg.services).map_err(anyhow::Error::msg)?,
        )
        .kept_beside(&cfg.history_db)
        // The bearer token each one's switch sends (#260), by its file.
        .with_tokens(&dcontroller::services::token_files(&cfg.services)),
    );
    dcontroller::services::start(Arc::clone(&services), Arc::clone(&stop));
    // The receivers of the last scene switched to get their rows when they
    // come online, its services their settings when they answer (#252).
    let scenes = Arc::new(
        dcontroller::scenes::Scenes::with_services(Arc::clone(&services))
            .with_standby(cfg.standby.clone()),
    );
    dcontroller::scenes::standby::start(
        Arc::clone(&scenes),
        Arc::clone(&history),
        Arc::clone(&changes),
        Arc::clone(&dante),
        pulses,
        Arc::clone(&stop),
    );
    dcontroller::scenes::follow::start(
        Arc::clone(&scenes),
        Arc::clone(&history),
        Arc::clone(&changes),
        Arc::clone(&dante),
        Arc::clone(&stop),
    );
    let clocks = dcontroller::clocks::Latest::default();
    dcontroller::clocks::start(Arc::clone(&dante), Arc::clone(&clocks), Arc::clone(&stop));
    let losses = dcontroller::losses::Latest::default();
    dcontroller::losses::start(Arc::clone(&dante), Arc::clone(&losses), Arc::clone(&stop));
    let dsync = dcontroller::dsync::Latest::default();
    dcontroller::dsync::start(
        &cfg.dsync_nodes,
        Arc::clone(&dsync),
        Arc::clone(&history),
        Arc::clone(&stop),
    );
    let video = dcontroller::video::Latest::default();
    dcontroller::video::start(
        cfg.video_nodes_url.clone(),
        Arc::clone(&video),
        Arc::clone(&services),
        Arc::clone(&history),
        Arc::clone(&stop),
    );
    let elsewhere = dcontroller::othernet::Heard::default();
    dcontroller::othernet::start(
        cfg.other_networks.clone(),
        Arc::clone(&elsewhere),
        Arc::clone(&stop),
    );
    let far = Arc::new(dcontroller::FarSetup {
        bridges: cfg.far_bridges.clone(),
        dir: cfg.far_dir.clone(),
        control: cfg.far_control.clone(),
        watch: Arc::default(),
    });
    dcontroller::far::start(
        far.bridges.clone(),
        far.dir.clone(),
        Arc::clone(&far.watch),
        Arc::clone(&stop),
    );
    // The switch ports (#215): only with `[switches]` in the config.
    let switches = dcontroller::switches::Latest::default();
    dcontroller::switches::start(
        cfg.switches.clone(),
        cfg.dante_interface.clone(),
        Arc::clone(&switches),
        Arc::clone(&history),
        Arc::clone(&changes),
        dcontroller::switches::Sources {
            dante: Arc::clone(&dante),
            video: Arc::clone(&video),
            services: Arc::clone(&services),
        },
        Arc::clone(&stop),
    );
    // The resend links (#219): every answering dstack receiver's state.
    let resend = dcontroller::resend::Latest::default();
    dcontroller::resend::start(
        Arc::clone(&dante),
        Arc::clone(&history),
        Arc::clone(&resend),
        Arc::clone(&stop),
    );
    // The rig's pinned dstack versions, read from their pin files (#277).
    let dstack_pins = dcontroller::dstackver::Pins::default();
    dcontroller::dstackver::start(
        cfg.dstack_pins.clone(),
        Arc::clone(&dstack_pins),
        Arc::clone(&stop),
    );
    // The web UI's own TLS on the rig LAN (#247): only with `[tls]`.
    let tls_state = cfg
        .tls
        .as_ref()
        .map(|t| Arc::new(dcontroller::tls::State::new(t)));
    // The rig test's forwarding to dev1's rig server (#259 step 3): only
    // with `[rig_test]`.
    if let Some(r) = &cfg.rig_test {
        info!(rig_server = %r.url, venue = %r.venue, token_file = %r.token_file.display(), "rig test");
    }
    let shared = dcontroller::Shared {
        tls: tls_state.clone(),
        resend,
        resend_switch: Arc::default(),
        netcfg: Arc::default(),
        switches,
        services,
        far,
        elsewhere,
        clocks,
        losses,
        dsync,
        video,
        dante,
        changes,
        history,
        meters: Arc::default(),
        mdns,
        scenes,
        carry,
        reroute: Arc::default(),
        dstack_pins,
        addresses: Arc::new(dcontroller::addresses::Addresses::new(cfg.pages.clone())),
        tally_wifi: Arc::new(cfg.tally_wifi.clone()),
        late_accepted: Arc::new(cfg.late_accepted.clone()),
        readiness: Arc::new(
            dcontroller::readiness::Event::new(cfg.event.clone()).on_days(
                dcontroller::readiness::weekdays(&cfg.event_days).map_err(anyhow::Error::msg)?,
            ),
        ),
        rigtest: Arc::new(dcontroller::rigtest::RigTest::new(cfg.rig_test.clone())),
        alarms: Arc::new(dcontroller::alarms::Alarms::new(
            cfg.alarms.clone(),
            cfg.video_nodes_url.as_deref(),
        )),
    };
    // The venue's alarms (#259 step 5): judged from the readers above.
    dcontroller::alarms::start(shared.clone(), Arc::clone(&stop));
    // The boxes' names and pages (#345).
    dcontroller::addresses::start(shared.clone(), Arc::clone(&stop));
    let router = app(&cfg.web_dir, shared);
    // The same router on the TLS listeners (each request marked by its
    // peer: a LAN client is no Access user and not the box) and on the
    // plain `bind`, the emergency path: a TLS side that does not start
    // never takes it down.
    let tls = match (&cfg.tls, &tls_state) {
        (Some(t), Some(state)) => {
            info!(name = %t.name, listen = ?t.listen, proxied = ?t.proxied, store = %t.store.display(),
                token_file = %t.token_file.display(), "TLS");
            match dcontroller::tls::start(t, state, router.clone()) {
                Ok(running) => Some(running),
                Err(e) => {
                    let why = format!("TLS did not start: {e:#}");
                    tracing::error!(name = %t.name, "{why}");
                    state.failed(why);
                    None
                }
            }
        }
        _ => None,
    };
    // The plain `bind` marks its requests by their peer too: a `bind` that
    // is not loopback (`allow_remote`) cannot forge the Access user or pass
    // for the box.
    let plain = router.layer(axum::middleware::from_fn(dcontroller::tls::peer::by_peer));
    let https = tls.map(|t| t.https);
    axum::serve(
        listener,
        plain.into_make_service_with_connect_info::<dcontroller::tls::peer::Peer>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        info!("shutdown");
        // The TLS listeners stop with the plain one: open requests get 2 s.
        if let Some(https) = https {
            https.stop(std::time::Duration::from_secs(2));
            if !https.stopped(std::time::Duration::from_secs(5)).await {
                tracing::warn!("TLS: the listeners did not stop within 5 s");
            }
        }
    })
    .await?;
    stop.store(true, Ordering::Relaxed);
    Ok(())
}

/// SIGINT or SIGTERM (systemd stops the service with SIGTERM).
async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install the SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
