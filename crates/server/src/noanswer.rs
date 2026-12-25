//! Why an HTTP ask got no answer, in the words every reader keeps and the
//! page judges ([`dcontroller_api::service::no_host`]): one wording, so a
//! switched-off PC reads the same whoever asks (#345). And how long an ask
//! waits for it ([`agent`]).

use std::time::Duration;

/// How long an ask waits for the connection. ureq has a wait of its own for
/// it, 30 s by default, that no `timeout` shortens: a box whose packets are
/// dropped held a reader that long at every ask (#259). Longer than the
/// kernel takes to say that nobody is at an address (three asks a second
/// apart, 3.06-3.11 s measured at SNV): that word tells a PC that is off
/// from a program that is down (#345).
pub const CONNECT_WAIT: Duration = Duration::from_secs(4);

/// The builder every reader's HTTP client starts from.
pub fn agent() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().timeout_connect(CONNECT_WAIT)
}

/// `t` in words: its kind, message and the cause under it ("Network Error"
/// alone says nothing), without the URL (the caller names what it asked).
pub fn words(t: &ureq::Transport) -> String {
    format!(
        "{}{}{}",
        t.kind(),
        t.message().map_or_else(String::new, |m| format!(": {m}")),
        std::error::Error::source(t).map_or_else(String::new, |c| format!(": {c}"))
    )
}

/// An address of this machine that answers no connection, as a box whose
/// packets are dropped (#259): a listener whose queue is full. It does while
/// the second value lives.
#[cfg(test)]
pub fn black_hole() -> (std::net::SocketAddr, impl Drop) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    let mut held = Vec::new();
    while let Ok(c) =
        std::net::TcpStream::connect_timeout(&at, std::time::Duration::from_millis(300))
    {
        held.push(c);
        assert!(held.len() < 10_000, "the queue of a listener never fills");
    }
    struct Held(#[allow(dead_code)] (std::net::TcpListener, Vec<std::net::TcpStream>));
    impl Drop for Held {
        fn drop(&mut self) {}
    }
    (at, Held((l, held)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_ask_and_a_silent_one_keep_their_own_words() {
        let agent = agent().timeout(Duration::from_millis(200)).build();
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
    }

    #[test]
    fn an_address_nobody_is_at_reads_as_no_host() {
        // As the kernel says it once nobody answered for the address: the
        // readers' wait for a connection lets it get to that.
        let kernel = std::io::Error::from_raw_os_error(113);
        let t = ureq::Error::from(kernel);
        let ureq::Error::Transport(t) = t else {
            panic!("{t:?}");
        };
        let said = words(&t);
        assert!(dcontroller_api::service::no_host(&said), "{said}");
    }

    /// The video reader's client stood 30 s an ask in the trial of
    /// 25.12.2026: a client with a builder of its own brings that back.
    #[test]
    fn every_http_client_of_the_server_starts_from_the_one_builder() {
        fn own(dir: &std::path::Path, found: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    own(&p, found);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("noanswer.rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    // `ureq::get(…)` and its like bring a client of 30 s too.
                    let own = |s: &str| {
                        s.starts_with(|c: char| c.is_lowercase())
                            || s.starts_with("AgentBuilder")
                            || s.starts_with("Agent::")
                    };
                    if text.split("ureq::").skip(1).any(own) {
                        found.push(p.display().to_string());
                    }
                }
            }
        }
        let mut found = Vec::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        own(&src, &mut found);
        assert_eq!(found, Vec::<String>::new());
    }
}
