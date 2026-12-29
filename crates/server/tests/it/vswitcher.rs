//! The video reader on a strih that vswitcher cuts (#329): the node list
//! names OBS's follower, the box's config a vswitcher that is on there.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Answers each `(path, body)`; everything else is a 404.
fn serve(answers: impl Fn(&str, &str) -> Option<String> + Send + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    let me = at.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut lines = BufReader::new(c.try_clone().unwrap()).lines();
            let Some(Ok(first)) = lines.next() else {
                continue;
            };
            while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let path = first.split(' ').nth(1).unwrap_or("");
            let (code, body) = match answers(path, &me) {
                Some(b) => ("200 OK", b),
                None => ("404 Not Found", String::new()),
            };
            let _ = write!(
                c,
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    at
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(45);
    while !done() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_cameras_of_a_strih_come_from_the_vswitcher_that_is_on_there() {
    let at = serve(|path, me| {
        Some(match path {
            "/nodes" => format!(
                r#"{{"schema": 1, "nodes": [
                    {{"name": "strih-a", "kind": "obs", "url": "http://{me}/obs"}},
                    {{"name": "cam2", "kind": "cambox", "url": "http://{me}/cam2"}}]}}"#
            ),
            // OBS's follower answers on, its counts standing still.
            "/obs" => r#"{"schema": 1, "run_id": "obs", "connections": [
                {"id": "jxs:strih-a:JXS cam2 src", "source": "cam2", "sink": "strih-a",
                 "kind": "jxs", "direction": "in", "frames_received": 7}]}"#
                .to_owned(),
            "/cam2" => r#"{"schema": 1, "run_id": "c", "connections": []}"#.to_owned(),
            "/api/status" => r#"{"app": "vswitcher", "version": "0.10.0", "run_id": "v1",
                "health": "ok", "problems": [], "contract": 2, "state": "on", "uptimeS": 90,
                "machine": {"name": "strih-a", "addresses": []}, "links": []}"#
                .to_owned(),
            "/api/v1/cameras" => r#"[{"camera": "cam2", "way": "jpeg-xs", "signal": "ok",
                "received": 500, "damaged": 0, "lost": 0, "dropped": 0, "repeated": 0}]"#
                .to_owned(),
            "/api/v1/performance" => r#"{"cameras": [{"camera": "cam2", "reserveMs": 19,
                "quality": {"bitsPerPixel": 6, "lowestInHour": 4}}]}"#
                .to_owned(),
            _ => return None,
        })
    });
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(mcontrol::services::Services::new(std::slice::from_ref(&at)));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    until("the vswitcher is read", || {
        services.snapshot(Instant::now())[0].state.as_deref() == Some("on")
    });
    let dir = tempfile::tempdir().unwrap();
    let history = mcontrol::history::Store::open(&dir.path().join("h.db")).unwrap();
    let latest = mcontrol::video::Latest::default();
    mcontrol::video::start(
        Some(format!("http://{at}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::new(history),
        Arc::clone(&stop),
    );
    until("the strih is read", || {
        mcontrol::video::live(&latest).2.len() == 1
    });
    stop.store(true, Ordering::Relaxed);
    let (_, nodes, seen) = mcontrol::video::live(&latest);
    let strih = nodes.iter().find(|n| n.name == "strih-a").unwrap();
    assert_eq!(strih.kind, "vswitcher");
    assert_eq!(strih.run_id.as_deref(), Some("v1"));
    assert_eq!(strih.error, None);
    assert_eq!(seen[0].node, "strih-a");
    assert_eq!(seen[0].conn.id, "jxs:strih-a:JXS cam2 src");
    assert_eq!(seen[0].conn.frames_received.as_u64(), Some(500));
    assert_eq!(seen[0].conn.bpp.as_f64(), Some(6.0));
}

#[test]
fn a_strih_that_changes_its_program_starts_new_counts_and_no_old_run() {
    // 0: OBS cuts. 1: vswitcher is on, its cameras are not read. 2: they are.
    let phase = Arc::new(AtomicUsize::new(0));
    let now = Arc::clone(&phase);
    let at = serve(move |path, me| {
        let phase = now.load(Ordering::Relaxed);
        Some(match path {
            "/nodes" => format!(
                r#"{{"schema": 1, "nodes": [
                    {{"name": "strih-a", "kind": "obs", "url": "http://{me}/obs"}},
                    {{"name": "cam2", "kind": "cambox", "url": "http://{me}/cam2"}}]}}"#
            ),
            "/obs" => r#"{"schema": 1, "run_id": "obs", "connections": [
                {"id": "jxs:strih-a:JXS cam2 src", "source": "cam2", "sink": "strih-a",
                 "kind": "jxs", "direction": "in", "latency_ms": 70, "frames_lost": 3,
                 "counters_since": "obs", "frames_received": 7}]}"#
                .to_owned(),
            "/cam2" => r#"{"schema": 1, "run_id": "c", "connections": []}"#.to_owned(),
            "/api/status" => format!(
                r#"{{"app": "vswitcher", "run_id": "v1", "health": "ok", "problems": [],
                "contract": 2, "state": "{}", "uptimeS": 5000,
                "machine": {{"name": "strih-a", "addresses": []}}, "links": []}}"#,
                if phase == 0 { "off" } else { "on" }
            ),
            "/api/v1/cameras" if phase == 2 => r#"[{"camera": "cam2", "way": "jpeg-xs",
                "signal": "ok", "received": 90000, "damaged": 0, "lost": 40, "latencyMs": 71}]"#
                .to_owned(),
            _ => return None,
        })
    });
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(mcontrol::services::Services::new(std::slice::from_ref(&at)));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    let dir = tempfile::tempdir().unwrap();
    let history = Arc::new(mcontrol::history::Store::open(&dir.path().join("h.db")).unwrap());
    let latest = mcontrol::video::Latest::default();
    mcontrol::video::start(
        Some(format!("http://{at}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::clone(&history),
        Arc::clone(&stop),
    );
    let strih = || {
        let (_, nodes, _) = mcontrol::video::live(&latest);
        nodes.into_iter().find(|n| n.name == "strih-a")
    };
    let run = || strih().and_then(|n| n.run_id);
    until("OBS is read", || run().as_deref() == Some("obs"));
    phase.store(1, Ordering::Relaxed);
    until("the program changes", || {
        strih().is_some_and(|n| n.kind == "vswitcher")
    });
    assert_eq!(run(), None, "OBS's run is not vswitcher's");
    phase.store(2, Ordering::Relaxed);
    until("vswitcher is read", || run().as_deref() == Some("v1"));
    stop.store(true, Ordering::Relaxed);
    // The 40 of its past are no loss of now.
    let t = time::OffsetDateTime::now_utc().unix_timestamp();
    let seen = history
        .video("jxs:strih-a:JXS cam2 src", t - 600, t + 60)
        .unwrap();
    let lost: u64 = seen.points.iter().map(|p| p.lost).sum();
    assert_eq!((seen.points.len() >= 2, lost), (true, 0));
}

#[test]
fn with_both_programs_on_the_strih_is_read_from_the_one_whose_cameras_come() {
    // OBS says `on` with a fault all the time; its cameras come or not.
    let come = Arc::new(AtomicBool::new(true));
    let frames = Arc::new(AtomicUsize::new(0));
    let now = Arc::clone(&come);
    let serve_as = move |app: &'static str| {
        move |path: &str, me: &str| {
            if now.load(Ordering::Relaxed) && path == "/obs" {
                frames.fetch_add(150, Ordering::Relaxed);
            }
            Some(match path {
                "/nodes" => format!(
                    r#"{{"schema": 1, "nodes": [
                    {{"name": "strih-a", "kind": "obs", "url": "http://{me}/obs"}},
                    {{"name": "cam2", "kind": "cambox", "url": "http://{me}/cam2"}}]}}"#
                ),
                "/obs" => format!(
                    r#"{{"schema": 1, "run_id": "obs", "connections": [
                    {{"id": "jxs:strih-a:JXS cam2 src", "source": "cam2", "sink": "strih-a",
                     "kind": "jxs", "direction": "in", "frames_received": {}}}]}}"#,
                    frames.load(Ordering::Relaxed)
                ),
                "/cam2" => r#"{"schema": 1, "run_id": "c", "connections": []}"#.to_owned(),
                "/api/status" => format!(
                    r#"{{"app": "{app}", "run_id": "{app}", "health": "warn", "problems": [],
                    "contract": 2, "state": "on", "links": [],
                    "machine": {{"name": "strih-a", "addresses": []}}}}"#
                ),
                "/api/v1/cameras" => r#"[{"camera": "cam2", "way": "jpeg-xs", "signal": "ok",
                    "received": 5, "damaged": 0, "lost": 0}]"#
                    .to_owned(),
                _ => return None,
            })
        }
    };
    let obs = serve(serve_as.clone()("obs"));
    let vsw = serve(serve_as("vswitcher"));
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(mcontrol::services::Services::new(&[obs.clone(), vsw]));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    until("both are read", || {
        let s = services.snapshot(Instant::now());
        s.iter().all(|s| s.state.as_deref() == Some("on"))
    });
    let dir = tempfile::tempdir().unwrap();
    let history = mcontrol::history::Store::open(&dir.path().join("h.db")).unwrap();
    let latest = mcontrol::video::Latest::default();
    mcontrol::video::start(
        Some(format!("http://{obs}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::new(history),
        Arc::clone(&stop),
    );
    let kind = || {
        let (_, nodes, _) = mcontrol::video::live(&latest);
        let n = nodes.into_iter().find(|n| n.name == "strih-a")?;
        n.run_id.map(|_| n.kind)
    };
    until("OBS is read", || kind().is_some());
    assert_eq!(kind().as_deref(), Some("obs"));
    come.store(false, Ordering::Relaxed);
    until("vswitcher has them", || {
        kind().as_deref() == Some("vswitcher")
    });
    come.store(true, Ordering::Relaxed);
    until("OBS has them again", || kind().as_deref() == Some("obs"));
    stop.store(true, Ordering::Relaxed);
}

#[test]
fn a_stream_pc_is_read_from_the_streamer_that_is_on_there_and_from_obs_again() {
    // #434: OBS's follower answers on beside it, its counts standing still.
    let streams = Arc::new(AtomicBool::new(true));
    let now = Arc::clone(&streams);
    let serve_as = move |app: &'static str| {
        move |path: &str, me: &str| {
            let on = now.load(Ordering::Relaxed) == (app == "streamer");
            let state = if on { "on" } else { "off" };
            Some(match path {
                "/nodes" => format!(
                    r#"{{"schema": 1, "nodes": [
                    {{"name": "stream-sim", "kind": "obs", "url": "http://{me}/obs"}}]}}"#
                ),
                "/obs" => r#"{"schema": 1, "run_id": "obs", "connections": [
                    {"id": "jxs:stream-sim:JXS PGM src", "source": "strih-a", "sink": "stream-sim",
                     "kind": "jxs", "direction": "in", "frames_received": 7}]}"#
                    .to_owned(),
                // The simulator's own status.
                "/api/status" if app == "streamer" => {
                    include_str!("../../../../e2e/fixtures/streamer/status.json")
                        .replace(r#""state": "on""#, &format!(r#""state": "{state}""#))
                }
                "/api/v1/inputs" if app == "streamer" => {
                    include_str!("../../../../e2e/fixtures/streamer/inputs.json").to_owned()
                }
                "/api/status" => format!(
                    r#"{{"app": "obs", "run_id": "obs", "health": "ok", "problems": [],
                    "contract": 2, "state": "{state}",
                    "machine": {{"name": "stream-sim", "addresses": []}}}}"#
                ),
                _ => return None,
            })
        }
    };
    let obs = serve(serve_as.clone()("obs"));
    let streamer = serve(serve_as("streamer"));
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(mcontrol::services::Services::new(&[obs.clone(), streamer]));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    until("both are read", || {
        let s = services.snapshot(Instant::now());
        s.iter().all(|s| s.state.is_some())
    });
    let dir = tempfile::tempdir().unwrap();
    let history = mcontrol::history::Store::open(&dir.path().join("h.db")).unwrap();
    let latest = mcontrol::video::Latest::default();
    mcontrol::video::start(
        Some(format!("http://{obs}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::new(history),
        Arc::clone(&stop),
    );
    let read = || {
        let (_, nodes, lines) = mcontrol::video::live(&latest);
        let n = nodes.into_iter().find(|n| n.name == "stream-sim")?;
        let line = lines.first()?;
        let of = (line.conn.id.clone(), line.conn.frames_received.as_u64());
        n.run_id.map(|run| (n.kind, run, of))
    };
    until("it is read", || read().is_some());
    let (kind, run, line) = read().unwrap();
    let pgm = || "jxs:stream-sim:JXS PGM src".to_owned();
    assert_eq!((kind.as_str(), line), ("streamer", (pgm(), Some(7849))));
    assert_ne!(run, "obs");
    streams.store(false, Ordering::Relaxed);
    until("OBS has the PC again", || {
        read().is_some_and(|r| r == ("obs".into(), "obs".into(), (pgm(), Some(7))))
    });
    stop.store(true, Ordering::Relaxed);
}

#[test]
fn with_obs_and_streamer_on_the_stream_pc_is_the_ones_the_program_comes_to() {
    // #434: OBS crashed and says `on` on; `to`: whose pictures grow.
    let (to_obs, to_streamer) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    let frames = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
    let grows = [Arc::clone(&to_obs), Arc::clone(&to_streamer)];
    let serve_as = move |app: &'static str| {
        move |path: &str, me: &str| {
            let more = |of: usize| {
                if grows[of].load(Ordering::Relaxed) {
                    frames[of].fetch_add(150, Ordering::Relaxed);
                }
                frames[of].load(Ordering::Relaxed)
            };
            Some(match path {
                "/nodes" => format!(
                    r#"{{"schema": 1, "nodes": [
                    {{"name": "strih-a", "kind": "obs", "url": "http://{me}/strih"}},
                    {{"name": "stream-a", "kind": "obs", "url": "http://{me}/obs"}}]}}"#
                ),
                "/strih" => r#"{"schema": 1, "run_id": "s", "connections": []}"#.to_owned(),
                "/obs" => format!(
                    r#"{{"schema": 1, "run_id": "obs", "connections": [
                    {{"id": "jxs:stream-a:JXS PGM src", "source": "strih-a", "sink": "stream-a",
                     "kind": "jxs", "direction": "in", "frames_received": {}}}]}}"#,
                    more(0)
                ),
                "/api/v1/inputs" if app == "streamer" => format!(
                    r#"{{"sinceMs": 5, "picture": {{"from": "strih-a", "way": "jpeg-xs",
                    "signal": "ok", "received": {}, "damaged": 0, "lost": 0}}}}"#,
                    more(1)
                ),
                "/api/status" => format!(
                    r#"{{"app": "{app}", "run_id": "{app}", "health": "ok", "problems": [],
                    "contract": 2, "state": "on", "links": [],
                    "machine": {{"name": "stream-a", "addresses": []}}}}"#
                ),
                _ => return None,
            })
        }
    };
    let obs = serve(serve_as.clone()("obs"));
    let streamer = serve(serve_as("streamer"));
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(mcontrol::services::Services::new(&[obs.clone(), streamer]));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    until("both are read", || {
        let s = services.snapshot(Instant::now());
        s.iter().all(|s| s.state.as_deref() == Some("on"))
    });
    let dir = tempfile::tempdir().unwrap();
    let history = mcontrol::history::Store::open(&dir.path().join("h.db")).unwrap();
    let latest = mcontrol::video::Latest::default();
    mcontrol::video::start(
        Some(format!("http://{obs}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::new(history),
        Arc::clone(&stop),
    );
    let kind = || {
        let (_, nodes, _) = mcontrol::video::live(&latest);
        let n = nodes.into_iter().find(|n| n.name == "stream-a")?;
        n.run_id.map(|_| n.kind)
    };
    until("OBS is read", || kind().as_deref() == Some("obs"));
    // The strih starts again: streamer, tried beside OBS, takes nothing.
    to_obs.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(kind().as_deref(), Some("obs"));
    to_streamer.store(true, Ordering::Relaxed);
    until("streamer has it", || kind().as_deref() == Some("streamer"));
    to_obs.store(true, Ordering::Relaxed);
    until("OBS has it again", || kind().as_deref() == Some("obs"));
    stop.store(true, Ordering::Relaxed);
}
