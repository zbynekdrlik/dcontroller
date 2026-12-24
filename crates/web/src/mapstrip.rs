//! The Map's status strip (#122 step 3) in the page head's row. Since #345
//! (owner 24.12.2026: "ked by som aj chcel vediet ze co tak je to
//! odrezane") it is what is wrong, in whole words: the rig's own troubles
//! (its clock, its network, its event set …), then the chosen view's boxes
//! and lines in trouble, each a link to where it is seen; with none, one
//! green word. Nothing fine is said, nothing is cut: the strip wraps.

use super::*;
use crate::map::problems::{Problem, problems};
use crate::mappage::MapCtl;
use crate::pages::Tile;

/// The view's troubles the strip lists before "N more".
const FIRST: usize = 6;

/// Each view's troubles (#345), from the whole rig: what the strip lists
/// for the view shown and each view's button counts.
pub fn by_view(
    all: &map::Graph,
    video: Option<&dcontroller_api::VideoReport>,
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
/// the view's connections are good, and how many sources a receiver takes
/// from are off, so that green never stands for the whole rig while half of
/// it is dark. `None`: the view has no connection.
pub fn calm(g: &map::Graph) -> Option<(String, &'static str)> {
    if g.edges.is_empty() {
        return None;
    }
    let count = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let ok = g.edges.iter().filter(|e| e.state == map::State::Ok).count();
    let off = |i: usize| g.nodes[i].kind == map::NodeKind::Missing;
    let sources = (0..g.nodes.len())
        .filter(|&i| off(i) && g.edges.iter().any(|e| e.from == i && !off(e.to)))
        .count();
    let (good, class) = match count(ok, "connection") {
        Some(good) => (format!("{good} good"), "ok"),
        None => ("nothing measured yet".to_owned(), "idle"),
    };
    let words = match count(sources, "source") {
        Some(sources) => format!("{good} · {sources} off"),
        None => good,
    };
    Some((words, class))
}

/// The strip: the rig's own tiles in trouble (a PC by its machine's name in
/// `all`, the whole rig), then the troubles of the view shown (`graph`;
/// `found`; the first [`FIRST`] until `more`), else its calm word.
pub fn strip(
    all: Memo<map::Graph>,
    graph: Memo<map::Graph>,
    found: Memo<Vec<(map::Layer, Vec<Problem>)>>,
    more: RwSignal<bool>,
) -> AnyView {
    let ctl = expect_context::<Ctl>();
    let m = expect_context::<MapCtl>();
    let Some(Ok(d)) = ctl.devices.get() else {
        return ().into_any();
    };
    // The venue's event set (#294) first, then the rig's own troubles that
    // no box and no line says.
    let event = m.ready.with(crate::readiness::Now::tile);
    let pc = |node: &str| {
        all.with(|g| map::machines::at(g, node).map(str::to_owned))
            .unwrap_or_else(|| clock::pc_name(&d, node))
    };
    let rig = expect_context::<Clk>()
        .0
        .with(|c| pages::rig_troubles(&d, c.as_ref().and_then(|c| c.as_ref().ok()), &pc));
    let mdns = expect_context::<crate::MdnsNow>().0.with(|x| {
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
    });
    let tiles: Vec<Tile> = event.into_iter().chain(rig).chain(mdns).collect();
    let here: Vec<Problem> = found.with(|f| {
        f.iter()
            .find(|(l, _)| *l == m.layer.get())
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    });
    let wrong = tiles.iter().any(|t| t.class != "idle") || !here.is_empty();
    let good = (!wrong)
        .then(|| graph.with(calm))
        .flatten()
        .map(|(words, class)| view! { <span class=format!("tile {class}") data-testid="tile-good">{words}</span> });
    let rest = here.len().saturating_sub(FIRST);
    let shown = if more.get() { here.len() } else { FIRST };
    let list = here
        .into_iter()
        .take(shown)
        .map(|p| {
            view! {
                <a class=format!("tile {}", p.state.class()) data-testid="map-problem" href=p.hash>
                    <span class="tile-title">{p.name}</span>
                    <span class="tile-value">{p.words}</span>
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
            {tiles.into_iter().map(Tile::view).collect_view()}
            {list}{rest}{good}
        </section>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::{by_view, calm};
    use crate::map::testkit::{machine_rig, rig};
    use crate::map::{Graph, Layer, State, only};
    use dcontroller_api::VideoReport;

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
}
