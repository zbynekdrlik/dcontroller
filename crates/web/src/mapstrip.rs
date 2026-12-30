//! The Map's status strip (#122 step 3) in the page head's row. Since #345
//! (owner 24.12.2026: "ked by som aj chcel vediet ze co tak je to
//! odrezane") it is what is wrong, in whole words: the event set, the rig's
//! own troubles (its clock, its network …), the boxes and lines in trouble,
//! the open alarms, each a link to where it is seen; with none, one green
//! word. Nothing fine is said but that a production runs, nothing is cut:
//! the strip wraps. Each place is said once and no red line stands under the
//! strip (#454, owner 30.12.2026).

use super::*;
use crate::map::problems::{Problem, problems};
use crate::mappage::MapCtl;
use crate::pages::Tile;

/// The troubles the strip lists before "N more".
const FIRST: usize = 6;

/// Each view's troubles (#345), from the whole rig: what the strip lists,
/// and each view's button counts.
pub fn by_view(
    all: &map::Graph,
    video: Option<&mcontrol_api::VideoReport>,
) -> Vec<(map::Layer, Vec<Problem>)> {
    map::Layer::ALL
        .into_iter()
        .map(|l| {
            let mut found = problems(&map::only(all, l));
            // The video network not seen (#124): its lines are missing.
            if l == map::Layer::Video
                && let Some(words) = video.and_then(map::video_trouble)
            {
                found.insert(
                    0,
                    Problem {
                        state: map::State::Warn,
                        name: "Video network".to_owned(),
                        words,
                        hash: "#map".to_owned(),
                    },
                );
            }
            (l, found)
        })
        .collect()
}

/// What the strip says while nothing is wrong, and its colour: how many of
/// the view's connections are good. What is off says so at its own box.
/// `None`: the view has no connection.
pub fn calm(g: &map::Graph) -> Option<(String, &'static str)> {
    if g.edges.is_empty() {
        return None;
    }
    let ok = g.edges.iter().filter(|e| e.state == map::State::Ok).count();
    Some(match ok {
        0 => ("nothing measured yet".to_owned(), "idle"),
        1 => ("1 connection good".to_owned(), "ok"),
        n => (format!("{n} connections good"), "ok"),
    })
}

/// One trouble in the strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// Its element's name in the page.
    pub id: &'static str,
    pub bad: bool,
    pub name: String,
    pub words: String,
    pub hash: String,
    pub hover: String,
}

/// Everything that is wrong, each trouble once, the red ones first (#454,
/// owner 30.12.2026: the head of the page said one trouble in three places):
/// the event set's entries, the rig's own troubles, the boxes and lines in
/// trouble of every view of `g` (the whole rig; the head does not change with
/// the view), and the open alarms none of these says ([`told`]). Two troubles
/// of one place are two entries. `window`: the Map's time is the judge's own;
/// `when`: an alarm's start as text.
pub fn said(
    event: Vec<Said>,
    rig: Vec<Tile>,
    found: &[(map::Layer, Vec<Problem>)],
    alarms: &crate::alarms::Line,
    (g, window): (&map::Graph, bool),
    when: &dyn Fn(i64) -> String,
) -> Vec<Said> {
    let mut all = event;
    all.extend(rig.into_iter().map(|t| Said {
        id: t.id,
        bad: t.class == "bad",
        name: t.title.to_owned(),
        hover: t.words.clone(),
        words: t.words,
        hash: t.href,
    }));
    for p in found.iter().flat_map(|(_, p)| p) {
        let words = crate::readiness::plain(&p.words);
        // The same words of the same place: another view's, or the event's
        // entry on its line.
        let same = |x: &Said| x.hash == p.hash && x.words == words;
        if p.hash != "#map" && all.iter().any(same) {
            continue;
        }
        all.push(Said {
            id: "map-problem",
            bad: p.state == map::State::Bad,
            name: p.name.clone(),
            words: words.to_owned(),
            hash: p.hash.clone(),
            hover: p.words.clone(),
        });
    }
    if let Some(m) = alarms.stopped_min {
        all.push(Said {
            id: "alarms-stopped",
            bad: true,
            name: "Alarms".to_owned(),
            words: format!("not judged for {m} min"),
            hash: "#map".to_owned(),
            hover: String::new(),
        });
    }
    for a in &alarms.items {
        let hash =
            (a.read.as_ref()).map_or_else(|| a.href.clone(), |r| crate::readiness::drawn_at(g, r));
        let hover = format!("{} · {} · {}", a.words, a.project, when(a.since));
        if let Some(x) = all.iter_mut().find(|x| told(x, a, &hash)) {
            x.hover = format!("{}\n{hover}", x.hover);
            continue;
        }
        // What the Map judges by the same rule over the same time and does
        // not call red is over: its alarm waits for the end.
        let same_rule = a.of("lost").is_some() || a.of("capture").is_some();
        let over = window && same_rule && measured_good(g, &hash);
        all.push(Said {
            id: "alarm-open",
            bad: !over,
            name: String::new(),
            words: a.words.clone(),
            hash,
            hover,
        });
    }
    all.sort_by_key(|x| !x.bad);
    all
}

/// Whether the red entry `x` says the open alarm `a`, whose place on the Map
/// is `hash`, so that a second one would say it twice: the event's entry of
/// its name, the Map's own line or box in its own words for that kind of
/// trouble, the clock's tile that names it. What no rule here knows is an
/// entry of its own: said twice is better than not said.
fn told(x: &Said, a: &crate::alarms::Item, hash: &str) -> bool {
    if !x.bad {
        return false;
    }
    if let Some(name) = a.of("event") {
        return x.id == crate::readiness::EVENT && x.name.trim() == name;
    }
    let is = |kind: &str| a.of(kind).is_some();
    match x.id {
        // A device's own loss stands on its box or on a line to it.
        "map-problem" if is("losing") => {
            let on = |n: &str| a.of("losing").is_some_and(|d| d.eq_ignore_ascii_case(n));
            let its = match map::Sel::from_hash(&x.hash) {
                Some(map::Sel::Device { name }) => on(&name),
                Some(map::Sel::Link { to, .. }) => on(&to),
                _ => false,
            };
            its && x.words.contains("dropouts")
        }
        "map-problem" if x.hash == hash => {
            is("lost")
                || is("capture") && x.words.contains("capture")
                || (is("silent") || is("mdns-hub")) && x.words.contains("not answering")
                // OBS's own words, whole.
                || is("obs") && a.words.contains(&x.words)
        }
        "tile-clock" => {
            let whose = a.words.split_once(" clock:").map(|(w, _)| w);
            let words = x.words.replace(" · ", ", ").replace(": ", ", ");
            a.key != "clocks" && whose.is_some_and(|w| words.split(", ").any(|n| n == w))
        }
        _ => false,
    }
}

/// Whether the Map measures the line or camera at `hash` and does not call
/// what it lost red.
fn measured_good(g: &map::Graph, hash: &str) -> bool {
    let fine = |s: map::State| matches!(s, map::State::Ok | map::State::Warn);
    let line = g.edges.iter().find(|e| e.sel.hash() == hash);
    let camera = || {
        let its = |i: &usize| map::node_sel(g, *i).is_some_and(|s| s.hash() == hash);
        let i = (0..g.nodes.len()).find(its)?;
        g.nodes[i].capture.as_ref().map(|c| c.1)
    };
    line.map(|e| e.state).or_else(camera).is_some_and(fine)
}

/// What the strip lists of `all` ([`said`], the red ones first), and how many
/// it holds back for its button: the red ones, the amber ones only while none
/// is red, [`FIRST`] at most.
pub fn listed(all: &[Said]) -> (Vec<Said>, usize) {
    let red = all.iter().filter(|x| x.bad).count();
    let n = if red > 0 { red } else { all.len() }.min(FIRST);
    (all[..n].to_vec(), all.len() - n)
}

/// The strip: that a production runs, then each trouble once ([`said`]), the
/// rest behind a button until `more` ([`listed`]); with none its calm word.
pub fn strip(
    all: Memo<map::Graph>,
    graph: Memo<map::Graph>,
    found: Memo<Vec<(map::Layer, Vec<Problem>)>>,
    more: RwSignal<bool>,
) -> AnyView {
    let ctl = expect_context::<Ctl>();
    let m = expect_context::<MapCtl>();
    let mut alarms = expect_context::<crate::alarms::Open>().0.get();
    // The venue's event set (#294): each trouble by itself while it is due,
    // else one grey count. What the sound's own tile says is not said again
    // (#457).
    let event = m.ready.with(|now| {
        let Some(r) = now.shown() else {
            return Vec::new();
        };
        let told = m.lipsync.with(|l| {
            alarms.items.retain(|a| {
                !r.items
                    .iter()
                    .any(|i| a.of("event") == Some(i.name.as_str()) && l.says(i))
            });
            crate::lipsync::without_repeats(r, l)
        });
        all.with(|g| crate::readiness::due(&told, g))
    });
    let count = m.ready.with(crate::readiness::Now::tile);
    let mut rig = ctl.devices.with(|d| {
        let Some(Ok(d)) = d else {
            return Vec::new();
        };
        let pc = |node: &str| {
            all.with(|g| map::machines::at(g, node).map(str::to_owned))
                .unwrap_or_else(|| clock::pc_name(d, node))
        };
        expect_context::<Clk>()
            .0
            .with(|c| pages::rig_troubles(d, c.as_ref().and_then(|c| c.as_ref().ok()), &pc))
    });
    rig.extend(expect_context::<crate::MdnsNow>().0.with(|x| {
        x.as_ref()
            .and_then(crate::mdns::trouble)
            .map(|(words, class)| Tile {
                id: "tile-mdns",
                title: "mDNS",
                words,
                class,
                href: "#network".to_owned(),
                hover: String::new(),
            })
    }));
    // The judge's losses count over 5 minutes.
    let window = m.span.get() == map::Span::M5;
    let wrong =
        found.with(|f| all.with(|g| said(event, rig, f, &alarms, (g, window), &pages::time_text)));
    let unread = count.as_ref().is_some_and(|t| t.class != "idle");
    let good = (wrong.is_empty() && !unread)
        .then(|| graph.with(calm))
        .flatten()
        .map(|(words, class)| view! { <span class=format!("tile {class}") data-testid="tile-good">{words}</span> });
    let on_air = alarms
        .on_air
        .then(|| view! { <span class="tile ok" data-testid="tile-on-air">"On air"</span> });
    let (first, rest) = listed(&wrong);
    let shown = if more.get() { wrong } else { first };
    let list = shown
        .into_iter()
        .map(|x| {
            view! {
                <a class=if x.bad { "tile bad" } else { "tile warn" } data-testid=x.id href=x.hash title=x.hover>
                    {(!x.name.is_empty()).then(|| view! { <span class="tile-title">{x.name}</span> })}
                    <span class="tile-value">{x.words}</span>
                </a>
            }
        })
        .collect_view();
    let rest = (rest > 0).then(|| {
        view! {
            <button class="seg solo" data-testid="map-problems-more" on:click=move |_| more.update(|m| *m = !*m)>
                {if more.get() { "fewer".to_owned() } else { format!("{rest} more") }}
            </button>
        }
    });
    view! {
        <section class="tiles" data-testid="map-tiles-top">
            {on_air}{crate::lipsync::tile()}{list}{count.map(Tile::view)}{rest}{good}
        </section>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::{Said, by_view, calm, listed, said};
    use crate::alarms::{Item, Line};
    use crate::map::problems::Problem;
    use crate::map::testkit::{machine_rig, rig};
    use crate::map::{Graph, Layer, State, only};
    use crate::pages::Tile;
    use crate::readiness::drawn_at;
    use mcontrol_api::{ReadKind, ReadyRead, VideoReport};

    #[test]
    fn each_view_counts_its_own_troubles_and_the_video_network_not_seen() {
        let count = |g: &Graph, v: Option<&VideoReport>| -> Vec<(Layer, usize)> {
            by_view(g, v)
                .into_iter()
                .map(|(l, p)| (l, p.len()))
                .collect()
        };
        // The rig's one trouble: the hub's leg to cam1.
        let g = machine_rig();
        assert_eq!(
            count(&g, None),
            [(Layer::Audio, 0), (Layer::Video, 0), (Layer::Intercom, 1)]
        );
        let unseen = VideoReport {
            discovery_error: Some("No route to host".into()),
            ..VideoReport::default()
        };
        let all = by_view(&g, Some(&unseen));
        let video = &all.iter().find(|(l, _)| *l == Layer::Video).unwrap().1;
        assert_eq!(video[0].name, "Video network");
        assert!(video[0].words.contains("No route to host"), "{video:?}");
        assert_eq!(video[0].state, State::Warn);
    }

    #[test]
    fn with_nothing_wrong_the_strip_says_how_much_is_good() {
        let mut g = only(&rig(), Layer::Video);
        for e in &mut g.edges {
            e.state = State::Ok;
        }
        let n = g.edges.len();
        assert!(n > 1);
        let good = |words: String| Some((words, "ok"));
        assert_eq!(calm(&g), good(format!("{n} connections good")));
        g.edges.truncate(1);
        assert_eq!(calm(&g), good("1 connection good".to_owned()));
        // Not green: nothing is known to be good.
        g.edges[0].state = State::Unknown;
        assert_eq!(calm(&g), Some(("nothing measured yet".to_owned(), "idle")));
        g.edges.clear();
        assert_eq!(calm(&g), None);
    }

    fn problem(state: State, name: &str, words: &str, hash: &str) -> Problem {
        Problem {
            state,
            name: name.into(),
            words: words.into(),
            hash: hash.into(),
        }
    }

    fn alarm(key: &str, words: &str, read: Option<(ReadKind, &str)>) -> Item {
        let read = read.map(|(kind, target)| ReadyRead {
            kind,
            target: target.into(),
            pointer: None,
        });
        Item {
            words: words.into(),
            href: read.as_ref().map_or("#map".into(), crate::readiness::hash),
            project: "vstack".into(),
            since: 1_000,
            key: key.into(),
            read,
        }
    }

    fn alarms(items: Vec<Item>) -> Line {
        Line {
            items,
            ..Line::default()
        }
    }

    fn event(name: &str, words: &str, hash: &str) -> Said {
        Said {
            id: crate::readiness::EVENT,
            bad: true,
            name: name.into(),
            words: words.into(),
            hash: hash.into(),
            hover: format!("{name} not working: health bad: {words}"),
        }
    }

    fn at(unix: i64) -> String {
        format!("at {unix}")
    }

    /// The strip of the rig fixture ([`rig`]) on the 5 minutes.
    fn strip(event: Vec<Said>, found: &[(Layer, Vec<Problem>)], open: &Line) -> Vec<Said> {
        said(event, Vec::new(), found, open, (&rig(), true), &at)
    }

    /// Name and words of each, in order.
    fn texts(all: &[Said]) -> Vec<(&str, &str)> {
        all.iter()
            .map(|x| (x.name.as_str(), x.words.as_str()))
            .collect()
    }

    const CAM1: &str = "#map/device/cam1";
    const V2: &str = "#map/video/v2";

    #[test]
    fn a_trouble_three_readers_tell_is_said_once_the_red_ones_first() {
        // PP, 30.12.2026, 18:48 (#454): cam1 off stood in the event's tile,
        // in the red line of the alarms and in the list of the view's boxes.
        let lost = || problem(State::Bad, "cam2 → strih", "102 never arrived", V2);
        let video = vec![lost(), problem(State::Warn, "cam1", "no tally light", CAM1)];
        // The same line in another view.
        let found = [(Layer::Video, video), (Layer::Intercom, vec![lost()])];
        let open = alarms(vec![
            alarm(
                "lost:v2",
                "cam2 → strih: never arrived 102",
                Some((ReadKind::VideoLine, "v2")),
            ),
            alarm(
                "event:cam1",
                "cam1 not working: health bad: the picture is black",
                Some((ReadKind::Service, "cam1:8896")),
            ),
        ]);
        let of = vec![event("cam1", "the picture is black", CAM1)];
        let all = strip(of, &found, &open);
        assert_eq!(
            texts(&all),
            [
                ("cam1", "the picture is black"),
                ("cam2 → strih", "102 never arrived"),
                ("cam1", "no tally light"),
            ]
        );
        // Who can act and since when is in the hover.
        assert!(all[0].hover.ends_with(" · vstack · at 1000"), "{all:?}");
        assert!(all[1].hover.ends_with(" · vstack · at 1000"), "{all:?}");
        // Amber waits behind the button while something is red.
        let (first, rest) = listed(&all);
        assert_eq!((first.len(), rest), (2, 1));
    }

    #[test]
    fn two_troubles_of_one_place_are_two_entries() {
        // Both cameras give a picture and nobody can shade them: one service
        // answers for both (the review of #454).
        let strih = "#map/service/strih%3A8770";
        let of = vec![
            event("cam1 shading control", "not working", strih),
            event("cam4 shading control", "not working", strih),
        ];
        let found = [(
            Layer::Video,
            vec![problem(State::Bad, "strih bkshading", "2.4 GHz off", strih)],
        )];
        let open = alarms(vec![
            alarm(
                "event:cam4 shading control",
                "cam4 shading control not working: /cameras/cam4/control is \"x\"",
                Some((ReadKind::Service, "strih:8770")),
            ),
            // OBS came back by itself: no box says it.
            alarm("restart:strih", "OBS on strih started again at 18:02", None),
        ]);
        assert_eq!(
            texts(&strip(of, &found, &open)),
            [
                ("cam1 shading control", "not working"),
                ("cam4 shading control", "not working"),
                ("strih bkshading", "2.4 GHz off"),
                ("", "OBS on strih started again at 18:02"),
            ]
        );
    }

    #[test]
    fn an_alarm_the_map_does_not_say_is_said_and_one_that_is_over_is_amber() {
        let v2 = Some((ReadKind::VideoLine, "v2"));
        let cam1 = Some((ReadKind::Video, "cam1"));
        let open = Line {
            stopped_min: Some(3),
            ..alarms(vec![
                alarm("reader:video", "video network: not read", None),
                alarm("list", "Dante list: empty", None),
                alarm("lost:v2", "cam2 → strih: never arrived 0", v2),
                alarm(
                    "lost:x",
                    "cam9 → strih: never arrived 9",
                    Some((ReadKind::VideoLine, "x")),
                ),
                alarm("capture:cam1", "cam1 capture: 24 pictures lost", cam1),
                alarm("silent:cam1", "cam1: no answer", cam1),
            ])
        };
        let red = |all: &[Said]| -> Vec<String> {
            all.iter()
                .filter(|x| x.bad)
                .map(|x| x.words.clone())
                .collect()
        };
        // The Map measures the line and the camera and calls neither red:
        // over. The line it does not draw and what has no place are red.
        let mut g = rig();
        let line = |e: &&mut crate::map::Edge| e.sel.hash() == V2;
        g.edges.iter_mut().find(line).unwrap().state = State::Ok;
        let cam = |n: &&mut crate::map::Node| n.name == "cam1";
        let capture = Some(("capture 5 lost".to_owned(), State::Warn));
        g.nodes.iter_mut().find(cam).unwrap().capture = capture;
        let strip = |g: &Graph, window| said(Vec::new(), Vec::new(), &[], &open, (g, window), &at);
        let all = strip(&g, true);
        assert_eq!(
            red(&all),
            [
                "not judged for 3 min",
                "video network: not read",
                "Dante list: empty",
                "cam9 → strih: never arrived 9",
                "cam1: no answer",
            ]
        );
        assert_eq!(all.len(), 7);
        // The Map's time is not the judge's, or it measures neither now: its
        // colour proves nothing.
        assert_eq!(red(&strip(&g, false)).len(), 7);
        let line = |e: &&mut crate::map::Edge| e.sel.hash() == V2;
        g.edges.iter_mut().find(line).unwrap().state = State::Unknown;
        let cam = |n: &&mut crate::map::Node| n.name == "cam1";
        g.nodes.iter_mut().find(cam).unwrap().capture = None;
        assert_eq!(red(&strip(&g, true)).len(), 7);
        // Its box says what it says: that it does not answer, or its
        // capture's loss, never the one for the other.
        let beside = |words| {
            let p = problem(State::Bad, "cam1", words, CAM1);
            let found = [(Layer::Video, vec![p])];
            let all = said(Vec::new(), Vec::new(), &found, &open, (&rig(), true), &at);
            let its = |w: &String| w.starts_with("cam1");
            red(&all).into_iter().filter(its).collect::<Vec<_>>()
        };
        let (silent, lost) = ("cam1: no answer", "cam1 capture: 24 pictures lost");
        assert_eq!(beside("not answering"), [lost]);
        assert_eq!(beside("capture 24 lost · no tally light"), [silent]);
        assert_eq!(beside("Kamera 2: obraz vypadol"), [lost, silent]);
    }

    #[test]
    fn a_devices_dropouts_are_said_by_its_box_or_the_line_that_brings_them() {
        let open = alarms(vec![alarm(
            "losing:desk",
            "desk loses what comes from player: 9k dropouts in 5 min",
            None,
        )]);
        let red = |hash: &str, words: &str| {
            let p = problem(State::Bad, "x", words, hash);
            strip(Vec::new(), &[(Layer::Audio, vec![p])], &open).len()
        };
        let says = "8.9k dropouts in 5 min";
        assert_eq!(red("#map/link/player/desk", says), 1);
        assert_eq!(red("#map/device/desk", says), 1);
        assert_eq!(red("#map/link/desk/player", says), 2);
        assert_eq!(red("#map/device/desk", "9 late"), 2);
    }

    #[test]
    fn obs_trouble_is_said_by_its_box_only_in_its_own_words() {
        let video = Some((ReadKind::Video, "strih"));
        let open = alarms(vec![alarm(
            "obs:strih",
            "OBS on strih: Kamera 2: obraz vypadol (12 s)",
            video,
        )]);
        let red = |words: &str| {
            let at = drawn_at(&rig(), open.items[0].read.as_ref().unwrap());
            let p = problem(State::Bad, "strih obs", words, &at);
            strip(Vec::new(), &[(Layer::Video, vec![p])], &open).len()
        };
        assert_eq!(red("Kamera 2: obraz vypadol (12 s)"), 1);
        assert_eq!(red("Kamera 3: obraz vypadol"), 2);
    }

    #[test]
    fn a_clocks_alarm_is_said_by_the_tile_that_names_it() {
        let clock = |words: &str| Tile {
            id: "tile-clock",
            title: "Clock",
            words: words.into(),
            class: "bad",
            href: "#clock".into(),
            hover: String::new(),
        };
        let mut open = alarms(vec![
            alarm("clock:dsg", "dsg clock: follower not locked", None),
            alarm("clock:amp", "amp clock: follower not locked", None),
        ]);
        for a in &mut open.items {
            a.href = "#clock".into();
        }
        let strip = |t: Vec<Tile>| {
            let all = said(Vec::new(), t, &[], &open, (&rig(), true), &at);
            all.into_iter().map(|x| x.words).collect::<Vec<_>>()
        };
        let both = "not synchronized: dsg, amp";
        assert_eq!(strip(vec![clock(both)]), [both]);
        // One it leaves out is said beside it.
        let one = "not synchronized: dsg, amp-2";
        assert_eq!(
            strip(vec![clock(one)]),
            [one, "amp clock: follower not locked"]
        );
        assert_eq!(strip(Vec::new()).len(), 2);
        // Many at once are one alarm no name stands for.
        let all = alarms(vec![alarm(
            "clocks",
            "3 clocks lost their lock: a, b, c",
            None,
        )]);
        let t = vec![clock("dsync not locked: cam3")];
        let all = said(Vec::new(), t, &[], &all, (&rig(), true), &at);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn the_strip_lists_six_at_most_and_amber_only_while_nothing_is_red() {
        let counts = |bad: usize, warn: usize| {
            let all: Vec<Said> = (0..bad + warn)
                .map(|i| Said {
                    bad: i < bad,
                    ..event(&format!("n{i}"), "x", "#map")
                })
                .collect();
            let (first, rest) = listed(&all);
            (first.len(), rest)
        };
        assert_eq!(counts(0, 0), (0, 0));
        assert_eq!(counts(0, 3), (3, 0));
        assert_eq!(counts(0, 8), (6, 2));
        assert_eq!(counts(1, 3), (1, 3));
        assert_eq!(counts(8, 1), (6, 3));
    }
}
