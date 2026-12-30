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

/// The Dante interface's name, address and netmask.
pub type Leg<'a> = (&'a str, Ipv4Addr, Ipv4Addr);

/// The interface to ask `target` from: the default route's, when `target`
/// is another PC in the Dante interface's own network. `None`: as the
/// kernel sends it.
pub fn way(target: Ipv4Addr, leg: Option<Leg<'_>>, default: Option<&str>) -> Option<String> {
    let (name, own, mask) = leg?;
    let net = |ip: Ipv4Addr| u32::from(ip) & u32::from(mask);
    let on_the_leg = target != own && net(target) == net(own);
    default
        .filter(|d| on_the_leg && *d != name)
        .map(str::to_owned)
}

/// [`way`] with this box's networks as they are now; `leg`: the config's
/// Dante interface.
pub fn way_now(target: SocketAddr, leg: Option<&str>) -> Option<String> {
    let (IpAddr::V4(target), Some(name)) = (target.ip(), leg) else {
        return None;
    };
    let own = crate::dante::interface_ipv4(name).ok()?;
    let mask = crate::dante::interface_netmask(name, own)?;
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    let default = crate::switches::default_route_iface(&table);
    way(target, Some((name, own, mask)), default.as_deref())
}

/// One request as [`super::send`] sends it, from the interface `iface` to
/// `at`; `host`: the service's id. No answer is said in the same words.
pub fn send(
    iface: &str,
    at: SocketAddr,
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

async fn connect(iface: &str, at: SocketAddr) -> std::io::Result<tokio::net::TcpStream> {
    let socket = match at {
        SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
        SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
    };
    socket.bind_device(Some(iface.as_bytes()))?;
    socket.connect(at).await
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
    let etag = got.headers().get("ETag").and_then(|v| v.to_str().ok());
    let etag = etag.map(str::to_owned);
    let body = Limited::new(got.into_body(), MOST).collect().await;
    conn.abort();
    let body = body.map_err(|e| format!("answer not read: {e}"))?;
    let body = String::from_utf8_lossy(&body.to_bytes()).into_owned();
    Ok(Answer { code, etag, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 0);

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn only_another_pc_on_the_dante_network_is_asked_over_the_lan() {
        // companion-pp: the LAN on enp2s0, Dante on its VLAN.
        let leg = Some(("enp2s0.70", ip("10.77.7.52"), MASK));
        let lan = Some("enp2s0");
        assert_eq!(way(ip("10.77.7.50"), leg, lan).as_deref(), lan, "dsg");
        for other in ["10.77.8.202", "10.77.9.61", "100.82.64.27", "127.0.0.1"] {
            assert_eq!(way(ip(other), leg, lan), None, "{other}");
        }
        assert_eq!(way(ip("10.77.7.52"), leg, lan), None, "this box itself");
        // A box with one network, with no way out, with no Dante.
        assert_eq!(way(ip("10.77.7.50"), leg, Some("enp2s0.70")), None);
        assert_eq!(way(ip("10.77.7.50"), leg, None), None);
        assert_eq!(way(ip("10.77.7.50"), None, lan), None);
    }

    #[test]
    fn no_answer_reads_as_it_does_from_every_other_service() {
        let ask = |iface: &str, at: SocketAddr| {
            let wait = Duration::from_millis(200);
            send(iface, at, ("GET", "x", "/api/status"), wait, &[], None).unwrap_err()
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
