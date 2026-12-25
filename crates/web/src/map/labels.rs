//! Which lines keep their label, and where it sits (#206, owner 7.12.2026).
//!
//! At rest a good line has no label (#345, owner 25.12.2026: a latency is
//! shown only while its line is brought forward), one in trouble says only
//! what is wrong. The line pointed at or chosen, and every line of the box
//! pointed at or chosen, says its latency (a bridge its hold; a rig
//! service's leg has none, #206) where it fits: on the canvas, off every
//! box, place's name and label already kept; the lines in trouble go first,
//! and lie over another label before they are dropped. Pure: the layout gives each line its [`Spots`], the
//! drawing asks [`of`] which labels to draw.

use std::borrow::Borrow;

use super::{Edge, Graph, Placed, Rect, Sel, State, esc};

/// A label's height.
pub const HEIGHT: f64 = 18.0;

/// A letter of a place's name (`.col-title`: capitals, spaced).
const TITLE_LETTER: f64 = 10.0;

/// Where a line's label may sit, best first (each a centre), and its width.
#[derive(Debug, Clone, PartialEq)]
pub struct Spots {
    pub at: Vec<(f64, f64)>,
    pub w: f64,
    /// The same without what is wrong, for a line in trouble whose whole
    /// label has no room (#345); `None`: it has no shorter one.
    pub short: Option<Box<Spots>>,
}

/// A line's claim on room for its label: the first served first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// The line the mouse points at (#345: how a latency is read): shown
    /// wherever no box cuts it, never under another label.
    Pointed,
    /// In trouble (warn or bad): shown wherever no box cuts it.
    Trouble,
    /// A line of the box pointed at or chosen, or the chosen line.
    Focus,
    Rest,
}

/// How far a label may move off its line to find room: on it first, then
/// a line's height at a time above and below.
const OFF_LINE: [f64; 9] = [0.0, 20.0, -20.0, 40.0, -40.0, 60.0, -60.0, 80.0, -80.0];
/// How many of them still read as at the line.
const NEAR: usize = 3;

/// The labels kept, per line (`None`: not drawn). `ranks[k]` is line `k`'s
/// claim; within a rank the widest goes first (it has the fewest places),
/// then the graph's order. A trouble label with no free place is drawn
/// where it covers no box (another label may lie under it); with none, no
/// label: a box would cut it (#345), its line keeps its colour and the
/// strip says the words.
pub fn place<S: Borrow<Spots>>(
    spots: &[S],
    ranks: &[Rank],
    boxes: &[Rect],
    width: f64,
    height: f64,
) -> Vec<Option<Rect>> {
    let mut order: Vec<usize> = (0..spots.len()).collect();
    order.sort_by(|&a, &b| {
        ranks[a]
            .cmp(&ranks[b])
            .then(spots[b].borrow().w.total_cmp(&spots[a].borrow().w))
            .then(a.cmp(&b))
    });
    let mut kept: Vec<Option<Rect>> = vec![None; spots.len()];
    for k in order {
        let Spots { at, w, short } = spots[k].borrow();
        if at.is_empty() {
            continue;
        }
        // A label stays on the schema: an arc at the edge has its own
        // beside it, not half past the edge.
        let boxed = |w: f64, (x, y): (f64, f64)| Rect {
            x: (x - w / 2.0).clamp(4.0, (width - w - 4.0).max(4.0)),
            y: y - HEIGHT / 2.0,
            w,
            h: HEIGHT,
        };
        // Off the boxes and on the canvas; free: off the kept labels too.
        let clear =
            |r: &Rect| r.y >= 0.0 && r.y + r.h <= height && !boxes.iter().any(|b| b.hits(r));
        let free = |r: &Rect| clear(r) && !kept.iter().flatten().any(|o| o.hits(r));
        let whole = (at.as_slice(), *w);
        let short = short.as_ref().map(|s| (s.at.as_slice(), s.w));
        let tries = |(at, w): (&[(f64, f64)], f64), off: usize, ok: &dyn Fn(&Rect) -> bool| {
            OFF_LINE[..off]
                .iter()
                .flat_map(|&dy| at.iter().map(move |&(x, y)| boxed(w, (x, y + dy))))
                .find(|r| ok(r))
        };
        let all = OFF_LINE.len();
        // The whole label at its line; the short one before a whole one far
        // off its line or over another label.
        let mut found = tries(whole, NEAR, &free)
            .or_else(|| tries(short?, all, &free))
            .or_else(|| tries(whole, all, &free));
        if found.is_none() && ranks[k] <= Rank::Trouble {
            // The boxes are drawn over the lines: a label under one would
            // not be seen.
            let pointed = (0..kept.len()).find(|&j| ranks[j] == Rank::Pointed);
            let pointed = pointed.and_then(|j| kept[j]);
            let over = |r: &Rect| clear(r) && !pointed.is_some_and(|p| p.hits(r));
            found = tries(whole, all, &over).or_else(|| tries(short?, all, &over));
        }
        kept[k] = found;
    }
    kept
}

/// Each line's rank: trouble, the lines of the boxes named `hover` (their
/// `data-node`, as the page reads it; a machine's head with its rows,
/// `views::pointed`) or of the chosen box of any kind,
/// found as the drawing finds it (`chosen_box`, case aside), or the chosen
/// line itself; the rest.
pub fn ranks(g: &Graph, chosen: Option<&Sel>, hover: Option<&str>) -> Vec<Rank> {
    let chosen_box = super::chosen_box(g, chosen);
    // A machine pointed at or chosen (#260): its rows' lines too.
    let at = hover.map_or_else(Vec::new, |h| super::pointed(g, h));
    let picked = |i: usize| chosen_box == Some(i);
    let focus =
        |i: usize| at.contains(&i) || picked(i) || super::machine_of(g, i).is_some_and(picked);
    g.edges
        .iter()
        .map(|e| {
            // A leg to its own box in its service's frame (#280): no line.
            if super::machines::rows::hidden_leg(g, e) {
                Rank::Rest
            } else if matches!(e.state, State::Warn | State::Bad) {
                Rank::Trouble
            } else if focus(e.from) || focus(e.to) || chosen.is_some_and(|c| c.same(&e.sel)) {
                Rank::Focus
            } else {
                Rank::Rest
            }
        })
        .collect()
}

/// What a line's label says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Say {
    /// At rest: what is wrong, nothing on a good line.
    Wrong,
    /// Brought forward: its latency too.
    Latency,
    /// The chosen line: all it has.
    All,
}

/// What each line's label says: `chosen` and the lines of a chosen box,
/// those of the box `hover`, the line `line` (its `data-edge`) pointed at.
pub fn say(g: &Graph, chosen: Option<&Sel>, hover: Option<&str>, line: Option<&str>) -> Vec<Say> {
    let chosen_box = super::chosen_box(g, chosen);
    let at = hover.map_or_else(Vec::new, |h| super::pointed(g, h));
    let of = |i: usize| {
        let picked = |i: usize| chosen_box == Some(i);
        at.contains(&i) || picked(i) || super::machine_of(g, i).is_some_and(picked)
    };
    g.edges
        .iter()
        .map(|e| {
            if chosen.is_some_and(|c| c.same(&e.sel)) {
                Say::All
            } else if of(e.from) || of(e.to) || line.is_some_and(|l| l == e.sel.hash()) {
                Say::Latency
            } else {
                Say::Wrong
            }
        })
        .collect()
}

/// The labels a drawing keeps (see [`place`]). A line with no text (a rig
/// service's leg, #206) has no spots from the layout, so none, even in
/// trouble.
pub fn of(
    g: &Graph,
    p: &Placed,
    chosen: Option<&Sel>,
    hover: Option<&str>,
    line: Option<&str>,
) -> Vec<Option<Rect>> {
    // A leg to its own box inside its service's frame (#280) is drawn
    // as no line, so no label.
    let none = Spots {
        at: Vec::new(),
        w: 0.0,
        short: None,
    };
    let mut ranks = ranks(g, chosen, hover);
    for (rank, e) in ranks.iter_mut().zip(&g.edges) {
        if line.is_some_and(|l| l == e.sel.hash()) {
            *rank = Rank::Pointed;
        }
    }
    let say = say(g, chosen, hover, line);
    // The lines that end in one arrow carry one label (#345): the chosen
    // line's, else that of a line pointed at or of a chosen box, else the
    // first's.
    let speaks = |k: usize| {
        let claim = |j: usize| (say[j] != Say::All, say[j] != Say::Latency, ranks[j], j);
        (0..p.edges.len())
            .filter(|&j| p.edges[j].bundle == p.edges[k].bundle)
            .min_by_key(|&j| claim(j))
            == Some(k)
    };
    // The chosen line says all it has: a wider label on the same places;
    // one at rest only what is wrong.
    let full: Vec<Option<Spots>> = p
        .edges
        .iter()
        .zip(&g.edges)
        .zip(&say)
        .map(|((geo, e), say)| match say {
            Say::All if !e.more.is_empty() => Some(Spots {
                at: geo.spots.at.clone(),
                w: super::label_width(e, true),
                short: geo.spots.short.clone(),
            }),
            Say::Wrong => Some(e.wrong().map_or(none.clone(), |t| Spots {
                at: geo.spots.at.clone(),
                w: super::words_width(t),
                short: None,
            })),
            _ => None,
        })
        .collect();
    let spots: Vec<&Spots> = p
        .edges
        .iter()
        .zip(&g.edges)
        .enumerate()
        .map(|(k, (geo, e))| {
            if super::machines::rows::hidden_leg(g, e) || !speaks(k) {
                &none
            } else {
                full[k].as_ref().unwrap_or(&geo.spots)
            }
        })
        .collect();
    // Off the places' names over the boxes too.
    let mut taken = p.nodes.clone();
    taken.extend(p.titles.iter().map(|(x, name)| Rect {
        x: *x,
        y: 10.0,
        w: TITLE_LETTER * name.chars().count() as f64,
        h: 17.0,
    }));
    place(&spots, &ranks, &taken, p.width, p.height)
}

/// A kept label as SVG: the line's label, and the audio it lost. It lies
/// in the labels' own layer (over every line, #206), so it carries its
/// line's `look` (state, chosen, pointed, stepped back: the style sheet
/// colours and dims it as its line) and its line's choice, `data-edge`
/// (`hash`, escaped), which a click on it takes. `chosen`: its line is the
/// chosen one, its label says all ([`Edge::shown`]).
pub fn svg(e: &Edge, l: &Rect, look: &str, hash: &str, say: Say) -> String {
    // What is wrong, after the latency when there is one (#213: a line
    // whose latency is not known says only what is wrong): what it lost in
    // red, else a JPEG XS line's quality trouble in its state's colour
    // (#245).
    let shown = match say {
        Say::Wrong => String::new(),
        Say::Latency => e.shown(false),
        Say::All => e.shown(l.w >= super::label_width(e, true)),
    };
    let sep = if shown.is_empty() { "" } else { " · " };
    // Without them where the whole label had no room (#345): its colour
    // stays, the strip says the words.
    let whole = say == Say::Wrong || l.w >= super::label_width(e, false);
    let lost = match (&e.lost, &e.trouble) {
        _ if !whole => String::new(),
        (Some(t), _) => format!(r#"<tspan class="lost">{sep}{}</tspan>"#, esc(t)),
        (None, Some(t)) => format!(
            r#"<tspan class="trouble {}">{sep}{}</tspan>"#,
            e.state.class(),
            esc(t)
        ),
        (None, None) => String::new(),
    };
    format!(
        r#"<g class="lbl {look}" data-testid="map-label" data-edge="{hash}" data-state="{}"><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.0}" rx="9"/><text x="{:.1}" y="{:.1}">{}{lost}</text></g>"#,
        e.state.class(),
        l.x,
        l.y,
        l.w,
        l.h,
        l.x + l.w / 2.0,
        l.y + 13.0,
        esc(&shown),
    )
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{dev, sum};
    use super::super::{Show, Span, build, layout, svg, svg_with};
    use super::*;
    use dcontroller_api::{Devices, Links};

    /// A label in the drawing.
    const LABEL: &str = r#" data-testid="map-label""#;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn at(x: f64, y: f64, w: f64) -> Spots {
        Spots {
            at: vec![(x, y)],
            w,
            short: None,
        }
    }

    #[test]
    fn labels_with_room_are_all_kept_where_their_line_puts_them() {
        let spots = [at(100.0, 50.0, 40.0), at(300.0, 50.0, 40.0)];
        let kept = place(&spots, &[Rank::Rest, Rank::Rest], &[], 600.0, 200.0);
        assert_eq!(
            kept,
            [
                Some(r(80.0, 41.0, 40.0, HEIGHT)),
                Some(r(280.0, 41.0, 40.0, HEIGHT))
            ]
        );
    }

    #[test]
    fn a_label_moves_off_its_line_before_it_is_dropped() {
        // A box over the line's one spot: the label goes a line's height
        // below, where it is free.
        let spots = [at(100.0, 50.0, 40.0)];
        let kept = place(
            &spots,
            &[Rank::Rest],
            &[r(60.0, 30.0, 80.0, 30.0)],
            600.0,
            200.0,
        );
        assert_eq!(kept, [Some(r(80.0, 61.0, 40.0, HEIGHT))]);
    }

    #[test]
    fn a_label_with_no_place_off_the_boxes_is_dropped_whatever_its_line() {
        // Every place within reach of the spot is under one big box. A
        // trouble label was drawn there all the same, cut by the box over it
        // (SNV 25.12.2026, "no windo", #345): its line keeps its colour, the
        // strip says the words.
        let wall = [r(0.0, 0.0, 600.0, 400.0)];
        let spots = [
            at(100.0, 200.0, 40.0),
            at(300.0, 200.0, 40.0),
            at(500.0, 200.0, 40.0),
        ];
        let kept = place(
            &spots,
            &[Rank::Rest, Rank::Trouble, Rank::Focus],
            &wall,
            600.0,
            400.0,
        );
        assert_eq!(kept, [None, None, None]);
    }

    #[test]
    fn the_line_pointed_at_says_its_latency_whatever_box_is_chosen() {
        // Pointing is how a latency is read (#345): the labels of a chosen
        // box's lines never take the last room from it. Room for one label,
        // which every line wants.
        let g = dense(16, 5);
        let mut p = layout(&g);
        p.nodes = vec![r(0.0, 0.0, 600.0, 91.0), r(0.0, 109.0, 600.0, 4000.0)];
        (p.width, p.height) = (600.0, 4000.0);
        for e in &mut p.edges {
            e.spots = at(300.0, 100.0, 60.0);
        }
        let chosen = Sel::Device { name: "d00".into() };
        let of_it = |e: &Edge| [e.from, e.to].contains(&super::super::node_of(&g, "d00").unwrap());
        let k = g.edges.iter().position(|e| !of_it(e)).unwrap();
        let line = g.edges[k].sel.hash();
        assert!(of(&g, &p, Some(&chosen), None, Some(&line))[k].is_some());
        assert!(of(&g, &p, Some(&chosen), None, None)[k].is_none());
    }

    #[test]
    fn no_label_lies_over_a_places_name() {
        // SNV 25.12.2026: a trouble label over the boxes lay on "FOH1".
        let mut g = dense(16, 5);
        g.places = (0..16)
            .map(|i| (format!("d{i:02}"), format!("Place {}", i % 3)))
            .collect();
        let mut p = layout(&g);
        let bad = g.edges.iter().position(|e| e.state == State::Bad).unwrap();
        // Its line's one place: on the second place's name.
        let (x, name) = p.titles[1].clone();
        p.edges[bad].spots = at(x + 20.0, 18.0, 60.0);
        p.edges[bad].bundle = usize::MAX;
        let title = r(x, 10.0, 10.0 * name.len() as f64, 17.0);
        let l = of(&g, &p, None, None, None)[bad];
        assert!(l.is_none_or(|l| !l.hits(&title)), "{l:?} on {title:?}");
    }

    #[test]
    fn trouble_then_focus_then_the_rest_are_served_first_whatever_their_order() {
        // Three lines want one place, room for one label only (a box above
        // and below, the canvas' own edges): the rank decides who has it.
        let walls = [r(0.0, 0.0, 600.0, 91.0), r(0.0, 109.0, 600.0, 300.0)];
        let one = || at(300.0, 100.0, 60.0);
        let spots = [one(), one(), one()];
        let take = |ranks: [Rank; 3]| {
            place(&spots, &ranks, &walls, 600.0, 400.0)
                .iter()
                .map(Option::is_some)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            take([Rank::Rest, Rank::Focus, Rank::Rest]),
            [false, true, false]
        );
        assert_eq!(
            take([Rank::Rest, Rank::Focus, Rank::Trouble]),
            [false, false, true]
        );
        // Among equals the first line keeps it.
        assert_eq!(
            take([Rank::Rest, Rank::Rest, Rank::Rest]),
            [true, false, false]
        );
    }

    #[test]
    fn a_trouble_label_too_wide_for_the_room_at_its_line_says_only_its_latency() {
        // SNV 24.12.2026 (#345): "893 ms · 235 never arrived" in the gap
        // between two columns lay under the next column's box, cut.
        let walls = [r(0.0, 0.0, 100.0, 400.0), r(200.0, 0.0, 400.0, 400.0)];
        let one = |w: f64, short: Option<f64>| Spots {
            short: short.map(|s| Box::new(at(150.0, 100.0, s))),
            ..at(150.0 + w / 2.0 - 45.0, 100.0, w)
        };
        let put = |s: Spots| place(&[s], &[Rank::Trouble], &walls, 600.0, 400.0)[0].unwrap();
        assert_eq!(put(one(180.0, Some(60.0))), r(120.0, 91.0, 60.0, HEIGHT));
        // Room for the whole one: whole.
        assert_eq!(put(one(90.0, Some(60.0))), r(105.0, 91.0, 90.0, HEIGHT));
        // Drawn so: the latency in the line's colour, no words cut.
        let d = Devices {
            devices: vec![dev("a", 2, &[]), dev("b", 0, &[Some("a")])],
            ..Devices::default()
        };
        let l = Links {
            links: vec![sum("a", "b", 1000, 100, 5000, 5000)],
            ..Links::default()
        };
        let g = build(&d, Some(&l), Span::H1);
        let e = &g.edges[0];
        let label = |w: f64| super::svg(e, &r(0.0, 0.0, w, HEIGHT), "bad", "#x", Say::Latency);
        let whole = super::super::label_width(e, false);
        assert!(
            label(whole).contains(r#">1 ms<tspan class="lost"> · 5 000 late</tspan></text>"#),
            "{}",
            label(whole)
        );
        let short = super::super::short_width(e).unwrap();
        assert!(short < whole);
        assert!(label(short).contains(">1 ms</text>"), "{}", label(short));
        // At rest only what is wrong, no latency.
        let rest = super::svg(e, &r(0.0, 0.0, 60.0, HEIGHT), "bad", "#x", Say::Wrong);
        assert!(
            rest.contains(r#"><tspan class="lost">5 000 late</tspan></text>"#),
            "{rest}"
        );
    }

    #[test]
    fn a_trouble_label_with_no_free_place_lies_off_the_boxes_over_another_label() {
        // Room for one label, between two boxes; two lines in trouble want
        // it. The second's first spot is under a box (drawn over the lines,
        // it would hide the label): it lies over the first label instead.
        let walls = [r(0.0, 0.0, 600.0, 91.0), r(0.0, 109.0, 600.0, 300.0)];
        let spots = [
            at(300.0, 100.0, 60.0),
            Spots {
                at: vec![(300.0, 300.0), (300.0, 100.0)],
                w: 60.0,
                short: None,
            },
        ];
        let kept = place(
            &spots,
            &[Rank::Trouble, Rank::Trouble],
            &walls,
            600.0,
            400.0,
        );
        let one = Some(r(270.0, 91.0, 60.0, HEIGHT));
        assert_eq!(kept, [one, one]);
    }

    #[test]
    fn within_a_rank_the_widest_goes_first() {
        // Room for one: the wide label (late packets counted) has it.
        let walls = [r(0.0, 0.0, 600.0, 91.0), r(0.0, 109.0, 600.0, 300.0)];
        let spots = [at(300.0, 100.0, 30.0), at(300.0, 100.0, 90.0)];
        let kept = place(&spots, &[Rank::Rest, Rank::Rest], &walls, 600.0, 400.0);
        assert_eq!(
            kept.iter().map(Option::is_some).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn a_label_stays_on_the_canvas() {
        // At the right edge: pushed in, not cut. Over the bottom: dropped.
        let spots = [at(598.0, 50.0, 40.0), at(300.0, 195.0, 40.0)];
        let kept = place(&spots, &[Rank::Rest, Rank::Rest], &[], 600.0, 200.0);
        assert_eq!(kept[0], Some(r(556.0, 41.0, 40.0, HEIGHT)));
        // Moved up a line's height: inside.
        assert_eq!(kept[1], Some(r(280.0, 166.0, 40.0, HEIGHT)));
        let low = place(
            &[at(300.0, 195.0, 40.0)],
            &[Rank::Rest],
            &[r(0.0, 0.0, 600.0, 194.0)],
            600.0,
            200.0,
        );
        assert_eq!(low, [None]);
    }

    /// A dense rig (#206): `n` devices that each send and receive, each
    /// subscribed to the next `k`, every sender's connections measured at a
    /// latency of its own (13.00 ms, 13.01 ms …: no two lines into one box
    /// share a label, #345); the first one's line from the second loses packets all the time.
    fn dense(n: usize, k: usize) -> Graph {
        let names: Vec<String> = (0..n).map(|i| format!("d{i:02}")).collect();
        let devices = (0..n)
            .map(|i| {
                let from: Vec<Option<&str>> =
                    (1..=k).map(|j| Some(names[(i + j) % n].as_str())).collect();
                dev(&names[i], 2, &from)
            })
            .collect();
        let d = Devices {
            devices,
            ..Devices::default()
        };
        let links = (0..n)
            .flat_map(|i| (1..=k).map(move |j| (i, (i + j) % n)))
            .map(|(to, from)| {
                let late = if (from, to) == (1, 0) { 3000 } else { 0 };
                sum(
                    &names[from],
                    &names[to],
                    13_000 + 10 * from as u32,
                    4000,
                    late,
                    late,
                )
            })
            .collect();
        let l = Links {
            links,
            ..Links::default()
        };
        build(&d, Some(&l), Span::H1)
    }

    #[test]
    fn at_rest_only_a_line_in_trouble_says_something_and_no_latency() {
        // Owner 25.12.2026 (#345): the latencies only while a line, or
        // lines, are brought forward.
        let g = dense(16, 5);
        assert_eq!(g.edges.len(), 80);
        let p = layout(&g);
        let kept = of(&g, &p, None, None, None);
        let bad = g
            .edges
            .iter()
            .position(|e| e.state == State::Bad)
            .expect("one line in trouble");
        assert_eq!(g.edges.iter().filter(|e| e.state == State::Bad).count(), 1);
        for (k, l) in kept.iter().enumerate() {
            assert_eq!(l.is_some(), k == bad, "line {k}");
        }
        let s = svg(&g, &p, None);
        assert_eq!(s.matches(LABEL).count(), 1);
        assert!(!s[s.find(LABEL).unwrap()..].contains(" ms<"), "{s}");
        // The line pointed at says its latency, no other.
        for k in (0..g.edges.len()).filter(|&k| k != bad) {
            let line = g.edges[k].sel.hash();
            let lit = of(&g, &p, None, None, Some(&line));
            for (j, l) in lit.iter().enumerate() {
                assert_eq!(l.is_some(), j == bad || j == k, "{line}: line {j}");
            }
            let show = Show {
                line: Some(line),
                ..Show::default()
            };
            let s = svg_with(&g, &p, None, &show);
            assert_eq!(s.matches(LABEL).count(), 2);
            assert!(s.contains(&format!(">{}</text>", g.edges[k].label)));
        }
    }

    #[test]
    fn the_labels_of_a_box_pointed_at_keep_off_the_boxes_and_each_other() {
        let g = dense(16, 5);
        let p = layout(&g);
        for n in &g.nodes {
            let kept = of(&g, &p, None, Some(&n.name), None);
            let shown: Vec<Rect> = kept.iter().flatten().copied().collect();
            assert!(!shown.is_empty());
            for (i, l) in shown.iter().enumerate() {
                assert!(!p.nodes.iter().any(|n| n.hits(l)), "label {i} on a box");
                for o in &shown[i + 1..] {
                    assert!(!l.hits(o), "labels overlap");
                }
            }
            // The same rig keeps the same labels every time.
            assert_eq!(of(&g, &p, None, Some(&n.name), None), kept);
        }
    }

    #[test]
    fn pointing_at_a_box_or_choosing_it_brings_its_lines_labels_back() {
        let g = dense(16, 5);
        let p = layout(&g);
        let calm = of(&g, &p, None, None, None);
        // Lines that end in one arrow share one label (#345).
        let said = |kept: &[Option<Rect>], k: usize| {
            (0..kept.len()).any(|j| p.edges[j].bundle == p.edges[k].bundle && kept[j].is_some())
        };
        // A box whose line says nothing at rest.
        let k = (0..g.edges.len())
            .find(|&k| !said(&calm, k))
            .expect("a quiet line");
        let name = g.nodes[g.edges[k].to].name.clone();
        let mine = |kept: &[Option<Rect>]| {
            g.edges
                .iter()
                .enumerate()
                .filter(|(_, e)| g.nodes[e.from].name == name || g.nodes[e.to].name == name)
                .all(|(i, _)| said(kept, i))
        };
        assert!(!mine(&calm));
        let pointed = of(&g, &p, None, Some(&name), None);
        assert!(mine(&pointed), "every line of {name} keeps its label");
        let chosen = Sel::Device { name: name.clone() };
        assert!(mine(&of(&g, &p, Some(&chosen), None, None)));
        // The trouble label stays whatever is pointed at.
        let bad = g.edges.iter().position(|e| e.state == State::Bad).unwrap();
        assert!(pointed[bad].is_some());
        // The drawing: the pointed box's lines come forward, with those
        // labels; a name no box has changes nothing.
        let show = Show {
            hover: Some(name.clone()),
            ..Show::default()
        };
        let s = svg_with(&g, &p, None, &show);
        assert!(
            s.starts_with(r#"<svg class="map dense focus-on" "#),
            "{}",
            &s[..80]
        );
        let focus = g
            .edges
            .iter()
            .filter(|e| g.nodes[e.from].name == name || g.nodes[e.to].name == name)
            .count();
        assert_eq!(
            s.matches(" focus\" data-testid=\"map-edge\"").count(),
            focus
        );
        assert_eq!(s.matches(LABEL).count(), pointed.iter().flatten().count());
        let nobody = Show {
            hover: Some("nobody".into()),
            ..Show::default()
        };
        assert_eq!(svg_with(&g, &p, None, &nobody), svg(&g, &p, None));
    }

    #[test]
    fn a_line_in_trouble_ranks_first_then_the_pointed_or_chosen_box_then_the_rest() {
        let g = dense(6, 2);
        let r = ranks(&g, None, Some("d03"));
        for (e, rank) in g.edges.iter().zip(&r) {
            let (from, to) = (&g.nodes[e.from].name, &g.nodes[e.to].name);
            let want = if e.state == State::Bad {
                Rank::Trouble
            } else if from == "d03" || to == "d03" {
                Rank::Focus
            } else {
                Rank::Rest
            };
            assert_eq!(*rank, want, "{from} → {to}");
        }
        // A chosen device is found as the drawing finds it, case aside
        // (a hash typed by hand); a pointed box by its exact `data-node`.
        let up = Sel::Device { name: "D03".into() };
        assert_eq!(ranks(&g, Some(&up), None), r);
        assert!(!ranks(&g, None, Some("D03")).contains(&Rank::Focus));
        // The chosen line itself counts as the focus.
        let line = g
            .edges
            .iter()
            .find(|e| e.state == State::Ok)
            .unwrap()
            .sel
            .clone();
        let r = ranks(&g, Some(&line), None);
        assert_eq!(r.iter().filter(|k| **k == Rank::Focus).count(), 1);
    }

    /// Each drawn element with this `data-testid`, in the drawing's order:
    /// its line (`data-edge`) and its classes.
    fn looks(s: &str, testid: &str) -> Vec<(String, Vec<String>)> {
        let head = format!(r#" data-testid="{testid}" data-edge=""#);
        s.split(r#"<g class=""#)
            .skip(1)
            .filter_map(|p| {
                let (class, rest) = p.split_once('"')?;
                let (edge, _) = rest.strip_prefix(head.as_str())?.split_once('"')?;
                Some((
                    edge.to_owned(),
                    class.split(' ').map(str::to_owned).collect(),
                ))
            })
            .collect()
    }

    #[test]
    fn every_label_lies_over_every_line_and_under_every_box() {
        // PP's Intercom view, v0.1.143 (8.12.2026): a label drawn inside
        // its own line lay under every line drawn after it (the `hdmi`
        // label crossed by the chosen `alsa` line). The labels are one
        // layer: after the last line, before the first box, so a box's
        // name stays over them.
        let g = dense(6, 2);
        let p = layout(&g);
        let kept = of(&g, &p, None, Some("d03"), None);
        let show = Show {
            hover: Some("d03".into()),
            ..Show::default()
        };
        let s = svg_with(&g, &p, None, &show);
        let first = s.find(LABEL).expect("labels drawn");
        let last = s.rfind(LABEL).unwrap();
        assert!(s.rfind(r#"<path class="line""#).unwrap() < first);
        assert!(last < s.find(r#" data-testid="map-node""#).unwrap());
        assert_eq!(s.matches(LABEL).count(), kept.iter().flatten().count());
        // No line holds a label of its own any more.
        for line in s.split(r#" data-testid="map-edge""#).skip(1) {
            let line = &line[..line.find("</g>").unwrap()];
            assert!(!line.contains("lbl"), "{line}");
        }
        // Each kept label names its line and carries its state.
        for (e, k) in g.edges.iter().zip(&kept) {
            let at = format!(
                r#"{LABEL} data-edge="{}" data-state="{}">"#,
                esc(&e.sel.hash()),
                e.state.class()
            );
            assert_eq!(s.matches(&at).count(), usize::from(k.is_some()), "{at}");
        }
    }

    #[test]
    fn a_label_looks_like_its_line_chosen_pointed_quiet_or_of_a_chosen_device() {
        // Out of its line, a label still takes the line's state colour and
        // its chosen / pointed / problems-only / chosen-device look (the
        // style sheet keys them on the label's own classes), and the chosen
        // line's label lies over the other labels, as its line does.
        let g = dense(6, 2);
        let p = layout(&g);
        let ok = g.edges.iter().position(|e| e.state == State::Ok).unwrap();
        let chosen = g.edges[ok].sel.clone();
        let pointed = g.nodes[g.edges[ok].to].name.clone();
        // Another line pointed at (or its label): both stand out.
        let other = (ok + 1..g.edges.len())
            .find(|&k| g.edges[k].state == State::Ok)
            .unwrap();
        let line = g.edges[other].sel.hash();
        let show = Show {
            problems: true,
            hover: Some(pointed.clone()),
            line: Some(line.clone()),
            ..Show::default()
        };
        let same = |s: &str, want: &[&str]| {
            let lines = looks(s, "map-edge");
            let labels = looks(s, "map-label");
            assert!(!labels.is_empty(), "labels drawn");
            for (edge, class) in &labels {
                let (_, line) = lines.iter().find(|(e, _)| e == edge).expect("its line");
                let line: Vec<&String> = line
                    .iter()
                    .filter(|c| !["edge", "video", "leg"].contains(&c.as_str()))
                    .collect();
                let label: Vec<&String> = class.iter().filter(|c| *c != "lbl").collect();
                assert_eq!(class[0], "lbl");
                assert_eq!(label, line, "{edge}");
            }
            for w in want {
                assert!(
                    labels.iter().any(|(_, c)| c.iter().any(|x| x == w)),
                    "a label {w}"
                );
            }
            labels
        };
        let s = svg_with(&g, &p, Some(&chosen), &show);
        let labels = same(&s, &["sel", "focus", "quiet", "ok", "bad", "hov"]);
        assert_eq!(
            labels.last().unwrap().0,
            chosen.hash(),
            "the chosen one on top"
        );
        // Only the line pointed at and its label carry `hov`.
        let hov = |testid: &str| {
            looks(&s, testid)
                .into_iter()
                .filter(|(_, c)| c.iter().any(|x| x == "hov"))
                .map(|(e, _)| e)
                .collect::<Vec<_>>()
        };
        assert_eq!(hov("map-edge"), [esc(&line)]);
        assert_eq!(hov("map-label"), [esc(&line)]);
        let device = Sel::Device { name: pointed };
        same(&svg(&g, &p, Some(&device)), &["of"]);
    }

    #[test]
    fn a_line_with_no_text_keeps_no_label_even_in_trouble() {
        // A rig service's leg (#206, owner 7.12.2026: no transport tags on
        // the line) has no label text: no label, not an empty pill, even
        // when the leg is in trouble (its colour says so).
        let mut g = dense(6, 2);
        let bad = g.edges.iter().position(|e| e.state == State::Bad).unwrap();
        let ok = g.edges.iter().position(|e| e.state == State::Ok).unwrap();
        for k in [bad, ok] {
            g.edges[k].label.clear();
            g.edges[k].lost = None;
        }
        let p = layout(&g);
        assert!(p.edges[bad].spots.at.is_empty() && p.edges[ok].spots.at.is_empty());
        let kept = of(&g, &p, None, None, None);
        assert_eq!((kept[bad], kept[ok]), (None, None));
        let s = svg(&g, &p, None);
        assert_eq!(s.matches(LABEL).count(), kept.iter().flatten().count());
        for k in [bad, ok] {
            let at = format!(r#"{LABEL} data-edge="{}""#, esc(&g.edges[k].sel.hash()));
            assert!(!s.contains(&at), "{at}");
        }
    }

    #[test]
    fn the_style_sheet_gives_a_label_its_lines_look() {
        let css = include_str!("../../public/style.css");
        let mut plain = String::new();
        let mut rest = css;
        while let Some((code, comment)) = rest.split_once("/*") {
            plain.push_str(code);
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
        }
        plain.push_str(rest);
        let (mut looks, mut blind) = (0, String::new());
        for (sel, body) in plain.split('}').filter_map(|r| r.split_once('{')) {
            // A label is not inside its line any more: no selector goes
            // from a line to a label in it. The selectors of a list are cut
            // at the commas outside `:is(…)`; a line-or-label `:is` names
            // the one element, not a label in a line.
            let mut list = vec![String::new()];
            let mut depth = 0;
            for c in sel.chars() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    ',' if depth == 0 => {
                        list.push(String::new());
                        continue;
                    }
                    _ => {}
                }
                list.last_mut().unwrap().push(c);
            }
            for one in list {
                let one = one.replace(":is(.edge, .lbl)", "");
                assert!(
                    !(one.contains(".edge") && one.contains(".lbl")),
                    "{}",
                    sel.trim()
                );
            }
            // Every rule that colours or dims a line does its label too.
            let props: Vec<&str> = body
                .split(';')
                .filter_map(|d| d.split_once(':'))
                .map(|(k, _)| k.trim())
                .collect();
            if sel.contains(".edge") && props.iter().any(|p| ["color", "opacity"].contains(p)) {
                looks += 1;
                assert!(sel.contains(".lbl"), "{}", sel.trim());
            }
            // A label stepped back takes no click (#206): it lies over
            // every line, and the line seen under it must get the click.
            if body.replace(' ', "").contains("pointer-events:none") && sel.contains(".lbl") {
                blind.push_str(sel);
            }
        }
        assert!(looks >= 10, "{looks} looks");
        // Stepped back by "problems only" or by a chosen device; never the
        // chosen line's label or the one pointed at.
        for dim in [
            "svg.map.problems .lbl.quiet:not(.sel):not(.hov)",
            "svg.map.has-device .lbl:not(.of):not(.sel)",
        ] {
            assert!(blind.contains(dim), "{dim} takes no click: {blind}");
        }
    }
}
