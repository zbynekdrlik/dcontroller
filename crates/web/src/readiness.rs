//! The venue's event set on the Map (#294, owner 18.12.2026: the stage
//! display, the shading notebook and resolume-pp were off during a rig
//! test and nothing said so): `tile-event` shows while anything the event
//! needs is off or not doing its job (`mapstrip::shows`), red, its
//! headline the counts, its sub each one by name with why, its link the
//! first one's box on the Map; and each one's own box (its service, its
//! Dante device, absent too, its video node) or video line is red with
//! its words where it stands ([`with_readiness`]). Pure: the words come
//! from `/api/readiness`, which the server judges.

use dcontroller_api::{ReadKind, Readiness, ReadyItem, ReadyState};

use crate::map::{self, Graph, Sel, State};
use crate::pages::Tile;

/// The tile's words for a state that is not ok.
fn word(state: ReadyState) -> &'static str {
    match state {
        ReadyState::Off => "off",
        ReadyState::Idle => "not working",
        ReadyState::Ok => "ok",
    }
}

/// Where a click on the tile goes: the first entry not ok, as its box on
/// the Map (a service, a Dante device or video node, a video line).
fn href(item: Option<&ReadyItem>) -> String {
    let Some(i) = item else {
        return "#map".to_owned();
    };
    let target = i.read.target.clone();
    match i.read.kind {
        ReadKind::Service => Sel::Service { id: target },
        ReadKind::Device | ReadKind::Video => Sel::Device { name: target },
        ReadKind::VideoLine => Sel::Video { id: target },
    }
    .hash()
}

/// The strip's event tile: `None` while the box names no event set; `ok`
/// (hidden by `mapstrip::shows`) while every entry is; else `bad` with
/// the counts (`2 off · 1 not working`) and each entry not ok by name and
/// why, in the config's order.
pub fn tile(r: &Readiness) -> Option<Tile> {
    if r.items.is_empty() {
        return None;
    }
    let not_ok: Vec<&ReadyItem> = r.not_ok().collect();
    let count = |s: ReadyState| not_ok.iter().filter(|i| i.state == s).count();
    let value = match (count(ReadyState::Off), count(ReadyState::Idle)) {
        (0, 0) => format!("{} ready", r.items.len()),
        (off, 0) => format!("{off} off"),
        (0, idle) => format!("{idle} not working"),
        (off, idle) => format!("{off} off · {idle} not working"),
    };
    let sub = if not_ok.is_empty() {
        "every machine and screen on".to_owned()
    } else {
        not_ok
            .iter()
            .map(|i| format!("{} {}: {}", i.name, word(i.state), i.why))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value,
        sub,
        class: if not_ok.is_empty() { "ok" } else { "bad" },
        href: href(not_ok.first().copied()),
    })
}

/// An entry's words on its box, its row and its line: `<name>: <why>`
/// (its state's word when the judge gave no why).
pub fn box_words(i: &ReadyItem) -> String {
    let why = if i.why.is_empty() {
        word(i.state)
    } else {
        i.why.as_str()
    };
    format!("{}: {why}", i.name)
}

/// Each entry not ok on what its read names on the Map (#294): a service
/// on its box (by its id), a Dante device on its box, absent too (by its
/// name, `map::node_of`), a video node on its box, as `Node.ready`, which
/// `views::node_state` makes bad (off or not doing its job alike: the
/// event needs it), so a PC's row says it too (run before the machines);
/// a video line on its line (`Sel::Video`), at least bad, the item's why
/// its words while that makes its state (as `services::merge` does for a
/// sender), its name and why in its hover. An entry the Map draws no box
/// or line for changes nothing (the strip still says it); an entry ok
/// changes nothing.
pub fn with_readiness(g: &mut Graph, items: &[ReadyItem]) {
    for item in items.iter().filter(|i| i.state != ReadyState::Ok) {
        let target = item.read.target.as_str();
        let at = match item.read.kind {
            ReadKind::Service => map::service_node_of(g, target),
            ReadKind::Device => map::node_of(g, target),
            ReadKind::Video => map::video_node_of(g, target),
            ReadKind::VideoLine => {
                on_line(g, item);
                continue;
            }
        };
        if let Some(b) = at {
            g.nodes[b].ready.push(box_words(item));
        }
    }
}

/// A video line's entry on its line, when the Map draws it.
fn on_line(g: &mut Graph, item: &ReadyItem) {
    let Some(e) = g
        .edges
        .iter_mut()
        .find(|e| matches!(&e.sel, Sel::Video { id } if *id == item.read.target))
    else {
        return;
    };
    if e.state < State::Bad {
        let why = if item.why.is_empty() {
            word(item.state).to_owned()
        } else {
            item.why.clone()
        };
        e.state = State::Bad;
        e.words = Some(why.clone());
        e.trouble = Some(why);
    }
    e.title.push_str(&format!(" · {}", box_words(item)));
}

/// A box's hover (`title`): its own, then each entry not ok it is on a
/// line of its own (#294: the whole words; the box cuts them).
pub fn with_hover(n: &map::Node, hover: String) -> String {
    n.ready
        .iter()
        .fold(hover, |all, words| format!("{all}\n{words}"))
}

/// Failed reads of `/api/readiness` in a row after which the tile says
/// the set is not read: two of the page's 10 s reads, so a server
/// restart's one failed read is no colour (web.md: what passes by itself
/// is no alarm until it lasts).
pub const MISSES: u32 = 2;

/// The page's answers of `/api/readiness`: the newest good one, and the
/// failed reads in a row since it with the newest error.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    pub last: Option<Readiness>,
    pub misses: u32,
    pub error: Option<String>,
}

impl Now {
    /// After one more read.
    pub fn after(&self, read: Result<Readiness, String>) -> Self {
        match read {
            Ok(r) => Self {
                last: Some(r),
                misses: 0,
                error: None,
            },
            Err(e) => Self {
                last: self.last.clone(),
                misses: self.misses.saturating_add(1),
                error: Some(e),
            },
        }
    }

    /// The answer the page shows: the newest good one until [`MISSES`]
    /// reads in a row failed, then none (the tile says "not read", and no
    /// box keeps an entry no read says any more).
    pub fn shown(&self) -> Option<&Readiness> {
        self.last.as_ref().filter(|_| self.misses < MISSES)
    }

    /// The strip's tile: the newest good answer's ([`tile`]); amber "not
    /// read" ([`unread`]) once [`MISSES`] reads in a row failed, unless the
    /// newest good answer named no event set (a box without one never
    /// shows the tile).
    pub fn tile(&self) -> Option<Tile> {
        let named = self.last.as_ref().is_none_or(|r| !r.items.is_empty());
        match &self.error {
            Some(e) if self.misses >= MISSES && named => Some(unread(e)),
            _ => self.last.as_ref().and_then(tile),
        }
    }
}

/// The event tile while `/api/readiness` does not read: amber, the error
/// in its sub, so a read that fails never looks like a ready event.
pub fn unread(error: &str) -> Tile {
    Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value: "not read".to_owned(),
        sub: error.to_owned(),
        class: "warn",
        href: "#map".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::ReadyRead;

    fn item(name: &str, state: ReadyState, why: &str, kind: ReadKind, target: &str) -> ReadyItem {
        ReadyItem {
            name: name.into(),
            state,
            why: why.into(),
            read: ReadyRead {
                kind,
                target: target.into(),
                pointer: None,
            },
        }
    }

    fn set(items: Vec<ReadyItem>) -> Readiness {
        Readiness { items }
    }

    #[test]
    fn no_event_set_no_tile_and_all_ready_is_ok_so_the_strip_hides_it() {
        assert!(tile(&Readiness::default()).is_none());
        let t = tile(&set(vec![
            item("cam4", ReadyState::Ok, "answers", ReadKind::Video, "cam4"),
            item(
                "desk",
                ReadyState::Ok,
                "on the Dante network",
                ReadKind::Device,
                "desk",
            ),
        ]))
        .unwrap();
        assert_eq!((t.id, t.class), ("tile-event", "ok"));
        assert_eq!(t.value, "2 ready");
        assert!(!crate::mapstrip::shows(t.id, t.class));
    }

    #[test]
    fn the_tile_counts_what_is_off_and_names_each_with_why_red_linking_the_first() {
        let r = set(vec![
            item(
                "resolume-pp",
                ReadyState::Ok,
                "on the Dante network",
                ReadKind::Device,
                "songplayer-pp",
            ),
            item(
                "stage display",
                ReadyState::Off,
                "no answer: connection refused",
                ReadKind::Service,
                "10.77.8.50:8792",
            ),
            item(
                "shading notebook",
                ReadyState::Idle,
                "/panels/grading-pp/live is false, wanted true",
                ReadKind::Service,
                "strih-pp:8770",
            ),
            item(
                "resolume-pp graphics",
                ReadyState::Idle,
                "no frames received in the newest read",
                ReadKind::VideoLine,
                "ndi:strih-pp:CG-obs",
            ),
        ]);
        let t = tile(&r).unwrap();
        assert_eq!(
            (t.id, t.class, t.title.as_str()),
            ("tile-event", "bad", "Event")
        );
        assert!(crate::mapstrip::shows(t.id, t.class));
        assert_eq!(t.value, "1 off · 2 not working");
        assert_eq!(
            t.sub,
            "stage display off: no answer: connection refused · \
             shading notebook not working: /panels/grading-pp/live is false, wanted true · \
             resolume-pp graphics not working: no frames received in the newest read"
        );
        assert_eq!(t.href, "#map/service/10.77.8.50%3A8792");
        // One kind of trouble alone: its count alone.
        let off = set(vec![item(
            "stage display",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "stage-pp",
        )]);
        assert_eq!(tile(&off).unwrap().value, "1 off");
        let idle = set(r.items[2..].to_vec());
        let t = tile(&idle).unwrap();
        assert_eq!(t.value, "2 not working");
        assert_eq!(t.href, "#map/service/strih-pp%3A8770");
    }

    #[test]
    fn reads_that_keep_failing_are_an_amber_tile_never_a_ready_event() {
        let off = item(
            "stage display",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "stage-pp",
        );
        let failed = || Err::<Readiness, String>("server answered 500".into());
        // A good answer, then one failed read (a server restart): the
        // good answer's tile stays.
        let now = Now::default().after(Ok(set(vec![off.clone()])));
        let one = now.after(failed());
        assert_eq!(one.tile().unwrap().value, "1 off");
        // Two in a row: amber, the error in its sub.
        let two = one.after(failed());
        let t = two.tile().unwrap();
        assert_eq!(
            (t.id, t.class, t.value.as_str(), t.sub.as_str()),
            ("tile-event", "warn", "not read", "server answered 500")
        );
        assert!(crate::mapstrip::shows(t.id, t.class));
        // Read again: its words again, the misses gone.
        let back = two.after(Ok(set(vec![off])));
        assert_eq!(
            (back.misses, back.tile().unwrap().value.as_str()),
            (0, "1 off")
        );
        // Never read at all: amber after the same two.
        assert!(Now::default().after(failed()).tile().is_none());
        assert_eq!(
            Now::default()
                .after(failed())
                .after(failed())
                .tile()
                .unwrap()
                .class,
            "warn"
        );
        // A box with no event set never shows the tile, failing or not.
        let none = Now::default().after(Ok(Readiness::default()));
        assert!(none.tile().is_none());
        assert!(
            none.after(failed())
                .after(failed())
                .after(failed())
                .tile()
                .is_none()
        );
    }

    #[test]
    fn the_tile_links_the_first_one_as_its_box_on_the_map() {
        let first = |kind: ReadKind, target: &str| {
            tile(&set(vec![item("x", ReadyState::Off, "off", kind, target)]))
                .unwrap()
                .href
        };
        assert_eq!(first(ReadKind::Device, "stage-pp"), "#map/device/stage-pp");
        assert_eq!(first(ReadKind::Video, "cam4"), "#map/device/cam4");
        assert_eq!(
            first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs"),
            "#map/video/ndi%3Astrih-pp%3ACG-obs"
        );
        // Each hash is one the Map reads back as that box or line.
        assert_eq!(
            Sel::from_hash(&first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs")),
            Some(Sel::Video {
                id: "ndi:strih-pp:CG-obs".into()
            })
        );
        assert_eq!(
            Sel::from_hash(&first(ReadKind::Service, "10.77.8.50:8792")),
            Some(Sel::Service {
                id: "10.77.8.50:8792".into()
            })
        );
    }

    // ---- Each entry on its own box or line (#294, owner 18.12.2026: with
    // the rig on, the Map says each missing machine where it stands). The
    // rig fixture: Dante devices desk, player, bridge and the absent
    // `gone`; video nodes cam1, cam2, strih with lines v1 (cam1) and v2
    // (cam2); services vdisplay 10.0.7.21:9000 (under desk) and the
    // intercom hub 10.9.9.9:8790. ----

    use crate::map::machines::rows;
    use crate::map::testkit::{machine_rig_with, rig};
    use crate::map::{Layer, NodeKind};

    fn rig_with(items: &[ReadyItem]) -> Graph {
        let mut g = rig();
        with_readiness(&mut g, items);
        g
    }

    const TV: &str = r#"/stage_displays/tv1/health is "bad", wanted "ok""#;

    #[test]
    fn each_kind_of_read_lands_on_its_own_box_bad_with_its_words() {
        let g = rig_with(&[
            // The stage display: presenter answers, its own health ok, the
            // TV's field not as the event needs it.
            item(
                "stage display",
                ReadyState::Idle,
                TV,
                ReadKind::Service,
                "10.9.9.9:8790",
            ),
            item(
                "mixer",
                ReadyState::Off,
                "not on the Dante network",
                ReadKind::Device,
                "DESK",
            ),
            item(
                "stage",
                ReadyState::Off,
                "not on the Dante network",
                ReadKind::Device,
                "gone",
            ),
            item(
                "cam1",
                ReadyState::Off,
                "not read: timed out",
                ReadKind::Video,
                "cam1",
            ),
        ]);
        let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
        let desk = map::node_of(&g, "desk").unwrap();
        let gone = map::node_of(&g, "gone").unwrap();
        let cam1 = map::video_node_of(&g, "cam1").unwrap();
        assert_eq!(g.nodes[hub].health, Some(State::Ok), "its own health stays");
        assert_eq!(
            map::node_state(&g, hub),
            (State::Bad, format!("stage display: {TV}"))
        );
        assert_eq!(
            map::node_state(&g, desk),
            (State::Bad, "mixer: not on the Dante network".to_owned())
        );
        // An absent device is its box too (no colour of its own before).
        assert_eq!(g.nodes[gone].kind, NodeKind::Missing);
        assert_eq!(
            map::node_state(&g, gone),
            (State::Bad, "stage: not on the Dante network".to_owned())
        );
        assert_eq!(
            map::node_state(&g, cam1),
            (State::Bad, "cam1: not read: timed out".to_owned())
        );
        for (i, n) in g.nodes.iter().enumerate() {
            assert_eq!(
                n.ready.is_empty(),
                ![hub, desk, gone, cam1].contains(&i),
                "{}",
                n.name
            );
            assert!(map::in_trouble(&g, i) || n.ready.is_empty(), "{}", n.name);
        }
        // Idle (answers, not doing its job) is as bad as off: the event
        // needs it. A judge with no why says the state's word.
        let g = rig_with(&[item("cam2", ReadyState::Idle, "", ReadKind::Video, "cam2")]);
        let cam2 = map::video_node_of(&g, "cam2").unwrap();
        assert_eq!(
            map::node_state(&g, cam2),
            (State::Bad, "cam2: not working".to_owned())
        );
    }

    #[test]
    fn a_box_already_in_trouble_takes_the_worse_and_says_both() {
        let mut g = rig();
        let cam1 = map::video_node_of(&g, "cam1").unwrap();
        let desk = map::node_of(&g, "desk").unwrap();
        let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
        g.nodes[cam1].capture = Some(("capture 2 lost".into(), State::Warn));
        g.nodes[desk].badge = Some(("clock unlocked".into(), false));
        g.nodes[hub].health = Some(State::Warn);
        with_readiness(
            &mut g,
            &[
                item(
                    "cam1",
                    ReadyState::Idle,
                    "health bad: black",
                    ReadKind::Video,
                    "cam1",
                ),
                item("mixer", ReadyState::Off, "off", ReadKind::Device, "desk"),
                // Two TVs of one presenter: both on its box, in order.
                item(
                    "stage",
                    ReadyState::Idle,
                    TV,
                    ReadKind::Service,
                    "10.9.9.9:8790",
                ),
                item(
                    "lobby",
                    ReadyState::Off,
                    "no answer",
                    ReadKind::Service,
                    "10.9.9.9:8790",
                ),
            ],
        );
        assert_eq!(
            map::node_state(&g, cam1),
            (
                State::Bad,
                "cam1: health bad: black · capture 2 lost".to_owned()
            )
        );
        assert_eq!(
            map::node_state(&g, desk),
            (State::Bad, "mixer: off · clock unlocked".to_owned())
        );
        // A bare state word ("warn") says nothing more.
        assert_eq!(
            map::node_state(&g, hub),
            (State::Bad, format!("stage: {TV} · lobby: no answer"))
        );
        // A service that does not answer keeps its word after them.
        let mut g = rig();
        let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
        g.nodes[hub].unreachable = true;
        with_readiness(
            &mut g,
            &[item(
                "intercom",
                ReadyState::Off,
                "no answer",
                ReadKind::Service,
                "10.9.9.9:8790",
            )],
        );
        assert_eq!(
            map::node_state(&g, hub),
            (State::Bad, "intercom: no answer · unreachable".to_owned())
        );
    }

    #[test]
    fn a_video_line_is_bad_with_its_why_and_a_line_already_bad_keeps_its_own_words() {
        let why = "no frames received in the newest read";
        let mut g = rig();
        let at = |g: &Graph, id: &str| {
            g.edges
                .iter()
                .position(|e| e.sel == Sel::Video { id: id.into() })
                .unwrap()
        };
        let (v1, v2) = (at(&g, "v1"), at(&g, "v2"));
        g.edges[v1].state = State::Bad;
        g.edges[v1].words = Some("25 fps".into());
        g.edges[v1].trouble = Some("25 fps".into());
        let title = g.edges[v2].title.clone();
        assert!(g.edges[v2].state < State::Bad);
        with_readiness(
            &mut g,
            &[
                item("graphics", ReadyState::Idle, why, ReadKind::VideoLine, "v2"),
                item(
                    "cam1 line",
                    ReadyState::Off,
                    "not reported for 45 s",
                    ReadKind::VideoLine,
                    "v1",
                ),
            ],
        );
        let e = &g.edges[v2];
        assert_eq!(
            (e.state, e.words.as_deref(), e.wrong()),
            (State::Bad, Some(why), Some(why))
        );
        assert_eq!(e.title, format!("{title} · graphics: {why}"));
        let e = &g.edges[v1];
        assert_eq!((e.state, e.words.as_deref()), (State::Bad, Some("25 fps")));
        assert!(e.title.ends_with(" · cam1 line: not reported for 45 s"));
        // No box takes a line's entry; the connections tile counts it as a
        // video line in trouble with its words.
        assert!(g.nodes.iter().all(|n| n.ready.is_empty()));
        assert!(map::health(&g).quality.contains(&(
            "cam2 → strih".to_owned(),
            why.to_owned(),
            State::Bad
        )));
        // Drawn on the Video view: red, its why on its label.
        let v = map::only(&g, Layer::Video);
        let svg = map::svg(&v, &map::layout(&v), None);
        assert!(
            svg.contains(&format!(r#"<tspan class="trouble bad">{why}</tspan>"#)),
            "{svg}"
        );
    }

    #[test]
    fn an_entry_ok_or_one_the_map_draws_nothing_for_changes_nothing() {
        let before = rig();
        let mut g = before.clone();
        with_readiness(
            &mut g,
            &[
                item(
                    "hub",
                    ReadyState::Ok,
                    "answers, health ok",
                    ReadKind::Service,
                    "10.9.9.9:8790",
                ),
                item(
                    "mixer",
                    ReadyState::Ok,
                    "on the Dante network",
                    ReadKind::Device,
                    "desk",
                ),
                item("cam1", ReadyState::Ok, "answers", ReadKind::Video, "cam1"),
                item(
                    "line",
                    ReadyState::Ok,
                    "30 frames received",
                    ReadKind::VideoLine,
                    "v1",
                ),
                // Not on the Map: no box, no line of that kind and name.
                item(
                    "tv",
                    ReadyState::Off,
                    "no answer",
                    ReadKind::Service,
                    "10.1.1.1:80",
                ),
                item(
                    "pc",
                    ReadyState::Off,
                    "not on the Dante network",
                    ReadKind::Device,
                    "nobody",
                ),
                item(
                    "cam9",
                    ReadyState::Off,
                    "not in the video node list",
                    ReadKind::Video,
                    "cam9",
                ),
                item(
                    "graphics",
                    ReadyState::Off,
                    "no video node reports it",
                    ReadKind::VideoLine,
                    "v9",
                ),
                // Each kind finds only its own kind of box: a video node
                // is no Dante device, a Dante device no video node, a leg's
                // box (screen-1) neither.
                item("x", ReadyState::Off, "off", ReadKind::Device, "cam1"),
                item("y", ReadyState::Off, "off", ReadKind::Video, "desk"),
                item("z", ReadyState::Off, "off", ReadKind::Device, "screen-1"),
            ],
        );
        assert_eq!(g, before);
    }

    #[test]
    fn a_lone_box_says_it_on_its_third_line_cut_and_whole_in_its_hover() {
        let words = "stage display: not on the Dante network";
        let g = rig_with(&[item(
            "stage display",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "gone",
        )]);
        let a = map::only(&g, Layer::Audio);
        let svg = map::svg(&a, &map::layout(&a), None);
        assert!(
            svg.contains(r#"<g class="node missing bad" data-testid="map-node" data-node="gone""#),
            "{svg}"
        );
        assert!(
            svg.contains(r#"data-testid="map-node-ready""#)
                && svg.contains(">stage display: not on the Dante…</text>"),
            "{svg}"
        );
        assert!(
            svg.contains(&format!(
                r##"data-sel="#map/device/gone"><title>{}</title>"##,
                map::esc(&format!("gone\n{words}"))
            )),
            "{svg}"
        );
        assert_eq!(svg.matches(r#"data-testid="map-node-ready""#).count(), 1);
        // A box with none says nothing of it.
        let svg = map::svg(
            &map::only(&rig(), Layer::Audio),
            &map::layout(&map::only(&rig(), Layer::Audio)),
            None,
        );
        assert!(!svg.contains("map-node-ready"), "{svg}");
    }

    #[test]
    fn a_pc_row_says_it_in_red_under_its_row_and_its_frame_is_bad() {
        // The vdisplay under the desk is a row of `strih`, switched off,
        // and the event needs it (its row read before the machines, as the
        // page does).
        let g = machine_rig_with(|g| {
            let vd = map::service_node_of(g, "10.0.7.21:9000").unwrap();
            g.nodes[vd].off = true;
            with_readiness(
                g,
                &[item(
                    "screen",
                    ReadyState::Off,
                    "switched off",
                    ReadKind::Service,
                    "10.0.7.21:9000",
                )],
            );
        });
        let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        let m = map::machine_node_of(&g, "strih").unwrap();
        assert_eq!(map::machine_of(&g, vd), Some(m));
        assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Bad));
        assert_eq!(rows::shown_state(&g, vd), State::Bad);
        let under: Vec<rows::Under> = rows::entries(&g, m)
            .into_iter()
            .find(|e| e.node == vd)
            .unwrap()
            .under;
        assert_eq!(
            under,
            [rows::Under {
                state: State::Bad,
                text: "screen: switched off".into()
            }]
        );
        let (state, words) = map::node_state(&g, m);
        assert_eq!(state, State::Bad);
        assert!(
            words.contains("vdisplay 1.0: screen: switched off"),
            "{words}"
        );
        assert!(map::in_trouble(&g, m));
        // Drawn: the row red (its word, the line under it), its dot still
        // hollow (it is off), the frame red, the words whole in its hover.
        let a = map::only(&g, Layer::Audio);
        let svg = map::svg(&a, &map::layout(&a), None);
        let row = svg
            .split("<g ")
            .find(|t| t.contains(r#"data-node="10.0.7.21:9000""#) && t.contains(" row"))
            .unwrap();
        let classes: Vec<&str> = row.split('"').nth(1).unwrap().split(' ').collect();
        assert_eq!(classes, ["node", "service", "row", "bad", "off"], "{row}");
        assert!(row.contains(r#"<circle class="dot off""#), "{row}");
        assert!(
            row.contains(r#"<text class="badge bad" data-testid="map-row-words""#)
                && row.contains(">off</text>"),
            "{row}"
        );
        assert!(
            row.contains(r#"<text class="why bad" data-testid="map-row-why""#)
                && row.contains(">screen: switched off</text>"),
            "{row}"
        );
        assert!(row.contains("screen: switched off</title>"), "{row}");
        assert!(svg.contains(r#"<g class="node machine bad""#), "{svg}");
    }

    #[test]
    fn a_row_off_or_offline_is_grey_until_the_event_needs_it() {
        let mut g = rig();
        let gone = map::node_of(&g, "gone").unwrap();
        let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        for name in ["van", "rack"] {
            g.nodes.push(map::Node::new(
                name,
                NodeKind::Machine,
                [String::new(), String::new()],
            ));
        }
        let (van, rack) = (g.nodes.len() - 2, g.nodes.len() - 1);
        g.nodes[vd].of = Some(van);
        g.nodes[vd].off = true;
        g.nodes[gone].of = Some(rack);
        assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Unknown));
        assert_eq!(
            rows::row_word(&g, gone),
            ("offline".to_owned(), State::Unknown)
        );
        assert_eq!(rows::summary(&g, van), ("off".to_owned(), "off"));
        assert!(!map::in_trouble(&g, rack));
        g.nodes[vd].ready = vec!["screen: switched off".into()];
        g.nodes[gone].ready = vec!["stage: not on the Dante network".into()];
        assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Bad));
        assert_eq!(rows::row_word(&g, gone), ("offline".to_owned(), State::Bad));
        // Every row off: the head says "off", red.
        assert_eq!(rows::summary(&g, van), ("off".to_owned(), "bad"));
        assert!(map::in_trouble(&g, rack));
        assert_eq!(
            rows::entries(&g, rack)[0].under,
            [rows::Under {
                state: State::Bad,
                text: "stage: not on the Dante network".into()
            }]
        );
    }

    #[test]
    fn the_boxes_follow_the_answer_the_tile_shows() {
        let r = set(vec![item(
            "tv",
            ReadyState::Off,
            "off",
            ReadKind::Device,
            "tv",
        )]);
        let failed = || Err::<Readiness, String>("server answered 500".into());
        let now = Now::default().after(Ok(r.clone()));
        assert_eq!(now.shown(), Some(&r));
        // One failed read (a server restart) keeps it, as the tile does.
        let one = now.after(failed());
        assert_eq!(one.shown(), Some(&r));
        // Two: the tile says "not read", and no box keeps an old entry.
        let two = one.after(failed());
        assert_eq!(two.shown(), None);
        assert_eq!(two.tile().unwrap().value, "not read");
        assert_eq!(two.after(Ok(r.clone())).shown(), Some(&r));
        assert_eq!(Now::default().shown(), None);
    }
}
