use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, UdpSocket};

use hickory_resolver::config::{ConnectionConfig, NameServerConfig, ResolverConfig, ResolverOpts};
use hickory_resolver::proto::op::{Message, ResponseCode};
use hickory_resolver::proto::rr::rdata::PTR;
use hickory_resolver::proto::rr::{Name, Record};

use super::*;

fn page_on(on: &str, url: &str) -> api::Page {
    api::Page {
        on: on.into(),
        url: url.into(),
        ..api::Page::default()
    }
}

/// The page of a service the config does not name.
fn found_on(on: &str, local: &[String]) -> api::Page {
    api::Page {
        local: local.to_vec(),
        ..page_on(on, "")
    }
}

#[test]
fn an_address_with_several_names_says_its_machines_own_whatever_their_order() {
    let names = |all: &[&str]| all.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let mut three = names(&["prsnv-lan.lan", "companion-snv.lan", "presenter-snv.lan"]);
    for _ in 0..3 {
        three.rotate_left(1);
        assert_eq!(
            pick(&three, Some("Companion-SNV"), &["presenter-snv.lan"]).as_deref(),
            Some("companion-snv.lan")
        );
        // No machine says its name: the one a service is reached by, then
        // the shortest.
        assert_eq!(
            pick(&three, None, &["presenter-snv.lan"]).as_deref(),
            Some("presenter-snv.lan")
        );
        assert_eq!(pick(&three, None, &[]).as_deref(), Some("prsnv-lan.lan"));
    }
    // The DNS server's own machine talks of itself; an address with none.
    assert_eq!(pick(&names(&["desk", "desk.local"]), None, &[]), None);
    assert_eq!(pick(&[], Some("desk"), &[]), None);
}

#[test]
fn the_config_names_a_box_and_a_web_address() {
    assert_eq!(check(&[]), Ok(()));
    assert_eq!(check(&[page_on("desk", "http://desk.lan:8490/")]), Ok(()));
    assert_eq!(
        check(&[page_on("desk", "https://desk.example.org")]),
        Ok(())
    );
    for (on, url) in [
        (" ", "http://desk.lan/"),
        ("desk", "desk.lan"),
        ("desk", "http://"),
        ("desk", "http:///x"),
        ("desk", "javascript:alert(1)"),
        ("desk", "http://desk.lan/\"x"),
        ("desk", "http://desk.lan/ x"),
    ] {
        assert!(check(&[page_on(on, url)]).is_err(), "{on:?} {url:?}");
        let local = api::Page {
            url: "https://desk.example.org/".into(),
            ..found_on(on, &[url.to_owned()])
        };
        assert!(check(&[local]).is_err(), "{on:?} local {url:?}");
    }
    let local = found_on("desk", &["http://desk.lan/".into()]);
    assert_eq!(check(&[local]), Ok(()), "a page nobody published");
    assert!(check(&[page_on("desk", "")]).is_err(), "no address at all");
}

#[test]
fn every_address_of_the_devices_services_and_nodes_is_known() {
    let d = api::Devices {
        devices: vec![api::Device {
            name: "desk".into(),
            address: "10.0.7.16:4440".into(),
            ..api::Device::default()
        }],
        ..api::Devices::default()
    };
    let service = |id: &str, error: Option<&str>| api::service::Service {
        id: id.into(),
        host: host_of(id).into(),
        error: error.map(Into::into),
        machine: Some(api::service::ServiceMachine {
            name: "cutter".into(),
            addresses: vec!["10.0.9.22".into(), "10.0.7.22".into()],
        }),
        ..api::service::Service::default()
    };
    let services = [
        service("10.0.9.22:8790", None),
        service("cutter.lan:8780", Some("no route")),
    ];
    let video = [api::VideoNode {
        name: "cam".into(),
        host: Some("10.0.9.62".into()),
        ..api::VideoNode::default()
    }];
    let k = Known::of(&d, &services, &video);
    let ips: Vec<String> = k.ips.iter().map(ToString::to_string).collect();
    assert_eq!(ips, ["10.0.7.16", "10.0.7.22", "10.0.9.22", "10.0.9.62"]);
    assert_eq!(k.machines[&"10.0.7.22".parse().unwrap()], "cutter");
    // Only one that answers is asked for its page.
    assert_eq!(k.services, ["10.0.9.22:8790"]);
    assert_eq!(k.used, ["cutter.lan"]);
}

/// What the DNS double says of an address: names, or a refusal's code.
type Said = Arc<RwLock<Result<Vec<&'static str>, ResponseCode>>>;

/// A DNS server on loopback and a resolver that asks only it.
fn dns() -> (Said, TokioResolver) {
    dns_that_refuses(None)
}

/// The same, in trouble whenever it is asked about `refused` (as its
/// reverse zone names it).
fn dns_that_refuses(refused: Option<&'static str>) -> (Said, TokioResolver) {
    let said: Said = Arc::new(RwLock::new(Ok(Vec::new())));
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    let names = Arc::clone(&said);
    std::thread::spawn(move || {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            let ask = Message::from_vec(&buf[..n]).unwrap();
            let q = ask.queries[0].clone();
            let mut a = ask.into_response();
            let asked = q.name().to_ascii();
            match &*names.read().unwrap() {
                _ if refused.is_some_and(|r| asked.starts_with(r)) => {
                    a.metadata.response_code = ResponseCode::ServFail;
                }
                Ok(all) if all.is_empty() => a.metadata.response_code = ResponseCode::NXDomain,
                Ok(all) => {
                    for n in all {
                        let ptr = RData::PTR(PTR(Name::from_ascii(n).unwrap()));
                        a.add_answer(Record::from_rdata(q.name().clone(), 0, ptr));
                    }
                }
                Err(code) => a.metadata.response_code = *code,
            }
            sock.send_to(&a.to_vec().unwrap(), from).unwrap();
        }
    });
    (said, resolver(port))
}

/// A resolver that asks only the server at `port` of loopback, once.
fn resolver(port: u16) -> TokioResolver {
    let mut udp = ConnectionConfig::udp();
    udp.port = port;
    let mut server = NameServerConfig::udp(IpAddr::V4(Ipv4Addr::LOCALHOST));
    server.connections = vec![udp];
    let config = ResolverConfig::from_parts(None, Vec::new(), vec![server]);
    let mut b = TokioResolver::builder_with_config(config, TokioRuntimeProvider::default());
    let opts: &mut ResolverOpts = b.options_mut();
    opts.cache_size = 0;
    opts.attempts = 0;
    opts.timeout = Duration::from_millis(500);
    build(b).unwrap()
}

fn names_of(a: &Addresses, k: &Known) -> Vec<(String, String)> {
    a.now(k).names.into_iter().collect()
}

#[tokio::test]
async fn a_name_is_read_kept_while_the_dns_is_down_and_dropped_when_it_goes() {
    let (said, dns) = dns();
    let ip: Ipv4Addr = "10.0.7.32".parse().unwrap();
    let k = Known {
        ips: [ip].into(),
        ..Known::default()
    };
    let a = Addresses::default();
    let start = Instant::now();
    *said.write().unwrap() = Ok(vec!["MBC.lan."]);
    a.read_names(&dns, &k, start).await.unwrap();
    let named = [("10.0.7.32".to_owned(), "mbc.lan".to_owned())];
    assert_eq!(names_of(&a, &k), named);
    // Not asked again before its time.
    *said.write().unwrap() = Ok(vec!["other.lan."]);
    a.read_names(&dns, &k, start + EVERY / 2).await.unwrap();
    assert_eq!(names_of(&a, &k), named);
    // The DNS in trouble says nothing of the name.
    *said.write().unwrap() = Err(ResponseCode::ServFail);
    a.read_names(&dns, &k, start + EVERY).await.unwrap();
    assert_eq!(names_of(&a, &k), named);
    // Then the new one at the next round, and none when there is none.
    *said.write().unwrap() = Ok(vec!["other.lan."]);
    a.read_names(&dns, &k, start + EVERY + ROUND).await.unwrap();
    assert_eq!(names_of(&a, &k)[0].1, "other.lan");
    *said.write().unwrap() = Ok(Vec::new());
    a.read_names(&dns, &k, start + EVERY * 3).await.unwrap();
    assert_eq!(names_of(&a, &k), []);
    // An address nobody has any more is not said.
    *said.write().unwrap() = Ok(vec!["mbc.lan."]);
    a.read_names(&dns, &k, start + EVERY * 5).await.unwrap();
    assert_eq!(names_of(&a, &k), named);
    assert_eq!(names_of(&a, &Known::default()), []);
}

/// #383: a Dante device on this box binds its own ports, which lie below
/// the system's; one of them must not be a question's just then.
#[tokio::test]
async fn a_question_leaves_from_a_port_the_system_picks() {
    let range = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range").unwrap();
    let ends: Vec<u16> = (range.split_whitespace())
        .map(|p| p.parse().unwrap())
        .collect();
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let dns = resolver(sock.local_addr().unwrap().port());
    let (asked, from) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            let mut a = Message::from_vec(&buf[..n]).unwrap().into_response();
            a.metadata.response_code = ResponseCode::NXDomain;
            sock.send_to(&a.to_vec().unwrap(), from).unwrap();
            asked.send(from.port()).unwrap();
        }
    });
    for n in 1..=40u8 {
        let none = dns.reverse_lookup(Ipv4Addr::new(10, 0, 7, n)).await;
        assert!(none.is_err(), "{none:?}");
        let port = from
            .recv_timeout(Duration::from_secs(5))
            .expect("it was asked");
        assert!((ends[0]..=ends[1]).contains(&port), "{port} of {ends:?}");
    }
}

#[tokio::test]
async fn an_address_the_dns_is_in_trouble_with_leaves_the_others_their_names() {
    let (said, dns) = dns_that_refuses(Some("1.7.0.10."));
    let k = Known {
        ips: ["10.0.7.1", "10.0.7.32"].map(|a| a.parse().unwrap()).into(),
        ..Known::default()
    };
    let a = Addresses::default();
    *said.write().unwrap() = Ok(vec!["mbc.lan."]);
    a.read_names(&dns, &k, Instant::now()).await.unwrap();
    let named = [("10.0.7.32".to_owned(), "mbc.lan".to_owned())];
    assert_eq!(names_of(&a, &k), named);
}

#[tokio::test]
async fn a_dns_server_the_box_learns_of_later_names_its_addresses_without_a_restart() {
    let (said, second) = dns();
    *said.write().unwrap() = Ok(vec!["mbc.lan."]);
    // A server that never answers: a bound port nobody reads.
    let deaf = UdpSocket::bind("127.0.0.1:0").unwrap();
    let first = resolver(deaf.local_addr().unwrap().port());
    let k = Known {
        ips: ["10.0.7.32".parse().unwrap()].into(),
        ..Known::default()
    };
    let a = Addresses::default();
    let now = Instant::now();
    let mut dns = None;
    // The box has no DNS server yet, then one that is gone, then the right
    // one, which stays.
    a.name_round(&mut dns, || Err("no nameservers"), &k, now)
        .await;
    assert!(dns.is_none());
    a.name_round(&mut dns, || Ok::<_, String>(first.clone()), &k, now)
        .await;
    assert!(
        dns.is_none(),
        "a server that does not answer is asked for again"
    );
    assert_eq!(names_of(&a, &k), []);
    a.name_round(&mut dns, || Ok::<_, String>(second.clone()), &k, now)
        .await;
    let named = [("10.0.7.32".to_owned(), "mbc.lan".to_owned())];
    assert_eq!(names_of(&a, &k), named);
    a.name_round(&mut dns, || Err("not asked for"), &k, now + EVERY)
        .await;
    assert!(dns.is_some());
}

/// A web server on loopback that gives every ask `head` and a body.
fn web(head: &'static str) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf);
            let _ = write!(
                c,
                "HTTP/1.1 {head}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            );
        }
    });
    at
}

#[test]
fn a_service_that_answers_with_a_web_page_has_one_unless_the_config_names_it() {
    let ui = web("200 OK\r\nContent-Type: text/html; charset=utf-8").to_string();
    let api_only = web("200 OK\r\nContent-Type: application/json").to_string();
    let none = web("404 Not Found\r\nContent-Type: text/html").to_string();
    let gone = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let k = Known {
        services: [&ui, &api_only, &none, &gone].map(Clone::clone).to_vec(),
        ..Known::default()
    };
    let desk = page_on("desk", "http://desk.lan:8490/");
    let a = Addresses::new(vec![desk.clone()]);
    let now = Instant::now();
    a.read_pages(&crate::noanswer::agent().build(), &k, now);
    let at = [format!("http://{ui}/")];
    let own = found_on(&ui, &at);
    assert_eq!(a.now(&k).pages, [desk.clone(), own]);
    // One that did not answer is asked again at the next round, the others
    // only in their time.
    assert!(!a.found().pages.contains_key(&gone));
    assert!(a.found().pages.contains_key(&none));
    // One the page's list has no more has no page.
    assert_eq!(a.now(&Known::default()).pages, [desk]);
    // The config names its published address: it keeps its own beside it.
    let named = page_on(&ui, "https://ui.example.org/");
    let b = Addresses::new(vec![named.clone()]);
    assert_eq!(b.now(&k).pages, std::slice::from_ref(&named));
    b.read_pages(&crate::noanswer::agent().build(), &k, now);
    let both = api::Page {
        local: at.to_vec(),
        ..named
    };
    assert_eq!(b.now(&k).pages, [both]);
}

/// `a` as if the DNS had said `names` of `ip`.
fn say(a: &Addresses, ip: &str, names: &[&str]) {
    let got = names.iter().map(|n| (*n).to_owned()).collect();
    let at = Instant::now();
    (a.found_mut().names).insert(ip.parse().unwrap(), Read { at, got });
}

#[test]
fn a_page_is_said_by_each_way_it_answers_the_name_first() {
    let ui = web("200 OK\r\nContent-Type: text/html");
    let port = ui.port();
    let agent = crate::noanswer::agent().build();
    let a = Addresses::default();
    let k = |id: String| Known {
        ips: [Ipv4Addr::LOCALHOST].into(),
        services: vec![id],
        ..Known::default()
    };
    let by_ip = k(ui.to_string());
    let start = Instant::now();
    let both = [
        format!("http://localhost.:{port}/"),
        format!("http://127.0.0.1:{port}/"),
    ];
    // `localhost.` is a name with a dot that is loopback everywhere.
    say(&a, "127.0.0.1", &["localhost."]);
    a.read_pages(&agent, &by_ip, start);
    assert_eq!(a.now(&by_ip).pages[0].local, both);
    // A service the config reaches by its name: its address too.
    let by_name = k(format!("localhost.:{port}"));
    a.read_pages(&agent, &by_name, start);
    assert_eq!(a.now(&by_name).pages[0].local, both);
    // A name that leads nowhere: its address alone.
    let b = Addresses::default();
    say(&b, "127.0.0.1", &["nobody.invalid"]);
    b.read_pages(&agent, &by_ip, start);
    assert_eq!(b.now(&by_ip).pages[0].local, both[1..]);
    // One that led there before the DNS went down stays.
    let was = vec![format!("http://nobody.invalid:{port}/"), both[1].clone()];
    let (id, got) = (ui.to_string(), was.clone());
    (b.found_mut().pages).insert(id, Read { at: start, got });
    b.read_pages(&agent, &by_ip, start + EVERY);
    assert_eq!(b.now(&by_ip).pages[0].local, was);
}

/// A page may answer its address and not its name (fohmixer's, SNV
/// 25.12.2026): what the config says is said as it stands.
#[test]
fn the_ways_the_config_names_are_said_as_it_names_them() {
    let ui = web("200 OK\r\nContent-Type: text/html").to_string();
    let k = Known {
        ips: [Ipv4Addr::LOCALHOST].into(),
        services: vec![ui.clone()],
        ..Known::default()
    };
    let named = api::Page {
        local: vec!["https://10.0.7.30/".into()],
        ..page_on(&ui, "https://desk.example.org/")
    };
    let a = Addresses::new(vec![named.clone()]);
    say(&a, "10.0.7.30", &["desk.lan"]);
    a.read_pages(&crate::noanswer::agent().build(), &k, Instant::now());
    assert_eq!(a.now(&k).pages, [named]);
}
