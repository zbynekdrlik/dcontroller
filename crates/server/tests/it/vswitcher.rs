//! The video reader on a strih that vswitcher cuts (#329): the node list
//! names OBS's follower, the box's config a vswitcher that is on there.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    let end = Instant::now() + Duration::from_secs(20);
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
            _ => return None,
        })
    });
    let stop = Arc::new(AtomicBool::new(false));
    let services = Arc::new(dcontroller::services::Services::new(std::slice::from_ref(
        &at,
    )));
    dcontroller::services::start(Arc::clone(&services), Arc::clone(&stop));
    until("the vswitcher is read", || {
        services.snapshot(Instant::now())[0].state.as_deref() == Some("on")
    });
    let dir = tempfile::tempdir().unwrap();
    let history = dcontroller::history::Store::open(&dir.path().join("h.db")).unwrap();
    let latest = dcontroller::video::Latest::default();
    dcontroller::video::start(
        Some(format!("http://{at}/nodes")),
        Arc::clone(&latest),
        services,
        Arc::new(history),
        Arc::clone(&stop),
    );
    until("the strih is read", || {
        dcontroller::video::live(&latest).2.len() == 1
    });
    stop.store(true, Ordering::Relaxed);
    let (_, nodes, seen) = dcontroller::video::live(&latest);
    let strih = nodes.iter().find(|n| n.name == "strih-a").unwrap();
    assert_eq!(strih.kind, "vswitcher");
    assert_eq!(strih.run_id.as_deref(), Some("v1"));
    assert_eq!(strih.error, None);
    assert_eq!(seen[0].node, "strih-a");
    assert_eq!(seen[0].conn.id, "jxs:strih-a:JXS cam2 src");
    assert_eq!(seen[0].conn.frames_received.as_u64(), Some(500));
}
