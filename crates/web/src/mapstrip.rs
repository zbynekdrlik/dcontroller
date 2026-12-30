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

/// Each view's troubles (#345), from the whole rig: what the strip lists
/// for the view shown and each view's button counts.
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

impl Said {
    /// `same` place's trouble told by another reader: the worse one's words
    /// are said, the other's are in the hover.
    fn join(&mut self, same: Said) {
        if self.hover.contains(&same.hover) {
            return;
        }
        let hover = format!("{}\n{}", self.hover, same.hover);
        if same.bad && !self.bad {
            *self = same;
        }
        self.hover = hover;
    }
}

/// Everything that is wrong, each place once, the red ones first (#454,
/// owner 30.12.2026: the head of the page said one trouble in three places):
/// the event set's entries, the rig's own troubles, every view's boxes and
/// lines in trouble (the head does not change with the view), and the open
/// alarms. `drawn`: whether the Map draws the line of a link; `when`: an
/// alarm's start as text.
pub fn said(
    event: Vec<Said>,
    rig: Vec<Tile>,
    found: &[(map::Layer, Vec<Problem>)],
    alarms: &crate::alarms::Line,
    drawn: &dyn Fn(&str) -> bool,
    when: &dyn Fn(i64) -> String,
) -> Vec<Said> {
    let rig = rig.into_iter().map(|t| Said {
        id: t.id,
        bad: t.class == "bad",
        name: t.title.to_owned(),
        hover: t.words.clone(),
        words: t.words,
        hash: t.href,
    });
    let boxes = found.iter().flat_map(|(_, p)| p).map(|p| Said {
        id: "map-problem",
        bad: p.state == map::State::Bad,
        name: p.name.clone(),
        words: crate::readiness::plain(&p.words).to_owned(),
        hash: p.hash.clone(),
        hover: p.words.clone(),
    });
    let stopped = alarms.stopped_min.map(|m| Said {
        id: "alarms-stopped",
        bad: true,
        name: "Alarms".to_owned(),
        words: format!("not judged for {m} min"),
        hash: "#map".to_owned(),
        hover: String::new(),
    });
    // A line's own state says its losses, and says first that they are over.
    let open = alarms.items.iter().filter(|a| !(a.lost && drawn(&a.href)));
    let open = open.map(|a| Said {
        id: "alarm-open",
        bad: true,
        name: String::new(),
        words: a.words.clone(),
        hash: a.href.clone(),
        hover: format!("{} · {} · {}", a.words, a.project, when(a.since)),
    });
    let mut all: Vec<Said> = Vec::new();
    let every = event.into_iter().chain(rig).chain(boxes);
    for x in every.chain(stopped).chain(open) {
        // A box or a line is one place; a page is one only for the clocks,
        // which the rig's own tile names all.
        let here = |y: &&mut Said| {
            y.hash == x.hash && (x.hash.starts_with("#map/") || y.id == "tile-clock")
        };
        match all.iter_mut().find(here) {
            Some(y) => y.join(x),
            None => all.push(x),
        }
    }
    all.sort_by_key(|x| !x.bad);
    all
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
    let alarms = expect_context::<crate::alarms::Open>().0.get();
    // The venue's event set (#294): each trouble by itself while it is due,
    // else one grey count.
    let event = m.ready.with(|now| {
        let r = now.shown();
        r.map(|r| all.with(|g| crate::readiness::due(r, g)))
            .unwrap_or_default()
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
    let drawn = |hash: &str| all.with(|g| g.edges.iter().any(|e| e.sel.hash() == hash));
    let wrong = found.with(|f| said(event, rig, f, &alarms, &drawn, &pages::time_text));
    let good = wrong
        .is_empty()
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
            {on_air}{list}{count.map(Tile::view)}{rest}{good}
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
    use mcontrol_api::VideoReport;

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

    fn alarm(words: &str, href: &str) -> Item {
        Item {
            words: words.into(),
            href: href.into(),
            project: "vstack".into(),
            since: 1_000,
            lost: words.contains("never arrived"),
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
            id: "map-problem",
            bad: true,
            name: name.into(),
            words: words.into(),
            hash: hash.into(),
            hover: format!("{name} not working: health bad: {words}"),
        }
    }

    fn clock() -> Tile {
        Tile {
            id: "tile-clock",
            title: "Clock",
            words: "dsg, amp not locked".into(),
            class: "bad",
            href: "#clock".into(),
            hover: String::new(),
        }
    }

    fn at(unix: i64) -> String {
        format!("at {unix}")
    }

    /// Name and words of each, in order.
    fn texts(all: &[Said]) -> Vec<(&str, &str)> {
        all.iter()
            .map(|x| (x.name.as_str(), x.words.as_str()))
            .collect()
    }

    #[test]
    fn a_trouble_three_readers_tell_is_said_once_the_red_ones_first() {
        // PP, 30.12.2026, 18:48 (#454): cam1 off stood in the event's tile,
        // in the red line of the alarms and in the list of the view's boxes.
        let cam = "#map/service/cam1%3A8896";
        let tally = "#map/service/cam1%3A8780";
        let line = "#map/video/jxs%3Astrih-pp%3Acam7";
        let lost = || problem(State::Bad, "cam7 → strih-pp", "102 never arrived", line);
        let video = vec![
            lost(),
            problem(State::Warn, "cam1", "no tally light", tally),
            problem(State::Warn, "cam1 vcapture", "capture 5 lost (1 h)", cam),
        ];
        // The same line in another view.
        let found = [(Layer::Video, video), (Layer::Intercom, vec![lost()])];
        let open = alarms(vec![
            alarm("cam7 → strih-pp: never arrived 102 · late 0", line),
            alarm("cam1 not working: health bad: the picture is black", cam),
        ]);
        let drawn = |hash: &str| hash == line;
        let of = vec![event("cam1", "the picture is black", cam)];
        let all = said(of, Vec::new(), &found, &open, &drawn, &at);
        assert_eq!(
            texts(&all),
            [
                ("cam1", "the picture is black"),
                ("cam7 → strih-pp", "102 never arrived"),
                ("cam1", "no tally light"),
            ]
        );
        // What else its box says is in its hover.
        let hover = &all[0].hover;
        assert!(hover.contains("\ncapture 5 lost (1 h)"), "{hover}");
        // Amber waits behind the button while something is red.
        let (first, rest) = listed(&all);
        assert_eq!((first.len(), rest), (2, 1));
    }

    #[test]
    fn an_open_alarm_the_map_does_not_say_is_said_in_the_strip() {
        let line = "#map/video/jxs%3Ab%3Acam4";
        let amp = problem(State::Warn, "amp", "late 3", "#map/device/amp");
        let found = [(Layer::Audio, vec![amp])];
        let open = Line {
            stopped_min: Some(3),
            ..alarms(vec![
                alarm("video network: not read", "#map"),
                alarm("Dante list: empty", "#map"),
                alarm("cam4 → b: never arrived 9", line),
                alarm("amp: receives nothing", "#map/device/amp"),
            ])
        };
        let all = said(Vec::new(), Vec::new(), &found, &open, &|_| false, &at);
        assert_eq!(
            texts(&all),
            [
                // Red by its alarm, amber by its box: the worse is said.
                ("", "amp: receives nothing"),
                ("Alarms", "not judged for 3 min"),
                ("", "video network: not read"),
                ("", "Dante list: empty"),
                ("", "cam4 → b: never arrived 9"),
            ]
        );
        assert!(all.iter().all(|x| x.bad));
        assert!(all[0].hover.contains("late 3"));
        // The line is on the Map and good again: its losses are over.
        let all = said(Vec::new(), Vec::new(), &[], &open, &|h| h == line, &at);
        assert!(!texts(&all).iter().any(|t| t.1.contains("cam4")));
    }

    #[test]
    fn the_clocks_alarms_are_the_clock_tiles_and_two_ports_are_two() {
        let none = |_: &str| false;
        let open = alarms(vec![
            alarm("dsg clock: not locked", "#clock"),
            alarm("amp clock: not locked", "#clock"),
        ]);
        let all = said(Vec::new(), vec![clock()], &[], &open, &none, &at);
        assert_eq!(texts(&all), [("Clock", "dsg, amp not locked")]);
        assert_eq!(all[0].id, "tile-clock");
        // No tile names them: each is said.
        let all = said(Vec::new(), Vec::new(), &[], &open, &none, &at);
        assert_eq!(all.len(), 2);
        // Two wired links have one page and are two troubles.
        let links = vec![
            event("cam1 link", "10 Mbit/s", "#switches"),
            event("cam2 link", "10 Mbit/s", "#switches"),
        ];
        let all = said(links, Vec::new(), &[], &Line::default(), &none, &at);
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
