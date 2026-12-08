//! "no place set" in sub-columns by its own lines (#213, main session's
//! live read of v0.1.145, 8.12.2026). The boxes with no place have no
//! arrangement of the owner's, so their lines give them one: a box fed
//! from another box there stands one sub-column right of it (a leg runs
//! from its service), so every line there runs left to right instead of
//! leaving one column's edge and curling back into it. A real place keeps
//! the owner's single column and order. Pure: [`super::layout`] calls it.

use super::{BOX_W, Edge, Graph, Sel, bezier};

/// From one sub-column to the next: room for a line and its label (a
/// place's column keeps more, for its area's frame).
pub const SUB_PITCH: f64 = BOX_W + 150.0;
/// A gap's height in a column's stack: the line passing it.
pub const GAP_H: f64 = 10.0;

/// Where each box stands in "no place set".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sub {
    /// Its sub-column there (0 the first); 0 for every box elsewhere.
    pub depth: Vec<usize>,
    /// It heads a stack of its own: a box at the top, or, in "no place
    /// set" only, a box hanging under another that a line joins to a box
    /// of its own stack (a leg's own box under its service, a hub under the
    /// PC one of its legs ends at). Any other box stands under the one it
    /// hangs from, as everywhere.
    pub head: Vec<bool>,
}

/// A line between two boxes that runs across: a Dante, video or leg line
/// (each orders a column's boxes by their partners too, so two chains in
/// "no place set" do not cross). A bridge's two lines to its ASIO side
/// stand straight down under it.
pub fn across(e: &Edge) -> bool {
    matches!(
        e.sel,
        Sel::Link { .. } | Sel::Video { .. } | Sel::Leg { .. }
    ) && e.from != e.to
}

/// A place in a column's stack: a box (with what hangs under it), or the
/// gap a line keeps in a sub-column of "no place set" it passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Box(usize),
    /// Its index in [`Grid::gaps`].
    Gap(usize),
}

/// The layout's columns once "no place set" stands in sub-columns.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub sub: Sub,
    /// Each box's column in the layout: its place's plus its sub-column
    /// ("no place set" is the last place, its sub-columns follow it).
    pub cols: Vec<usize>,
    /// Where each column of the layout starts.
    pub xs: Vec<f64>,
    /// "no place set"'s place, its first column.
    pub none: Option<usize>,
    /// Its sub-columns past the first.
    pub deepest: usize,
    /// A gap per sub-column of "no place set" a line passes without a box
    /// of its own there: (the line, the column), by line, then column. The
    /// line runs straight through it, so it never runs under a box there.
    pub gaps: Vec<(usize, usize)>,
}

impl Grid {
    /// `cols`, `xs`: each box's place and where each place's column starts.
    pub fn of(g: &Graph, cols: &[usize], xs: &[f64], none: Option<usize>) -> Grid {
        let sub = of(g, cols, none);
        let lcols: Vec<usize> = cols.iter().zip(&sub.depth).map(|(c, d)| c + d).collect();
        let deepest = sub.depth.iter().copied().max().unwrap_or(0);
        let mut lxs = xs.to_vec();
        if let Some(c) = none {
            lxs.extend((1..=deepest).map(|d| xs[c] + d as f64 * SUB_PITCH));
        }
        let gaps = g
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| across(e))
            .flat_map(|(k, e)| {
                let (a, z) = (lcols[e.from], lcols[e.to]);
                (a.min(z) + 1..a.max(z))
                    .filter(move |&c| none.is_some_and(|n| c >= n))
                    .map(move |c| (k, c))
            })
            .collect();
        Grid {
            sub,
            cols: lcols,
            xs: lxs,
            none,
            deepest,
            gaps,
        }
    }

    /// How much wider than one column place `c`'s area is: "no place
    /// set"'s holds every sub-column.
    pub fn wider(&self, c: usize) -> f64 {
        if Some(c) == self.none {
            self.deepest as f64 * SUB_PITCH
        } else {
            0.0
        }
    }

    /// The gaps line `k` passes, as (column, gap index), in column order.
    pub fn gaps_of(&self, k: usize) -> Vec<(usize, usize)> {
        self.gaps
            .iter()
            .enumerate()
            .filter(|(_, (e, _))| *e == k)
            .map(|(i, &(_, c))| (c, i))
            .collect()
    }
}

/// Where a label may sit along a curve, best first: a line that crosses a
/// column has fewer free places, so along all of it.
pub const ALONG: [f64; 13] = [
    0.5, 0.36, 0.64, 0.26, 0.74, 0.18, 0.82, 0.44, 0.56, 0.31, 0.69, 0.12, 0.88,
];

/// A line through `points`: from the first to the last, curving from each
/// point to the next and straight through each gap (`points` = start, a
/// gap's way in and out per gap passed, end). Its path and where its label
/// may sit, best first: along the middle curve first.
pub fn through(points: &[(f64, f64)]) -> (String, Vec<(f64, f64)>) {
    let mut d = format!("M{:.1},{:.1}", points[0].0, points[0].1);
    let mut curves = Vec::new();
    for (k, pair) in points.chunks(2).enumerate() {
        let [(x1, y1), (x2, y2)] = [pair[0], pair[pair.len() - 1]];
        if k > 0 {
            d.push_str(&format!(" L{x1:.1},{y1:.1}"));
        }
        let bend = ((x2 - x1).abs() * 0.45).max(60.0) * (x2 - x1).signum();
        let p = [(x1, y1), (x1 + bend, y1), (x2 - bend, y2), (x2, y2)];
        d.push_str(&format!(
            " C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
            p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1
        ));
        curves.push(p);
    }
    let mid = curves.len() / 2;
    let mut order: Vec<usize> = (0..curves.len()).collect();
    order.sort_by_key(|&k| k.abs_diff(mid));
    let spots = order
        .into_iter()
        .flat_map(|k| {
            let p = curves[k];
            ALONG.iter().map(move |&t| bezier(p, t))
        })
        .collect();
    (d, spots)
}

/// The sub-columns of "no place set" (its column in `cols` is `none`;
/// `None`: the map is not laid out by places, every box at depth 0). Only
/// the lines between two of its boxes count: a box stands one sub-column
/// right of its deepest source there (none: the first sub-column), a leg
/// going from its service to its end. A loop is broken by a depth-first
/// walk, from the stacks nothing there feeds first, then by name, dropping
/// the line that closes it, so the same rig is laid out the same way every
/// time.
fn of(g: &Graph, cols: &[usize], none: Option<usize>) -> Sub {
    let n = g.nodes.len();
    let mut head: Vec<bool> = g.nodes.iter().map(|b| b.of.is_none()).collect();
    let mut depth = vec![0; n];
    let Some(none) = none else {
        return Sub { depth, head };
    };
    let here = |i: usize| cols[i] == none;
    let lines: Vec<&Edge> = g
        .edges
        .iter()
        .filter(|e| across(e) && here(e.from) && here(e.to))
        .collect();
    // The box heading `i`'s stack, and how many steps `i` hangs under it.
    let stack = |head: &[bool], mut i: usize| -> (usize, usize) {
        let mut steps = 0;
        while !head[i] && steps < n {
            match g.nodes[i].of {
                Some(up) => {
                    i = up;
                    steps += 1;
                }
                None => break,
            }
        }
        (i, steps)
    };
    // A line inside one stack would curl: the box hanging deeper (the
    // line's end when both hang as deep) heads a stack of its own. Each
    // turn makes one more head, so this ends.
    while let Some(i) = lines.iter().find_map(|e| {
        let ((a, da), (z, dz)) = (stack(&head, e.from), stack(&head, e.to));
        (a == z).then_some(if da > dz { e.from } else { e.to })
    }) {
        head[i] = true;
    }
    // The lines between the stacks; the stacks nothing feeds first, then
    // by name: a loop is entered where it is fed.
    let key = |i: usize| (g.nodes[i].name.to_lowercase(), i);
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut fed = vec![false; n];
    for e in &lines {
        let (a, z) = (stack(&head, e.from).0, stack(&head, e.to).0);
        if a != z && !next[a].contains(&z) {
            next[a].push(z);
            fed[z] = true;
        }
    }
    let mut heads: Vec<usize> = (0..n).filter(|&i| head[i] && here(i)).collect();
    heads.sort_by_key(|&i| (fed[i], key(i)));
    for list in &mut next {
        list.sort_by_key(|&i| key(i));
    }
    let mut walk = Walk {
        next: &next,
        seen: vec![Seen::Not; n],
        kept: vec![Vec::new(); n],
        done: Vec::new(),
    };
    for &i in &heads {
        if walk.seen[i] == Seen::Not {
            walk.from(i);
        }
    }
    // Every kept line runs forward in the walk's reversed finishing order.
    for &a in walk.done.iter().rev() {
        for &z in &walk.kept[a] {
            depth[z] = depth[z].max(depth[a] + 1);
        }
    }
    for i in 0..n {
        if here(i) && !head[i] {
            depth[i] = depth[stack(&head, i).0];
        }
    }
    Sub { depth, head }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Not,
    OnTheWalk,
    Done,
}

/// A depth-first walk over the stacks' lines that keeps every line but
/// those that close a loop.
struct Walk<'a> {
    next: &'a [Vec<usize>],
    seen: Vec<Seen>,
    kept: Vec<Vec<usize>>,
    /// The stacks in the order the walk finished them.
    done: Vec<usize>,
}

impl Walk<'_> {
    fn from(&mut self, i: usize) {
        self.seen[i] = Seen::OnTheWalk;
        for &z in &self.next[i] {
            match self.seen[z] {
                Seen::Not => {
                    self.kept[i].push(z);
                    self.from(z);
                }
                // Back to a stack still on the walk: the line closes a loop.
                Seen::OnTheWalk => {}
                Seen::Done => self.kept[i].push(z),
            }
        }
        self.seen[i] = Seen::Done;
        self.done.push(i);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{dev, rig};
    use super::super::*;
    use dcontroller_api::service::Service;
    use dcontroller_api::{Devices, VideoConn, VideoNode, VideoReport};

    fn at(g: &Graph, name: &str) -> usize {
        g.nodes
            .iter()
            .position(|n| n.name == name)
            .unwrap_or_else(|| panic!("no box {name}"))
    }

    fn x(g: &Graph, p: &Placed, name: &str) -> f64 {
        p.nodes[at(g, name)].x
    }

    /// Where a line's path starts and ends on the x axis.
    fn ends(d: &str) -> (f64, f64) {
        let nums: Vec<f64> = d
            .split(|c: char| c.is_ascii_alphabetic() || c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap())
            .collect();
        (nums[0], nums[nums.len() - 2])
    }

    /// A drawn path's pieces: each letter with its numbers.
    fn pieces(d: &str) -> Vec<(char, Vec<f64>)> {
        let cmds = d.chars().filter(char::is_ascii_alphabetic);
        let nums = d
            .split(|c: char| c.is_ascii_alphabetic())
            .skip(1)
            .map(|chunk| {
                chunk
                    .split([',', ' '])
                    .filter(|x| !x.is_empty())
                    .map(|x| x.parse::<f64>().unwrap())
                    .collect::<Vec<f64>>()
            });
        cmds.zip(nums).collect()
    }

    /// Points along a drawn path: its curves and its straight pieces.
    fn along(d: &str) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut at = (0.0, 0.0);
        for (cmd, n) in pieces(d) {
            match cmd {
                'M' => at = (n[0], n[1]),
                'L' => {
                    for t in 0..=20 {
                        let t = f64::from(t) / 20.0;
                        out.push((at.0 + (n[0] - at.0) * t, at.1 + (n[1] - at.1) * t));
                    }
                    at = (n[0], n[1]);
                }
                'C' => {
                    let p = [at, (n[0], n[1]), (n[2], n[3]), (n[4], n[5])];
                    for t in 0..=40 {
                        out.push(bezier(p, f64::from(t) / 40.0));
                    }
                    at = p[3];
                }
                other => panic!("no {other} in a map path"),
            }
        }
        out
    }

    /// Where a path leaves its start and comes into its end: its start, the
    /// end of its first curve, the start of its last curve, its end.
    fn heads(d: &str) -> [(f64, f64); 4] {
        let ps = pieces(d);
        let mut at = (0.0, 0.0);
        let mut curves = Vec::new();
        for (cmd, n) in &ps {
            match cmd {
                'C' => {
                    curves.push((at, (n[4], n[5])));
                    at = (n[4], n[5]);
                }
                _ => at = (n[0], n[1]),
            }
        }
        let (first, last) = (curves[0], curves[curves.len() - 1]);
        [first.0, first.1, last.0, last.1]
    }

    /// Inside "no place set": no line between two of its boxes starts and
    /// ends at the same x (a curl off a column's edge back into it) or turns
    /// back on its way, no line that comes into it runs under a box other
    /// than its own two there, the lines on one side of a box leave it in
    /// the order they head to (none crosses another at the box), and no two
    /// boxes overlap.
    fn runs_left_to_right(g: &Graph, p: &Placed) {
        let Some(none) = p.none else {
            return;
        };
        let from_x = p.areas[none].x;
        let name = |i: usize| g.nodes[i].name.as_str();
        // Per box side: (port y, the y it heads to), for the lines inside.
        let mut sides: Vec<((usize, i64), (f64, f64))> = Vec::new();
        for (e, geo) in g.edges.iter().zip(&p.edges) {
            let (inside_from, inside_to) = (p.cols[e.from] == none, p.cols[e.to] == none);
            if e.from == e.to || matches!(e.sel, Sel::Bridge { .. }) || !(inside_from || inside_to)
            {
                continue;
            }
            let pts = along(&geo.d);
            for &(x, y) in pts.iter().filter(|(x, _)| *x > from_x + 1.0) {
                for (i, r) in p.nodes.iter().enumerate() {
                    let under = x > r.x + 1.0
                        && x < r.x + r.w - 1.0
                        && y > r.y + 1.0
                        && y < r.y + r.h - 1.0;
                    assert!(
                        i == e.from || i == e.to || !under,
                        "{} → {} runs under {} at ({x:.0}, {y:.0}): {}",
                        name(e.from),
                        name(e.to),
                        name(i),
                        geo.d
                    );
                }
            }
            if !(inside_from && inside_to) {
                continue;
            }
            let (a, z) = ends(&geo.d);
            assert!(
                (a - z).abs() > 1.0,
                "{} → {} curls: {}",
                name(e.from),
                name(e.to),
                geo.d
            );
            let way = (z - a).signum();
            for w in pts.windows(2) {
                assert!(
                    (w[1].0 - w[0].0) * way > -0.5,
                    "{} → {} turns back at x {:.0}: {}",
                    name(e.from),
                    name(e.to),
                    w[0].0,
                    geo.d
                );
            }
            let [start, first, last, end] = heads(&geo.d);
            sides.push(((e.from, start.0.round() as i64), (start.1, first.1)));
            sides.push(((e.to, end.0.round() as i64), (end.1, last.1)));
        }
        sides.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.0.total_cmp(&b.1.0)));
        for w in sides.windows(2) {
            if w[0].0 == w[1].0 {
                assert!(
                    w[0].1.1 <= w[1].1.1 + 0.5,
                    "lines cross at {}'s side: ports {:.1} {:.1} head to {:.1} {:.1}",
                    name(w[0].0.0),
                    w[0].1.0,
                    w[1].1.0,
                    w[0].1.1,
                    w[1].1.1
                );
            }
        }
        for (i, a) in p.nodes.iter().enumerate() {
            for (k, b) in p.nodes.iter().enumerate().skip(i + 1) {
                assert!(!a.hits(b), "{} and {} overlap", name(i), name(k));
            }
        }
    }

    /// Every box inside its place's area.
    fn inside_areas(g: &Graph, p: &Placed) {
        for (i, r) in p.nodes.iter().enumerate() {
            let a = p.areas[p.cols[i]];
            assert!(
                r.x >= a.x && r.x + r.w <= a.x + a.w && r.y >= a.y && r.y + r.h <= a.y + a.h,
                "{} inside its place",
                g.nodes[i].name
            );
        }
    }

    fn video(nodes: &[&str], conns: &[(&str, &str)]) -> VideoReport {
        VideoReport {
            nodes: nodes
                .iter()
                .map(|n| VideoNode {
                    name: (*n).into(),
                    kind: "obs".into(),
                    ..VideoNode::default()
                })
                .collect(),
            connections: conns
                .iter()
                .enumerate()
                .map(|(k, (from, to))| VideoConn {
                    id: format!("v{k}"),
                    node: (*to).into(),
                    source: (*from).into(),
                    sink: (*to).into(),
                    kind: "jxs".into(),
                    direction: "in".into(),
                    latency_ms: Some(40.0),
                    ..VideoConn::default()
                })
                .collect(),
            ..VideoReport::default()
        }
    }

    #[test]
    fn the_video_view_runs_left_to_right_inside_no_place_set() {
        // A place only an Audio box has: the Video view stands all its
        // boxes in "no place set".
        let mut g = rig();
        g.places = vec![("player".into(), "FOH".into())];
        let v = only(&g, Layer::Video);
        let p = layout(&v);
        assert_eq!(
            p.titles.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(),
            [NO_PLACE]
        );
        // The cameras, then what they feed.
        assert!(x(&v, &p, "cam1") < x(&v, &p, "strih"));
        assert_eq!(x(&v, &p, "cam1"), x(&v, &p, "cam2"));
        // The vdisplay stands alone here; its leg's own box right of it.
        assert!(x(&v, &p, "10.0.7.21:9000") < x(&v, &p, "screen-1"));
        runs_left_to_right(&v, &p);
        inside_areas(&v, &p);
    }

    #[test]
    fn a_chain_stands_one_sub_column_per_step() {
        // cameras and an unnamed input → strih → stream (a rig's Video view).
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        let mut v = video(
            &["cam", "strih", "stream"],
            &[("cam", "strih"), ("strih", "stream")],
        );
        v.connections.push(VideoConn {
            id: "cg".into(),
            node: "strih".into(),
            sink: "strih".into(),
            sink_input: "CG".into(),
            kind: "ndi".into(),
            direction: "in".into(),
            ..VideoConn::default()
        });
        with_video(&mut g, &v, Span::H1);
        let p = layout(&g);
        let (cam, cg, strih, stream) = (
            x(&g, &p, "cam"),
            x(&g, &p, "CG"),
            x(&g, &p, "strih"),
            x(&g, &p, "stream"),
        );
        assert_eq!(cam, cg);
        assert!(cam < strih && strih < stream);
        assert_eq!(strih - cam, stream - strih, "one step each");
        runs_left_to_right(&g, &p);
        // The one area of "no place set" holds every sub-column.
        assert_eq!(p.areas.len(), 1);
        inside_areas(&g, &p);
        // The same rig lays out the same way every time.
        assert_eq!(layout(&g), p);
    }

    #[test]
    fn the_hubs_legs_stand_right_of_it() {
        let mut g = rig();
        g.places = vec![("player".into(), "FOH".into())];
        let v = only(&g, Layer::Intercom);
        let p = layout(&v);
        let hub = x(&v, &p, "10.9.9.9:8790");
        // Its legs' ends: a Dante device, a camera, its own box for a phone.
        for end in ["desk", "cam1", "phone-ana"] {
            assert!(hub < x(&v, &p, end), "{end} right of the hub");
            assert_eq!(x(&v, &p, end), x(&v, &p, "desk"), "{end}");
        }
        // The vdisplay still stands under its PC.
        let (desk, vd) = (p.nodes[at(&v, "desk")], p.nodes[at(&v, "10.0.7.21:9000")]);
        assert_eq!(vd.x, desk.x);
        assert!(vd.y > desk.y);
        runs_left_to_right(&v, &p);
        inside_areas(&v, &p);
    }

    #[test]
    fn a_hub_under_the_pc_its_own_leg_ends_at_stands_left_of_it() {
        // The hub runs on the desk's PC and has a leg to the desk: under
        // the desk that leg would curl back into its own stack.
        let mut desk = dev("desk", 2, &[]);
        desk.address = "10.0.7.21:4440".into();
        let d = Devices {
            devices: vec![desk, dev("player", 2, &[])],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::H1);
        g.places = vec![("player".into(), "FOH".into())];
        let hub = Service {
            id: "10.0.7.21:8790".into(),
            host: "10.0.7.21".into(),
            app: Some("intercom-hub".into()),
            health: Some("ok".into()),
            status: serde_json::json!({"app": "intercom-hub", "health": "ok", "links": [
                {"id": "desk", "to": "desk", "kind": "dante", "direction": "both", "health": "ok"},
                {"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"}
            ]}),
            age_s: Some(1),
            ..Service::default()
        };
        crate::services::with_services(&mut g, &[hub], &d);
        let v = only(&g, Layer::Intercom);
        assert_eq!(v.nodes[at(&v, "10.0.7.21:8790")].of, Some(at(&v, "desk")));
        let p = layout(&v);
        let hub = x(&v, &p, "10.0.7.21:8790");
        assert!(hub < x(&v, &p, "desk"));
        assert!(hub < x(&v, &p, "phone-ana"));
        runs_left_to_right(&v, &p);
        // Dragging it still moves its PC (#213: the box it hangs from).
        assert!(
            svg(&v, &p, None)
                .contains(r#"data-service="10.0.7.21:8790" data-place="" data-drag="desk""#)
        );
    }

    #[test]
    fn a_line_past_a_sub_column_keeps_a_gap_of_its_own_there() {
        // cam feeds strih and stream, strih feeds stream: cam → stream
        // passes strih's sub-column, never under strih's box.
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        with_video(
            &mut g,
            &video(
                &["cam", "strih", "stream"],
                &[("cam", "strih"), ("strih", "stream"), ("cam", "stream")],
            ),
            Span::H1,
        );
        let p = layout(&g);
        assert!(x(&g, &p, "cam") < x(&g, &p, "strih"));
        assert!(x(&g, &p, "strih") < x(&g, &p, "stream"));
        runs_left_to_right(&g, &p);
        // A wider rig: two such lines past two sub-columns, and a line from
        // a real place into the last sub-column.
        let mut g = Graph {
            places: vec![("feed".into(), "Stage".into())],
            ..Graph::default()
        };
        with_video(
            &mut g,
            &video(
                &["feed", "a", "b", "c", "d"],
                &[
                    ("a", "b"),
                    ("b", "c"),
                    ("c", "d"),
                    ("a", "d"),
                    ("b", "d"),
                    ("feed", "d"),
                    ("feed", "a"),
                ],
            ),
            Span::H1,
        );
        let p = layout(&g);
        runs_left_to_right(&g, &p);
        inside_areas(&g, &p);
        assert_eq!(layout(&g), p, "the same every time");
        // A loop's closing line runs right to left through two gaps.
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        with_video(
            &mut g,
            &video(
                &["a", "b", "c", "d"],
                &[("a", "b"), ("b", "c"), ("c", "d"), ("d", "a")],
            ),
            Span::H1,
        );
        let p = layout(&g);
        assert!(x(&g, &p, "a") < x(&g, &p, "d"));
        assert_eq!(p.edges[3].d.matches(" L").count(), 2, "{}", p.edges[3].d);
        runs_left_to_right(&g, &p);
    }

    /// Rigs drawn at random (a fixed seed): every one runs left to right
    /// inside "no place set", a real place feeding it or not.
    #[test]
    fn rigs_at_random_run_left_to_right() {
        let mut seed: u64 = 0x0213_5eed;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        for _ in 0..400 {
            let count = 3 + next(6);
            let names: Vec<String> = (0..count).map(|i| format!("n{i}")).collect();
            let mut lines: Vec<(&str, &str)> = Vec::new();
            for _ in 0..1 + next(count * 2) {
                let (a, z) = (next(count), next(count));
                if a != z && !lines.contains(&(&names[a], &names[z])) {
                    lines.push((&names[a], &names[z]));
                }
            }
            let mut g = Graph::default();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            with_video(&mut g, &video(&refs, &lines), Span::H1);
            g.places = vec![("elsewhere".into(), "Attic".into())];
            if next(2) == 0 {
                g.places.push((names[next(count)].clone(), "Stage".into()));
            }
            let p = layout(&g);
            runs_left_to_right(&g, &p);
            inside_areas(&g, &p);
        }
    }

    #[test]
    fn a_place_the_owner_named_no_place_set_is_his_place() {
        // The owner may call a place "no place set": it stays his one
        // column, and the boxes with no place still stand in sub-columns.
        let mut g = Graph::default();
        with_video(
            &mut g,
            &video(&["x", "a", "b"], &[("a", "b"), ("x", "a")]),
            Span::H1,
        );
        g.places = vec![("x".into(), NO_PLACE.into())];
        let p = layout(&g);
        assert_eq!(
            p.titles.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(),
            [NO_PLACE, NO_PLACE]
        );
        assert!(x(&g, &p, "x") < x(&g, &p, "a"));
        assert!(x(&g, &p, "a") < x(&g, &p, "b"));
        let s = svg(&g, &p, None);
        assert!(
            s.contains(r#"data-node="x" data-place="no place set""#),
            "{s}"
        );
        assert!(s.contains(r#"data-node="b" data-place="""#));
        runs_left_to_right(&g, &p);
    }

    #[test]
    fn a_loop_fed_from_outside_starts_where_it_is_fed() {
        // cam → strih, strih ↔ astream: the walk enters the loop from cam,
        // not at the name first in order.
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        with_video(
            &mut g,
            &video(
                &["cam", "strih", "astream"],
                &[("cam", "strih"), ("strih", "astream"), ("astream", "strih")],
            ),
            Span::H1,
        );
        let p = layout(&g);
        assert!(x(&g, &p, "cam") < x(&g, &p, "strih"));
        assert!(x(&g, &p, "strih") < x(&g, &p, "astream"));
    }

    #[test]
    fn with_no_place_at_all_two_video_chains_do_not_cross_either() {
        // The four columns of who sends and receives order their boxes by
        // every kind of line too (#213).
        let mut g = Graph::default();
        with_video(
            &mut g,
            &video(
                &["cam-a", "cam-b", "alpha", "zeta"],
                &[("cam-a", "zeta"), ("cam-b", "alpha")],
            ),
            Span::H1,
        );
        let p = layout(&g);
        assert!(p.areas.is_empty());
        let y = |name: &str| p.nodes[at(&g, name)].y;
        assert_eq!(y("cam-a") < y("cam-b"), y("zeta") < y("alpha"));
    }

    #[test]
    fn a_loop_is_broken_by_name_the_same_every_time() {
        let pair = |devices: Vec<dcontroller_api::Device>| {
            let mut g = build(
                &Devices {
                    devices,
                    ..Devices::default()
                },
                None,
                Span::H1,
            );
            g.places = vec![("elsewhere".into(), "Attic".into())];
            g
        };
        let a = pair(vec![
            dev("alpha", 2, &[Some("beta")]),
            dev("beta", 2, &[Some("alpha")]),
        ]);
        let b = pair(vec![
            dev("beta", 2, &[Some("alpha")]),
            dev("alpha", 2, &[Some("beta")]),
        ]);
        for g in [&a, &b] {
            let p = layout(g);
            assert!(x(g, &p, "alpha") < x(g, &p, "beta"));
            runs_left_to_right(g, &p);
        }
    }

    #[test]
    fn a_source_in_a_real_place_counts_for_nothing() {
        // rack (in Stage) feeds desk and amp; src (no place) feeds desk.
        let d = Devices {
            devices: vec![
                dev("rack", 2, &[]),
                dev("src", 2, &[]),
                dev("desk", 2, &[Some("rack"), Some("src")]),
                dev("amp", 0, &[Some("rack")]),
            ],
            ..Devices::default()
        };
        let mut g = build(&d, None, Span::H1);
        g.places = vec![("rack".into(), "Stage".into())];
        let p = layout(&g);
        assert!(x(&g, &p, "src") < x(&g, &p, "desk"));
        assert_eq!(x(&g, &p, "amp"), x(&g, &p, "src"), "fed only from Stage");
        runs_left_to_right(&g, &p);
        inside_areas(&g, &p);
    }

    #[test]
    fn two_chains_side_by_side_do_not_cross() {
        // By name the cameras stand cam-a, cam-b and their receivers
        // alpha, zeta: cam-a's line to zeta would cross cam-b's to alpha.
        let mut g = Graph {
            places: vec![("elsewhere".into(), "Attic".into())],
            ..Graph::default()
        };
        with_video(
            &mut g,
            &video(
                &["cam-a", "cam-b", "alpha", "zeta"],
                &[("cam-a", "zeta"), ("cam-b", "alpha")],
            ),
            Span::H1,
        );
        let p = layout(&g);
        let y = |name: &str| p.nodes[at(&g, name)].y;
        assert_eq!(y("cam-a") < y("cam-b"), y("zeta") < y("alpha"));
        runs_left_to_right(&g, &p);
    }

    #[test]
    fn a_real_place_keeps_one_column_in_the_owners_order() {
        let mut g = Graph::default();
        with_video(
            &mut g,
            &video(
                &["cam", "strih", "stream"],
                &[("cam", "strih"), ("strih", "stream")],
            ),
            Span::H1,
        );
        // The owner put strih before cam in FOH: one column, his order.
        g.places = vec![("strih".into(), "FOH".into()), ("cam".into(), "FOH".into())];
        let p = layout(&g);
        let (cam, strih) = (p.nodes[at(&g, "cam")], p.nodes[at(&g, "strih")]);
        assert_eq!(cam.x, strih.x);
        assert!(strih.y < cam.y);
        assert!(x(&g, &p, "stream") > strih.x);
        inside_areas(&g, &p);
    }
}
