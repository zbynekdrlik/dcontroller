//! A rig service under the common contract as a test double (an external
//! network service), for the unit tests (`services/tests.rs`,
//! `scenes/tests/settings.rs`) and the HTTP tests alike.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use serde_json::Value;

pub const STATUS: &str = r#"{"app": "vdisplay", "version": "0.1.33", "run_id": "r1",
    "health": "warn", "problems": ["NDI source not found"], "ndi_connected": false, "fps": 0}"#;

/// A service under the contract, as small as it gets: a config with an
/// ETag (its revision), a schema, picker lists, and a `PUT` that takes
/// `If-Match` (412 when stale) and refuses `fps` over 60 with a 400 naming
/// the field. An external network service: a test double is allowed.
pub struct Fake {
    pub config: Value,
    pub rev: u64,
    /// Each request's method, path and User-Agent.
    pub asked: Vec<(String, String, String)>,
    pub status: String,
    pub schema: Value,
    /// Switched off: it takes a connection and answers nothing.
    pub off: bool,
    /// Every `PUT` is refused with this status and `error`.
    pub refuse: Option<(u16, String)>,
    /// Its config answers a 500, its status as ever.
    pub broken: bool,
    /// How long it takes over a `PUT` before it answers.
    pub slow: std::time::Duration,
}

pub fn etag(rev: u64) -> String {
    format!("\"rev{rev}\"")
}

pub fn reply(c: &mut std::net::TcpStream, code: u16, tag: Option<String>, body: &str) {
    let tag = tag.map_or_else(String::new, |t| format!("ETag: {t}\r\n"));
    let head = format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{tag}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = c.write_all(head.as_bytes());
    let _ = c.write_all(body.as_bytes());
}

pub fn serve() -> (String, Arc<Mutex<Fake>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let fake = Arc::new(Mutex::new(Fake {
        config: serde_json::json!({"ndi": {"source": "CAM 1"}, "fps": 50}),
        rev: 1,
        asked: Vec::new(),
        status: STATUS.to_owned(),
        schema: serde_json::json!({"type": "object", "properties": {"fps": {"type": "integer"}}}),
        off: false,
        refuse: None,
        broken: false,
        slow: std::time::Duration::ZERO,
    }));
    let state = Arc::clone(&fake);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let mut parts = line.split_whitespace();
            let (method, path) = (
                parts.next().unwrap_or("").to_owned(),
                parts.next().unwrap_or("").to_owned(),
            );
            let (mut len, mut if_match, mut agent) = (0usize, None::<String>, String::new());
            let mut json = false;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap(),
                    "if-match" => if_match = Some(v.trim().to_owned()),
                    "user-agent" => agent = v.trim().to_owned(),
                    "content-type" => json = v.trim() == "application/json",
                    _ => {}
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let mut f = state.lock().unwrap();
            if f.off {
                continue;
            }
            f.asked.push((method.clone(), path.clone(), agent));
            match (method.as_str(), path.as_str()) {
                ("GET", "/api/status") => reply(&mut c, 200, None, &f.status),
                ("GET", "/api/config") if f.broken => {
                    reply(&mut c, 500, None, r#"{"error": "broken"}"#);
                }
                ("GET", "/api/config") => {
                    let b = f.config.to_string();
                    reply(&mut c, 200, Some(etag(f.rev)), &b);
                }
                ("GET", "/api/schema") => reply(&mut c, 200, None, &f.schema.to_string()),
                ("GET", "/api/sources") => reply(
                    &mut c,
                    200,
                    None,
                    r#"{"ndi": [{"name": "CAM 1"}], "errors": ["no ALSA"]}"#,
                ),
                // As axum's services do.
                ("PUT", _) if !json => reply(&mut c, 415, None, r#"{"error": "no JSON"}"#),
                ("PUT", "/api/config") => {
                    std::thread::sleep(f.slow);
                    let new: Value = serde_json::from_slice(&body).unwrap();
                    if let Some((code, why)) = &f.refuse {
                        let body = serde_json::json!({ "error": why }).to_string();
                        reply(&mut c, *code, None, &body);
                    } else if if_match.as_deref() != Some(etag(f.rev).as_str()) {
                        reply(
                            &mut c,
                            412,
                            None,
                            r#"{"error": "config changed since it was read"}"#,
                        );
                    } else if new["fps"].as_u64().unwrap_or(0) > 60 {
                        reply(&mut c, 400, None, r#"{"error": "fps must be at most 60"}"#);
                    } else {
                        // It takes 59 as 60: a read-back other than asked.
                        let mut new = new;
                        if new["fps"] == 59 {
                            new["fps"] = 60.into();
                        }
                        f.config = new;
                        f.rev += 1;
                        let b = f.config.to_string();
                        reply(&mut c, 200, Some(etag(f.rev)), &b);
                    }
                }
                _ => reply(&mut c, 404, None, r#"{"error": "no such path"}"#),
            }
        }
    });
    (addr, fake)
}
