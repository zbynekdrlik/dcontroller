//! Why an HTTP ask got no answer, in the words every reader keeps and the
//! page judges ([`dcontroller_api::service::no_host`]).
//!
//! An ask waits 2 s, the kernel looks for a machine that is off for 3 s
//! before it says "No route to host": the same switched-off PC read
//! "connection timed out" on most asks and "No route to host" on some
//! (measured on SNV's box 24.12.2026: 4 of 6 and 2 of 6), so its boxes
//! turned from off to in trouble and back (#345). The kernel's own table of
//! the machines on the LAN says at once which of the two it is.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};

/// `t` in words: its kind, message and the cause under it ("Network Error"
/// alone says nothing), without the URL (the caller names what it asked).
/// A connect that ran out of time while nothing at the address says it is
/// there reads as the kernel words it a second later.
pub fn words(t: &ureq::Transport) -> String {
    let cause = std::error::Error::source(t);
    let late = cause
        .and_then(|s| s.downcast_ref::<std::io::Error>())
        .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut);
    let cause = if t.kind() == ureq::ErrorKind::ConnectionFailed && late && nobody(t) {
        Some(no_route())
    } else {
        cause.map(ToString::to_string)
    };
    format!(
        "{}{}{}",
        t.kind(),
        t.message().map_or_else(String::new, |m| format!(": {m}")),
        cause.map_or_else(String::new, |c| format!(": {c}"))
    )
}

/// The kernel's own words for an address nobody is at.
fn no_route() -> String {
    /// `EHOSTUNREACH`.
    const CODE: i32 = 113;
    std::io::Error::from_raw_os_error(CODE).to_string()
}

/// Whether nothing answers at the address `t` was sent to, by the kernel's
/// table of its LAN neighbours; an address it does not list (another
/// network, this box) is not known to be empty.
fn nobody(t: &ureq::Transport) -> bool {
    let Some(at) = t.url().and_then(|u| {
        let port = u.port_or_known_default()?;
        Some((u.host_str()?.to_owned(), port))
    }) else {
        return false;
    };
    let Ok(table) = std::fs::read_to_string("/proc/net/arp") else {
        return false;
    };
    // A name was just looked up for the ask itself.
    (at.0.as_str(), at.1)
        .to_socket_addrs()
        .is_ok_and(|all| nobody_in(&table, all))
}

/// Every one of `addrs` stands in `table` (`/proc/net/arp`) and none with a
/// hardware address: the kernel asked for it and nobody answered.
fn nobody_in(table: &str, addrs: impl IntoIterator<Item = SocketAddr>) -> bool {
    /// The entry's hardware address is known (`ATF_COM`).
    const KNOWN: u32 = 0x2;
    let empty = |ip: Ipv4Addr| {
        let mut flags = table.lines().skip(1).filter_map(|l| {
            let mut f = l.split_whitespace();
            (f.next()?.parse() == Ok(ip)).then_some(())?;
            u32::from_str_radix(f.nth(1)?.strip_prefix("0x")?, 16).ok()
        });
        let first = flags.next();
        first.is_some_and(|f| f & KNOWN == 0) && flags.all(|f| f & KNOWN == 0)
    };
    let mut addrs = addrs.into_iter().peekable();
    addrs.peek().is_some()
        && addrs.all(|a| match a.ip() {
            IpAddr::V4(ip) => empty(ip),
            IpAddr::V6(_) => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// As SNV's box had it with the FOH notebook off (24.12.2026).
    const TABLE: &str = "\
IP address       HW type     Flags       HW address            Mask     Device
10.77.9.63       0x1         0x2         68:1d:ef:55:32:7d     *        enp38s0
10.77.9.197      0x1         0x0         00:00:00:00:00:00     *        enp38s0
10.77.9.1        0x1         0x6         4c:5e:0c:00:00:01     *        enp38s0
10.77.9.70       0x1         0x0         00:00:00:00:00:00     *        wlp2s0
10.77.9.70       0x1         0x2         68:1d:ef:55:32:70     *        enp38s0
";

    #[test]
    fn an_address_the_kernel_asked_for_in_vain_is_empty() {
        let nobody = |all: &[&str]| {
            let all: Vec<SocketAddr> = all.iter().map(|a| a.parse().unwrap()).collect();
            nobody_in(TABLE, all)
        };
        assert!(nobody(&["10.77.9.197:8771"]));
        // There, and only the service down or slow.
        assert!(!nobody(&["10.77.9.63:8896"]));
        assert!(!nobody(&["10.77.9.1:80"]));
        // Known on one of two networks.
        assert!(!nobody(&["10.77.9.70:80"]));
        // Not listed: another network, or this box itself.
        assert!(!nobody(&["10.77.8.202:8790"]));
        assert!(!nobody(&["10.77.9.19:80"]));
        // A name with two addresses, one of them there.
        assert!(!nobody(&["10.77.9.197:80", "10.77.9.63:80"]));
        assert!(!nobody(&["10.77.9.197:80", "[fe80::1]:80"]));
        assert!(!nobody(&[]));
        assert!(!nobody_in("", ["10.77.9.197:80".parse().unwrap()]));
    }

    #[test]
    fn a_refused_ask_and_a_silent_one_keep_their_own_words() {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(200))
            .build();
        let said = |url: &str| match agent.get(url).call() {
            Err(ureq::Error::Transport(t)) => words(&t),
            other => panic!("{other:?}"),
        };
        // A port nobody holds: bound once, then let go.
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let refused = said(&format!("http://127.0.0.1:{port}/"));
        assert!(refused.contains("(os error 111)"), "{refused}");
        // Connected, and no answer comes.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let silent = said(&format!("http://{}/", l.local_addr().unwrap()));
        assert!(!dcontroller_api::service::no_host(&silent), "{silent}");
        // The one rule the page asks reads the kernel's own words.
        assert!(dcontroller_api::service::no_host(&no_route()));
    }
}
