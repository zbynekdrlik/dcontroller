//! A rig service of a PC that has only the Dante network (dsg at Poprad,
//! #456). This box is connected to that network too, so a request would
//! leave on its Dante interface, where nothing but Dante goes (the owner's
//! rule of 18.12.2026, dstack issue 732): it is sent from the LAN's
//! interface, over the router. An address to send from is not enough, the
//! kernel picks the way by where the target is.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;

use super::Answer;
use crate::noanswer::CONNECT_WAIT;

/// The most of an answer that is read, bytes (as `ureq` does).
const MOST: usize = 10 * 1024 * 1024;

/// The interface to ask `target` from: the default route's, when the kernel
/// would send to it `from` the address `own` of the Dante interface `leg`.
/// `None`: as the kernel sends it (at SNV its routes know the LAN's way to
/// the Dante network already).
pub fn way(
    target: Ipv4Addr,
    from: Ipv4Addr,
    (leg, own): (&str, Ipv4Addr),
    default: Option<&str>,
) -> Option<String> {
    let on_the_leg = from == own && target != own;
    default
        .filter(|d| on_the_leg && *d != leg)
        .map(str::to_owned)
}

/// The address the kernel sends to `target` from: a connected UDP socket
/// says it, and sends nothing.
fn sent_from(target: Ipv4Addr) -> std::io::Result<IpAddr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.connect((target, 9))?;
    Ok(s.local_addr()?.ip())
}

/// [`way`] with this box's networks as they are now; `leg`: the config's
/// Dante interface.
pub fn way_now(target: SocketAddr, leg: Option<&str>) -> Option<String> {
    let (IpAddr::V4(target), Some(name)) = (target.ip(), leg) else {
        return None;
    };
    let own = crate::dante::interface_ipv4(name).ok()?;
    let IpAddr::V4(from) = sent_from(target).ok()? else {
        return None;
    };
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    let default = crate::switches::default_route_iface(&table);
    way(target, from, (name, own), default.as_deref())
}

/// One request as [`super::send`] sends it, from the interface `iface` to
/// the first of `at` that takes it; `host`: the service's id. No answer is
/// said in the same words.
pub fn send(
    iface: &str,
    at: &[SocketAddr],
    (method, host, path): (&str, &str, &str),
    wait: Duration,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<Answer, String> {
    let mut req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("Host", host)
        .header("User-Agent", super::user_agent());
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    if body.is_some() {
        req = req.header("Content-Type", "application/json");
    }
    let body = Full::new(Bytes::from(body.unwrap_or_default().to_owned()));
    let req = req.body(body).map_err(|e| lost(&e))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| lost(&e))?;
    rt.block_on(async {
        let stream = tokio::time::timeout(CONNECT_WAIT, connect(iface, at))
            .await
            .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
            .map_err(|e| {
                let kind = ureq::ErrorKind::ConnectionFailed;
                format!("{kind}: Connect error: {e}")
            })?;
        tokio::time::timeout(wait, exchange(stream, req))
            .await
            .unwrap_or_else(|_| Err(lost(&"timed out reading response")))
    })
}

/// The words of a request that went out and has no answer.
fn lost(e: &dyn std::fmt::Display) -> String {
    format!("{}: {e}", ureq::ErrorKind::Io)
}

async fn connect(iface: &str, at: &[SocketAddr]) -> std::io::Result<tokio::net::TcpStream> {
    let mut last = std::io::ErrorKind::AddrNotAvailable.into();
    for &at in at {
        let socket = match at {
            SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
            SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
        };
        socket.bind_device(Some(iface.as_bytes()))?;
        match socket.connect(at).await {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn exchange(
    stream: tokio::net::TcpStream,
    req: hyper::Request<Full<Bytes>>,
) -> Result<Answer, String> {
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| lost(&e))?;
    let conn = tokio::spawn(conn);
    let got = sender.send_request(req).await.map_err(|e| lost(&e))?;
    let code = got.status().as_u16();
    let said = |name: &str| {
        let v = got.headers().get(name)?;
        v.to_str().ok().map(str::to_owned)
    };
    let (etag, content_type) = (said("ETag"), said("Content-Type"));
    let body = Limited::new(got.into_body(), MOST).collect().await;
    conn.abort();
    let body = body.map_err(|e| format!("answer not read: {e}"))?;
    let body = String::from_utf8_lossy(&body.to_bytes()).into_owned();
    Ok(Answer {
        code,
        etag,
        content_type,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn only_what_would_leave_on_the_dante_interface_is_asked_over_the_lan() {
        // companion-pp: the LAN on enp2s0, Dante on its VLAN.
        let (own, lan) = (ip("10.77.7.52"), Some("enp2s0"));
        let leg = ("enp2s0.70", own);
        let dsg = ip("10.77.7.50");
        assert_eq!(way(dsg, own, leg, lan).as_deref(), lan);
        // From its LAN address: the rig's own network, or a box whose
        // routes take the LAN to the Dante network already.
        assert_eq!(way(ip("10.77.8.202"), ip("10.77.8.205"), leg, lan), None);
        assert_eq!(way(dsg, ip("10.77.8.205"), leg, lan), None);
        assert_eq!(way(own, own, leg, lan), None, "this box itself");
        // A box with one network, and one with no way out.
        assert_eq!(way(dsg, own, leg, Some("enp2s0.70")), None);
        assert_eq!(way(dsg, own, leg, None), None);
    }

    #[test]
    fn the_box_it_runs_on_says_which_way_it_sends() {
        let table = std::fs::read_to_string("/proc/net/route").unwrap();
        let default = crate::switches::default_route_iface(&table);
        assert!(default.is_some(), "a box with a way out");
        // `lo` as the Dante interface: another address on it leaves there.
        let at = |s: &str| s.parse::<SocketAddr>().unwrap();
        assert_eq!(way_now(at("127.0.0.2:80"), Some("lo")), default);
        assert_eq!(way_now(at("127.0.0.1:80"), Some("lo")), None, "itself");
        assert_eq!(way_now(at("127.0.0.2:80"), None), None);
        let services = super::super::Services::new(&[]).with_dante_on(Some("lo".into()));
        assert_eq!((services.way)(at("127.0.0.2:80")), default);
        assert_eq!(way_now(at("127.0.0.2:80"), Some("no-such")), None);
    }

    #[test]
    fn an_answer_cut_short_is_none_and_a_second_address_is_tried() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let there = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for (c, body) in l.incoming().zip(["whole", "wh"]) {
                let mut c = c.unwrap();
                let mut asked = [0; 1024];
                let _ = std::io::Read::read(&mut c, &mut asked);
                let head = "HTTP/1.1 200 OK\r\nETag: \"r1\"\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\n";
                let _ = std::io::Write::write_all(&mut c, format!("{head}{body}").as_bytes());
            }
        });
        let free = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let ask = || {
            let wait = Duration::from_secs(2);
            let what = ("GET", "x", "/api/config");
            send("lo", &[free, there], what, wait, &[], None)
        };
        let whole = Answer {
            code: 200,
            etag: Some("\"r1\"".into()),
            content_type: Some("text/html".into()),
            body: "whole".into(),
        };
        assert_eq!(ask(), Ok(whole));
        let cut = ask().unwrap_err();
        assert!(cut.starts_with("answer not read: "), "{cut}");
    }

    #[test]
    fn no_answer_reads_as_it_does_from_every_other_service() {
        let ask = |iface: &str, at: SocketAddr| {
            let wait = Duration::from_millis(200);
            send(iface, &[at], ("GET", "x", "/api/status"), wait, &[], None).unwrap_err()
        };
        // A port nobody holds: a program that is down, not a PC.
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let free = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let refused = ask("lo", free);
        assert!(refused.starts_with("Connection Failed"), "{refused}");
        assert!(refused.contains("(os error 111)"), "{refused}");
        // Connected, and no answer comes: it may have been taken.
        let silent = ask("lo", held.local_addr().unwrap());
        assert!(silent.starts_with("Network Error"), "{silent}");
        assert!(!mcontrol_api::service::no_host(&silent), "{silent}");
        // The interface is the one named, not the kernel's choice.
        let nowhere = ask("no-such-lan", held.local_addr().unwrap());
        assert!(nowhere.contains("(os error 19)"), "{nowhere}");
    }
}
