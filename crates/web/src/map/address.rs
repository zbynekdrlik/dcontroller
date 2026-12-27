//! How a box of the Map is reached (#345, owner 25.12.2026: "nazov pc nie
//! je jasne ci to je .lan alebo nieco ine", "chybaju url ako sa dostat na
//! jednotlive sluzby"): under a PC's name the name it answers to and its
//! addresses, on a service's row its web page. Pure.
//!
//! A link is a page's published address only (owner, 25.12.2026: "vsade
//! pouzviame predsa nieco.newlevel.media"). The ways to it inside the rig's
//! own network ([`ways`]) are for the rare time the published names fail:
//! the chosen box's closed "Details" says them.

use dcontroller_api::{Addresses, Devices, Page};

use super::machines::part_name;
use super::machines::rows::lead_of;
use super::views::{machine_of, rows_of};
use super::{Graph, NodeKind};

/// What stands behind each host the rig's pages are at (#385): the host as
/// a page's address says it, with its port when the address does, and the
/// page's box.
pub fn sites(a: &Addresses) -> Vec<(String, String)> {
    let host = |url: &str| {
        let bare = url.split_once("://").map_or(url, |(_, r)| r);
        bare.split('/').next().unwrap_or(bare).to_ascii_lowercase()
    };
    a.pages
        .iter()
        .flat_map(|p| p.ways().map(|w| (host(w), p.on.clone())))
        .collect()
}

/// `g` with each box's address and pages.
pub fn with(g: &mut Graph, d: &Devices, a: &Addresses) {
    let page = |on: &str| -> Vec<Page> {
        a.pages
            .iter()
            .filter(|p| p.on.eq_ignore_ascii_case(on))
            .cloned()
            .collect()
    };
    for i in 0..g.nodes.len() {
        let machine = machine_of(g, i).map(|m| g.nodes[m].name.clone());
        let n = &g.nodes[i];
        // A display's address is its service's word (#385).
        if n.kind == NodeKind::Screen {
            continue;
        }
        let (at, pages) = match (n.kind, &machine) {
            (NodeKind::Machine, _) => {
                let (hosts, dante) = n.lines[0]
                    .split_once("Dante ")
                    .unwrap_or((n.lines[0].as_str(), ""));
                (lines(a, hosts, dante), page(&n.name))
            }
            // A row: the page of the service it is, else of its name, else
            // that of its program: the row it stands under, else the
            // service of its PC whose app its name begins with
            // (`songplayer-snv`: the Audio view has only the device). The
            // name its machine has too is the machine's page, on its head.
            (_, Some(m)) => {
                let name = (!m.eq_ignore_ascii_case(&n.name)).then_some(n.name.as_str());
                let lead = machine_of(g, i)
                    .and_then(|m| lead_of(g, m, i))
                    .and_then(|l| g.nodes[l].service());
                let first = [n.service(), name, lead, program(g, i)]
                    .into_iter()
                    .flatten()
                    .map(page)
                    .find(|p| !p.is_empty());
                (Vec::new(), first.unwrap_or_default())
            }
            (NodeKind::Device, None) => {
                let ip = d
                    .devices
                    .iter()
                    .find(|x| x.name.eq_ignore_ascii_case(&n.name))
                    .map_or("", |x| host(&x.address));
                (lines(a, "", ip), page(&n.name))
            }
            _ => (Vec::new(), page(n.service().unwrap_or(&n.name))),
        };
        let n = &mut g.nodes[i];
        (n.title, n.at) = titled(&n.name, at);
        n.pages = pages;
    }
}

/// The title a box takes from its address lines (owner, 25.12.2026: "preco
/// rovno nazov pc nie je mbc-snv.lan"): the name it answers to, when that is
/// its own name and the venue's domain, is said once, as the title.
fn titled(name: &str, mut at: Vec<String>) -> (Option<String>, Vec<String>) {
    let own = |t: &&str| {
        t.split_once('.')
            .is_some_and(|(host, _)| host.eq_ignore_ascii_case(name))
    };
    let title = at
        .iter()
        .flat_map(|l| l.split(" · "))
        .find(own)
        .map(str::to_owned);
    if let Some(t) = &title {
        for l in &mut at {
            let rest: Vec<&str> = l.split(" · ").filter(|x| x != t).collect();
            *l = rest.join(" · ");
        }
        at.retain(|l| !l.is_empty());
    }
    (title, at)
}

/// A page of a box and its ways inside the rig's network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ways {
    /// Its published address as it is typed, else the box it stands on.
    pub of: String,
    pub local: Vec<String>,
}

/// The pages of box `i`, for a machine with those of its rows, each once;
/// one with no way inside the rig's network is left out.
pub fn ways(g: &Graph, i: usize) -> Vec<Ways> {
    let rows = match g.nodes[i].kind {
        NodeKind::Machine => rows_of(g, i),
        _ => Vec::new(),
    };
    let mut out: Vec<Ways> = Vec::new();
    for n in [i].into_iter().chain(rows).map(|n| &g.nodes[n]) {
        for p in n.pages.iter().filter(|p| !p.local.is_empty()) {
            let of = match p.words() {
                "" => part_name(n),
                words => words,
            };
            if !out.iter().any(|w| w.local == p.local) {
                out.push(Ways {
                    of: of.to_owned(),
                    local: p.local.clone(),
                });
            }
        }
    }
    out
}

/// The id of the service of device `i`'s PC whose app begins the device's
/// name (`<app>-…`).
fn program(g: &Graph, i: usize) -> Option<&str> {
    let (n, m) = (&g.nodes[i], machine_of(g, i)?);
    if n.kind != NodeKind::Device {
        return None;
    }
    let name = n.name.to_lowercase();
    (0..g.nodes.len())
        .filter(|&s| machine_of(g, s) == Some(m))
        .find(|&s| {
            let app = g.nodes[s].app.as_deref().unwrap_or("").to_lowercase();
            !app.is_empty()
                && name
                    .strip_prefix(&app)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
        .and_then(|s| g.nodes[s].service())
}

fn host(node: &str) -> &str {
    node.rsplit_once(':').map_or(node, |(h, _)| h)
}

/// The address lines of a box: the name it answers to and its address on
/// the control network, then its Dante one when that is another. `hosts`
/// and `dante` as [`dcontroller_api::machines::Machine::addresses`] says
/// them, addresses and names mixed.
fn lines(a: &Addresses, hosts: &str, dante: &str) -> Vec<String> {
    let all = |t: &str| -> Vec<String> {
        t.split([',', '·', ' '])
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let is_ip = |t: &String| t.parse::<std::net::Ipv4Addr>().is_ok();
    let once = |v: &mut Vec<String>, t: String| {
        if !v.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
            v.push(t);
        }
    };
    let dante = all(dante);
    let (mut names, mut ips): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for t in all(hosts) {
        if is_ip(&t) {
            once(&mut ips, t);
        } else {
            // A name's own addresses, when they are known: its Dante one
            // has its own line, unless it is the only one.
            let of: Vec<&String> = (a.names.iter())
                .filter(|(_, n)| n.eq_ignore_ascii_case(&t))
                .map(|(ip, _)| ip)
                .collect();
            let control: Vec<&String> = (of.iter().copied())
                .filter(|ip| !dante.contains(ip))
                .collect();
            for ip in if control.is_empty() { of } else { control } {
                once(&mut ips, ip.clone());
            }
            once(&mut names, t);
        }
    }
    // The name the venue gives the address, when no service said one.
    if names.is_empty() {
        for name in ips.iter().chain(&dante).filter_map(|ip| a.names.get(ip)) {
            once(&mut names, name.clone());
        }
        names.truncate(1);
    }
    let extra: Vec<String> = dante.into_iter().filter(|t| !ips.contains(t)).collect();
    let mut out = Vec::new();
    if ips.is_empty() {
        out.push([names, extra].concat().join(" · "));
    } else {
        out.push([names, ips].concat().join(" · "));
        if !extra.is_empty() {
            out.push(format!("Dante {}", extra.join(", ")));
        }
    }
    out.retain(|l| !l.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn venue() -> Addresses {
        Addresses {
            names: [
                ("10.0.9.22", "cut.lan"),
                ("10.0.7.32", "mbc.lan"),
                ("10.0.7.16", "rack.lan"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .into(),
            pages: Vec::new(),
        }
    }

    #[test]
    fn a_pc_says_the_name_it_answers_to_and_each_address_once() {
        let a = venue();
        // Two networks: the Dante one on its own line.
        assert_eq!(
            lines(&a, "10.0.9.22 · ", "10.0.7.22"),
            ["cut.lan · 10.0.9.22", "Dante 10.0.7.22"]
        );
        // One network, its services' name and its address: once each.
        assert_eq!(
            lines(&a, "10.0.7.32, mbc.lan · ", "10.0.7.32"),
            ["mbc.lan · 10.0.7.32"]
        );
        // The name alone is said with its address.
        assert_eq!(lines(&a, "mbc.lan", ""), ["mbc.lan · 10.0.7.32"]);
        // The DNS gives both its addresses one name: the control one is said
        // with it, the Dante one on its own line.
        let mut both = venue();
        both.names.insert("10.0.7.22".into(), "cut.lan".into());
        assert_eq!(
            lines(&both, "cut.lan", "10.0.7.22"),
            ["cut.lan · 10.0.9.22", "Dante 10.0.7.22"]
        );
        // A device alone; one the venue has no name for.
        assert_eq!(lines(&a, "", "10.0.7.16"), ["rack.lan · 10.0.7.16"]);
        assert_eq!(lines(&a, "", "10.0.7.99"), ["10.0.7.99"]);
        assert_eq!(lines(&a, "", ""), Vec::<String>::new());
    }

    /// A PC with a service, its program's device and a device of the PC's
    /// own name, and a device alone.
    fn rig() -> Graph {
        use super::super::{Node, State};
        let node = |name: &str, kind, of| Node {
            of,
            ..Node::new(name, kind, [String::new(), String::new()])
        };
        Graph {
            nodes: vec![
                Node::new(
                    "cut",
                    NodeKind::Machine,
                    ["10.0.9.22 · Dante 10.0.7.22".into(), String::new()],
                ),
                Node {
                    app: Some("player".into()),
                    health: Some(State::Ok),
                    ..node("10.0.9.22:8920", NodeKind::Service, Some(0))
                },
                node("player-cut", NodeKind::Device, Some(0)),
                node("cut", NodeKind::Device, Some(0)),
                node("rack", NodeKind::Device, None),
            ],
            ..Graph::default()
        }
    }

    fn page(on: &str, name: &str, url: &str) -> Page {
        Page {
            on: on.into(),
            name: name.into(),
            url: url.into(),
            local: Vec::new(),
        }
    }

    #[test]
    fn a_page_stands_on_its_row_and_a_pcs_own_under_its_name() {
        let mut g = rig();
        let ui = page("10.0.9.22:8920", "", "http://cut.lan:8920/");
        let desk = page("CUT", "Desk", "http://cut.lan/");
        let a = Addresses {
            pages: vec![ui.clone(), desk.clone()],
            ..venue()
        };
        let d = Devices {
            devices: vec![dcontroller_api::Device {
                name: "rack".into(),
                address: "10.0.7.16:4440".into(),
                ..dcontroller_api::Device::default()
            }],
            ..Devices::default()
        };
        with(&mut g, &d, &a);
        // The name it answers to is its own and the venue's domain: its
        // title, not said again under it.
        assert_eq!(g.nodes[0].title.as_deref(), Some("cut.lan"));
        assert_eq!(g.nodes[0].at, ["10.0.9.22", "Dante 10.0.7.22"]);
        assert_eq!(g.nodes[0].pages, [desk]);
        assert_eq!(g.nodes[1].pages, std::slice::from_ref(&ui));
        // The Audio view has only the program's device: the same page.
        assert_eq!(g.nodes[2].pages, [ui]);
        // The PC's page is not said twice.
        assert_eq!(g.nodes[3].pages, []);
        assert_eq!(g.nodes[4].title.as_deref(), Some("rack.lan"));
        assert_eq!(g.nodes[4].at, ["10.0.7.16"]);
        // Drawn: the address under the name, each page a link of its own,
        // everything inside its box.
        let p = super::super::layout(&g);
        let s = super::super::svg(&g, &p, None);
        for words in [
            r#"data-testid="map-node-at" x=""#,
            r#">cut.lan</text><text class="at" data-testid="map-node-at""#,
            ">10.0.9.22</text>",
            ">Dante 10.0.7.22</text>",
            r#"<a href="http://cut.lan/" target="_blank" rel="noopener noreferrer""#,
            ">Desk · cut.lan</text>",
            ">cut.lan:8920</text>",
            r#">rack.lan</text><text class="at" data-testid="map-node-at""#,
        ] {
            assert!(s.contains(words), "{words}: {s}");
        }
        assert_eq!(s.matches(r#"data-testid="map-page""#).count(), 3);
        let bare = {
            let mut g = rig();
            with(&mut g, &d, &Addresses::default());
            super::super::layout(&g).nodes[0].h
        };
        assert!(p.nodes[0].h > bare + 2.0 * super::super::text::SMALL_H);
    }

    /// Owner, 25.12.2026: "neviem naco je ta duplicita ze nazov pc je mbc-snv
    /// a hned pod tym je napisane mbc-snv.lan".
    #[test]
    fn only_a_boxs_own_name_becomes_its_title() {
        let at = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        for (name, lines, title, left) in [
            (
                "mbc-snv",
                at(&["mbc-snv.lan · 10.0.7.32"]),
                Some("mbc-snv.lan"),
                at(&["10.0.7.32"]),
            ),
            (
                "MBC-snv",
                at(&["mbc-snv.lan · 10.0.7.32"]),
                Some("mbc-snv.lan"),
                at(&["10.0.7.32"]),
            ),
            // Another name for the same box: both are said.
            (
                "mbc-snv",
                at(&["mbc.lan · 10.0.7.32"]),
                None,
                at(&["mbc.lan · 10.0.7.32"]),
            ),
            (
                "mbc",
                at(&["mbc-snv.lan · 10.0.7.32"]),
                None,
                at(&["mbc-snv.lan · 10.0.7.32"]),
            ),
            // The name alone leaves no empty line.
            (
                "mbc-snv",
                at(&["mbc-snv.lan"]),
                Some("mbc-snv.lan"),
                at(&[]),
            ),
            ("mbc-snv", at(&[]), None, at(&[])),
        ] {
            assert_eq!(
                titled(name, lines),
                (title.map(str::to_owned), left),
                "{name}"
            );
        }
    }

    /// The search finds a box by the name written on it, not only by the
    /// device's own.
    #[test]
    fn a_box_is_found_by_its_title() {
        let mut g = rig();
        g.nodes[0].title = Some("cut-snv.lan".into());
        let found = |find: &str| {
            let show = super::super::Show {
                find: find.to_owned(),
                ..Default::default()
            };
            super::super::svg_with(&g, &super::super::layout(&g), None, &show)
                .matches(" hit\"")
                .count()
        };
        let name = g.nodes[0].name.to_lowercase();
        assert_eq!(found("cut-snv.lan"), 1);
        assert!(found(&name) >= 1, "{name}");
        assert_eq!(found("nobody"), 0);
    }

    #[test]
    fn the_ways_inside_the_rig_are_said_of_a_chosen_box_and_never_drawn() {
        let mut g = rig();
        let local = |all: &[&str]| all.iter().map(|u| (*u).to_owned()).collect::<Vec<_>>();
        let ui = Page {
            local: local(&["http://cut.lan:8920/", "http://10.0.9.22:8920/"]),
            ..page("10.0.9.22:8920", "", "https://player.example.org/")
        };
        // A page nobody published, and one with no way inside.
        let plain = Page {
            local: local(&["http://rack.lan/", "http://10.0.7.16/"]),
            ..page("rack", "", "")
        };
        let desk = page("cut", "", "https://desk.example.org/");
        let a = Addresses {
            pages: vec![ui.clone(), plain.clone(), desk],
            ..venue()
        };
        with(&mut g, &Devices::default(), &a);
        let said = |of: &str, p: &Page| Ways {
            of: of.into(),
            local: p.local.clone(),
        };
        let player = said("player.example.org", &ui);
        // The PC says its rows' pages, each once: the program's device has
        // its service's page too.
        assert_eq!(ways(&g, 0), std::slice::from_ref(&player));
        assert_eq!(ways(&g, 1), std::slice::from_ref(&player));
        assert_eq!(ways(&g, 2), [player]);
        assert_eq!(ways(&g, 3), []);
        assert_eq!(ways(&g, 4), [said("rack", &plain)]);
        let p = super::super::layout(&g);
        let s = super::super::svg(&g, &p, None);
        assert_eq!(s.matches(r#"data-testid="map-page""#).count(), 3);
        assert!(!s.contains(":8920/") && !s.contains("rack.lan/"), "{s}");
    }

    #[test]
    fn a_program_that_is_a_video_node_of_its_pcs_name_has_its_page() {
        use super::super::{Node, Program, State};
        let mut g = rig();
        // The OBS's box: the PC's name, the OBS service in it, its Dante
        // device under it; the PC has a page of its own.
        g.nodes[1] = Node {
            of: Some(0),
            program: Some(Program {
                id: "10.0.9.22:8920".into(),
                app: "obs".into(),
                version: None,
                health: State::Ok,
                words: String::new(),
            }),
            ..Node::new("cut", NodeKind::Video, [String::new(), String::new()])
        };
        g.nodes[2] = Node {
            of: Some(0),
            lead: Some("cut".into()),
            ..Node::new("cut-obs", NodeKind::Device, [String::new(), String::new()])
        };
        let ui = page("10.0.9.22:8920", "", "http://cut.lan:8920/");
        let desk = page("cut", "Desk", "http://cut.lan/");
        let a = Addresses {
            pages: vec![ui.clone(), desk.clone()],
            ..venue()
        };
        with(&mut g, &Devices::default(), &a);
        assert_eq!(g.nodes[0].pages, std::slice::from_ref(&desk));
        assert_eq!(g.nodes[1].pages, std::slice::from_ref(&ui));
        assert_eq!(g.nodes[2].pages, [ui]);
    }

    #[test]
    fn a_long_page_address_stays_inside_its_box_whole() {
        let mut g = rig();
        let long = "https://companion.example.org:8000/tablet/stage/left";
        let a = Addresses {
            pages: vec![
                page("cut", "Companion", long),
                page("10.0.9.22:8920", "", long),
                page("rack", "Companion", long),
            ],
            ..venue()
        };
        with(&mut g, &Devices::default(), &a);
        let p = super::super::layout(&g);
        let s = super::super::svg(&g, &p, None);
        let room = super::super::BOX_W - 24.0;
        // On the machine, its service's row, its program's row, the device.
        let links: Vec<&str> = s.split("<a href=").skip(1).collect();
        assert_eq!(links.len(), 4);
        for l in links {
            let l = &l[..l.find("</a>").unwrap()];
            let lines: Vec<&str> = l
                .split("<text ")
                .skip(1)
                .map(|t| &t[t.find('>').unwrap() + 1..t.find("</text>").unwrap()])
                .collect();
            for t in &lines {
                let w = super::super::text::plain_width(t);
                assert!(w <= room, "{t}: {w}");
            }
            let whole = lines.concat().replace(" ·", "").replace(' ', "");
            assert!(whole.ends_with(&long["https://".len()..]), "{lines:?}");
        }
        // And the box is as high as its lines.
        let short = {
            let mut g = rig();
            let a = Addresses {
                pages: vec![page("rack", "", "http://rack.lan/")],
                ..venue()
            };
            with(&mut g, &Devices::default(), &a);
            super::super::layout(&g).nodes[4].h
        };
        assert!(p.nodes[4].h > short, "{} {short}", p.nodes[4].h);
    }

    /// SNV, 25.12.2026: fohmixer (`https`) and AbleSet (`http`) are at one
    /// address and both read `10.77.7.30`; typed so, a browser opens AbleSet.
    #[test]
    fn two_pages_at_one_address_inside_the_rig_read_apart() {
        for (url, words) in [
            ("http://10.0.7.30/", "10.0.7.30"),
            ("https://10.0.7.30/", "https://10.0.7.30"),
            ("http://mbc.lan:8490/", "mbc.lan:8490"),
        ] {
            assert_eq!(dcontroller_api::typed_inside(url), words);
        }
    }

    #[test]
    fn a_page_is_said_as_it_is_typed() {
        for (url, words) in [
            ("http://mbc.lan:8490/", "mbc.lan:8490"),
            ("http://desk.lan/", "desk.lan"),
            ("http://desk.lan:80/", "desk.lan"),
            ("http://desk.lan:8080", "desk.lan:8080"),
            ("https://desk.example.org/ui/", "desk.example.org/ui"),
        ] {
            assert_eq!(page("x", "", url).words(), words);
        }
    }
}
