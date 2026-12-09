//! The far bridge's host (#217, dstack v0.6.268 `dstack_far::rename::Host`):
//! a rename the far sender asks (dtray's Rename… dialog) is made by the
//! bridge itself; the receivers it would leave without a source are
//! planned and re-routed by this server, which reads them live and logs
//! every change. So the `dcontroller far-bridge` process asks the server it
//! belongs to, on the box's loopback API (the config's `bind`):
//!
//! - [`Host::plan`] -> `POST /api/far/plan`: the receivers on the old name
//!   (dtray shows them with "Rename and re-route" / "Rename only").
//! - [`Host::reroute`] -> `POST /api/far/reroute`: after the user's "Rename
//!   and re-route", exactly the receivers of that plan, logged as
//!   `far:<sender>`; refused when they changed since.
//!
//! A server that is not reached is `HostError::Down` (dtray: "the host is
//! unreachable: <why>"); one that answers and refuses is
//! `HostError::Refused` with its own words ("the host did not plan: …",
//! "renamed; not re-routed: …"); a re-route of fewer receivers than asked
//! carries the server's reason (`Rerouted::reason`) — dstack v0.6.275,
//! dstack issue 577. dtray then offers only "Rename only" for a plan it did
//! not get (the page offers the re-route later, `crate::reroute`). Never a
//! re-route the user did not confirm, never one at start.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use dcontroller_api as api;
use dstack_far::rename::{Host, HostError, Rerouted};
use serde::Serialize;
use tracing::{info, warn};

/// The connect wait for the server on loopback: it runs or it does not.
pub const CONNECT_WAIT: Duration = Duration::from_secs(2);
/// The whole ask's wait. The sender gives a request up 20 s after its first
/// ask (`dstack_far::rename::ASK_TIMEOUT_NS`) and the bridge's own checks
/// and rename take ~2 s of it (the name's mDNS check waits 2 s). The
/// server sends nothing of a re-route past its own, shorter limit
/// (`crate::reroute::FAR_RUN_LIMIT`), so a late answer never hides a move.
pub const ASK_WAIT: Duration = Duration::from_secs(15);
const _: () = assert!(crate::reroute::FAR_RUN_LIMIT.as_secs() < ASK_WAIT.as_secs());

/// The server's address for a request from this box: `bind`, a wildcard
/// bind asked on loopback.
pub fn server_url(bind: SocketAddr) -> String {
    let ip = match bind.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!("http://{}", SocketAddr::new(ip, bind.port()))
}

/// A transport error in words: the kind and its cause ("Network Error"
/// alone says nothing).
fn transport(t: &ureq::Transport) -> String {
    let cause = std::error::Error::source(t).map(|s| format!(": {s}"));
    format!(
        "{}{}{}",
        t.kind(),
        t.message().map_or_else(String::new, |m| format!(": {m}")),
        cause.unwrap_or_default()
    )
}

/// Whether a transport error came after the connection was made: a read
/// that timed out, or a connection the server closed or reset with no
/// answer (ureq 2 reads that as `ConnectionAborted` "Unexpected EOF"); a
/// refused or failed connect is `ConnectionFailed`, a name not found `Dns`.
fn connected(t: &ureq::Transport) -> bool {
    std::error::Error::source(t)
        .and_then(|s| s.downcast_ref::<std::io::Error>())
        .is_some_and(|e| {
            matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionReset
            )
        })
}

/// The most of an error answer's body a reason carries.
const BODY_WORDS: usize = 200;

/// The host of `sender`'s bridge: the dcontroller server at `base`.
pub struct ServerHost {
    agent: ureq::Agent,
    base: String,
    sender: String,
}

impl ServerHost {
    /// The host for `sender`, asking the server bound at `bind`.
    pub fn new(bind: SocketAddr, sender: &str) -> ServerHost {
        ServerHost::with_wait(bind, sender, ASK_WAIT)
    }

    /// As [`ServerHost::new`], each ask waiting `wait` for its answer.
    fn with_wait(bind: SocketAddr, sender: &str, wait: Duration) -> ServerHost {
        ServerHost {
            // A fresh connection per ask: a pooled one the server reset
            // fails before anything is sent, which is no answer withheld.
            agent: ureq::AgentBuilder::new()
                .timeout_connect(CONNECT_WAIT)
                .timeout(wait)
                .max_idle_connections(0)
                .build(),
            base: server_url(bind),
            sender: sender.to_owned(),
        }
    }

    /// Posts `body` to `/api/far/<what>`: the server's answer, or why
    /// there is none (dstack issue 577): `Down` only when the server was
    /// not reached (no connection made, no name, nothing sent); one that
    /// took the request and then gave no answer in time or closed, an
    /// answer that refuses, an HTTP error or one that does not read is
    /// `Refused`.
    fn ask(
        &self,
        what: &str,
        body: &impl Serialize,
    ) -> Result<api::RenameReply<Vec<String>>, HostError> {
        let url = format!("{}/api/far/{what}", self.base);
        // Nothing was sent: no server was reached.
        let json = serde_json::to_string(body)
            .map_err(|e| HostError::Down(format!("the request does not serialize: {e}")))?;
        let at = &self.base;
        let res = match self
            .agent
            .post(&url)
            .set("content-type", "application/json")
            .send_string(&json)
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                // Reached: its own words (a 4xx says what it did not take).
                let words: String = r
                    .into_string()
                    .unwrap_or_default()
                    .chars()
                    .take(BODY_WORDS)
                    .collect();
                let words = if words.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {}", words.trim())
                };
                return Err(HostError::Refused(format!(
                    "the dcontroller server at {at} answered HTTP {code}{words}"
                )));
            }
            // Reached, but no answer in time: the re-route may have run
            // in part; never "unreachable".
            Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::Io && connected(&t) => {
                // A re-route may have run in part: Changes says.
                let see = if what == "reroute" {
                    ": see its Changes"
                } else {
                    ""
                };
                return Err(HostError::Refused(format!(
                    "the dcontroller server at {at} gave no answer ({}){see}",
                    transport(&t)
                )));
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(HostError::Down(format!(
                    "the dcontroller server at {at}: {}",
                    transport(&t)
                )));
            }
        };
        let text = res.into_string().map_err(|e| {
            HostError::Refused(format!("the dcontroller server's answer not read: {e}"))
        })?;
        let reply: api::RenameReply<Vec<String>> = serde_json::from_str(&text).map_err(|e| {
            HostError::Refused(format!(
                "the dcontroller server's answer does not parse: {e}"
            ))
        })?;
        if reply.ok {
            Ok(reply)
        } else {
            Err(HostError::Refused(reply.message))
        }
    }

    fn logged<T: std::fmt::Debug>(
        &self,
        what: &str,
        old: &str,
        new: &str,
        r: Result<T, HostError>,
    ) -> Result<T, HostError> {
        match &r {
            Ok(v) => {
                info!(sender = %self.sender, %old, %new, answer = ?v, "far bridge: the host's {what}");
            }
            Err(HostError::Down(why)) => {
                warn!(sender = %self.sender, %old, %new, %why, "far bridge: the host's {what}: the server not reached");
            }
            Err(HostError::Refused(why)) => {
                warn!(sender = %self.sender, %old, %new, %why, "far bridge: the host's {what}: refused");
            }
        }
        r
    }
}

impl Host for ServerHost {
    fn plan(&self, old: &str, new: &str) -> Result<Vec<String>, HostError> {
        info!(sender = %self.sender, %old, %new, "far bridge: the sender asks a rename's plan");
        let req = api::FarPlan {
            sender: self.sender.clone(),
            old: old.to_owned(),
            new: new.to_owned(),
        };
        let r = self
            .ask("plan", &req)
            .map(|reply| reply.value.unwrap_or_default());
        self.logged("plan", old, new, r)
    }

    fn reroute(&self, old: &str, new: &str, receivers: &[String]) -> Result<Rerouted, HostError> {
        info!(sender = %self.sender, %old, %new, ?receivers, "far bridge: renamed; the sender asks the re-route");
        let req = api::FarReroute {
            sender: self.sender.clone(),
            old: old.to_owned(),
            new: new.to_owned(),
            receivers: receivers.to_vec(),
        };
        // Fewer than asked come with the server's reason.
        let r = self.ask("reroute", &req).map(|reply| Rerouted {
            receivers: reply.value.unwrap_or_default(),
            reason: (!reply.message.is_empty()).then_some(reply.message),
        });
        self.logged("re-route", old, new, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn the_server_is_asked_where_it_binds_a_wildcard_on_loopback() {
        assert_eq!(
            server_url("127.0.0.1:18080".parse().unwrap()),
            "http://127.0.0.1:18080"
        );
        assert_eq!(
            server_url("0.0.0.0:8080".parse().unwrap()),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            server_url("[::]:8080".parse().unwrap()),
            "http://[::1]:8080"
        );
        assert_eq!(
            server_url("100.64.0.9:8080".parse().unwrap()),
            "http://100.64.0.9:8080"
        );
    }

    #[test]
    fn a_server_that_does_not_run_is_an_error_naming_it() {
        // A port nothing listens on.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = free.local_addr().unwrap();
        drop(free);
        let e = ServerHost::new(bind, "nb")
            .plan("nb-bridge", "nb-studio")
            .unwrap_err();
        let HostError::Down(e) = e else {
            panic!("{e:?}")
        };
        assert!(
            e.starts_with(&format!("the dcontroller server at http://{bind}: ")),
            "{e}"
        );
    }

    /// A server on loopback that answers each request in turn with
    /// `(status, body)`, and gives back what it was asked.
    fn answering(
        answers: Vec<(u16, &'static str)>,
    ) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = server.local_addr().unwrap();
        let seen = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, answer) in answers {
                let (mut c, _) = server.accept().unwrap();
                let mut buf = vec![0u8; 4096];
                let mut got = String::new();
                while !got.contains("\r\n\r\n") || !got.trim_end().ends_with('}') {
                    let n = c.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    got.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                asked.push(got);
                let body = answer.as_bytes();
                write!(
                    c,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                c.write_all(body).unwrap();
            }
            asked
        });
        (bind, seen)
    }

    #[test]
    fn a_server_that_answers_and_refuses_is_refused_never_down() {
        let (bind, seen) = answering(vec![
            (
                200,
                r#"{"ok":false,"message":"a name two boxes answer to: nb-studio","value":null}"#,
            ),
            (
                200,
                r#"{"ok":false,"message":"the receivers on nb-bridge changed since the plan (0 now, 1 planned): nothing re-routed","value":null}"#,
            ),
            (
                422,
                "Failed to deserialize the JSON body into the target type: missing field `old`",
            ),
        ]);
        let host = ServerHost::new(bind, "nb");
        assert_eq!(
            host.plan("nb-bridge", "nb-studio"),
            Err(HostError::Refused(
                "a name two boxes answer to: nb-studio".into()
            ))
        );
        assert_eq!(
            host.reroute("nb-bridge", "nb-studio", &["mixer 1 · In 1".to_owned()]),
            Err(HostError::Refused(
                "the receivers on nb-bridge changed since the plan (0 now, 1 planned): nothing re-routed".into()
            ))
        );
        // A server error is an answer too: reached, its words kept.
        let e = host.plan("nb-bridge", "nb-studio").unwrap_err();
        assert!(
            matches!(&e, HostError::Refused(why)
                if why.contains("HTTP 422") && why.contains("missing field `old`")),
            "{e:?}"
        );
        seen.join().unwrap();
    }

    #[test]
    fn a_server_that_takes_the_ask_and_does_not_answer_in_time_was_reached() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = server.local_addr().unwrap();
        let held = std::thread::spawn(move || {
            let (c, _) = server.accept().unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            drop(c);
        });
        let e = ServerHost::with_wait(bind, "nb", Duration::from_millis(300))
            .reroute("nb-bridge", "nb-studio", &["mixer 1 · In 1".to_owned()])
            .unwrap_err();
        assert!(
            matches!(&e, HostError::Refused(why) if why.contains("gave no answer") && why.ends_with("see its Changes")),
            "{e:?}"
        );
        held.join().unwrap();
    }

    #[test]
    fn a_server_that_reads_the_ask_and_closes_was_reached() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = server.local_addr().unwrap();
        let closed = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut buf = vec![0u8; 4096];
            let mut got = String::new();
            while !got.trim_end().ends_with('}') {
                let n = c.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            drop(c);
        });
        let e = ServerHost::new(bind, "nb")
            .plan("nb-bridge", "nb-studio")
            .unwrap_err();
        // A plan changes nothing: no "see its Changes".
        assert!(
            matches!(&e, HostError::Refused(why) if why.contains("gave no answer") && !why.contains("Changes")),
            "{e:?}"
        );
        closed.join().unwrap();
    }

    #[test]
    fn a_partial_re_route_comes_back_with_its_reason() {
        let (bind, seen) = answering(vec![
            (
                200,
                r#"{"ok":true,"message":"re-routed 1 of 2 receiver(s) from nb-bridge to nb-studio; not: mixer 2 · In 2 (no reply)","value":["mixer 1 · In 1"]}"#,
            ),
            (
                200,
                r#"{"ok":true,"message":"","value":["mixer 1 · In 1","mixer 2 · In 2"]}"#,
            ),
        ]);
        let host = ServerHost::new(bind, "nb");
        let both = ["mixer 1 · In 1".to_owned(), "mixer 2 · In 2".to_owned()];
        assert_eq!(
            host.reroute("nb-bridge", "nb-studio", &both),
            Ok(Rerouted {
                receivers: vec!["mixer 1 · In 1".into()],
                reason: Some(
                    "re-routed 1 of 2 receiver(s) from nb-bridge to nb-studio; not: mixer 2 · In 2 (no reply)".into()
                ),
            })
        );
        // All of them: nothing to say.
        assert_eq!(
            host.reroute("nb-bridge", "nb-studio", &both),
            Ok(Rerouted::all(both.to_vec()))
        );
        seen.join().unwrap();
    }

    #[test]
    fn the_host_posts_the_senders_plan_and_reroute_and_takes_the_answer() {
        let (bind, seen) = answering(vec![
            (
                200,
                r#"{"ok":true,"message":"","value":["mixer 1 · In 1"]}"#,
            ),
            (
                200,
                r#"{"ok":false,"message":"the receivers on nb-bridge changed since the plan (0 now, 1 planned): nothing re-routed","value":null}"#,
            ),
        ]);
        let host = ServerHost::new(bind, "nb");
        assert_eq!(
            host.plan("nb-bridge", "nb-studio").unwrap(),
            ["mixer 1 · In 1"]
        );
        let e = host
            .reroute("nb-bridge", "nb-studio", &["mixer 1 · In 1".to_owned()])
            .unwrap_err();
        assert!(format!("{e:?}").contains("changed since the plan"), "{e:?}");
        let asked = seen.join().unwrap();
        assert!(asked[0].starts_with("POST /api/far/plan "), "{}", asked[0]);
        assert!(
            asked[0].ends_with(r#"{"sender":"nb","old":"nb-bridge","new":"nb-studio"}"#),
            "{}",
            asked[0]
        );
        assert!(
            asked[1].starts_with("POST /api/far/reroute "),
            "{}",
            asked[1]
        );
        assert!(
            asked[1].ends_with(
                r#"{"sender":"nb","old":"nb-bridge","new":"nb-studio","receivers":["mixer 1 · In 1"]}"#
            ),
            "{}",
            asked[1]
        );
    }
}
