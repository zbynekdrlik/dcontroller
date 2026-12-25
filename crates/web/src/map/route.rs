//! Which way every line of the Map takes (#345): the sides of its two
//! boxes, the height it leaves and enters them at, the height it passes a
//! column between them, and its trunk in each gap ([`super::lanes`]).
//! Pure: [`super::layout_in`] gives it the boxes' heights and takes the
//! columns' places and the lines' points from it.

use super::lanes::{self, End, Lanes, Wire};
use super::{
    BOX_W, Graph, Rect, Sel, State, label_width, machine_of, machines, short_width, subcols,
};

/// A box's side a line leaves or enters by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
}

/// A line's room on a box's side: one with a label, one without.
const PORT_LABEL: f64 = 24.0;
const PORT_BARE: f64 = 12.0;
/// The heights lines leave and enter boxes at: on this step, a box's left
/// side half a step off its right one, so no two level pieces of a gap lie
/// over each other.
const STEP: f64 = 12.0;
/// Between two trunks: as narrow as the page needs it, as wide as it gives.
const LANE_LEAST: f64 = 10.0;
const LANE: f64 = 16.0;
const LANE_MOST: f64 = 22.0;
/// A gap's edge: an arrow, or a label's distance from its box and from the
/// first trunk.
const ARROW: f64 = 26.0;
const LABEL_AT: f64 = 16.0;
const LABEL_END: f64 = 9.0;
/// A device's loop on itself stands so far out of its right side, its
/// label from here.
const LOOP: f64 = 48.0;
/// The narrowest gap between two columns, the widest a page makes one, and
/// the narrowest margin beside the outer columns.
const GAP_LEAST: f64 = 64.0;
const GAP_MOST: f64 = 230.0;
const MARGIN: f64 = 28.0;
/// Between two lines passing the same two boxes, and between one and a box.
const PASS: f64 = 5.0;
const PASS_BOX: f64 = 3.0;
/// Closer than this to another line, two would read as one.
const PASS_LEAST: f64 = 3.0;
/// Under the lowest box a line passes this far off it.
const PASS_UNDER: f64 = 9.0;
/// So far around the height a pass wants, a free one is looked for.
const LOOK: f64 = 20.0;

/// The side each line leaves by and the one it enters by; `None` for a
/// line that keeps to no side (a bridge's way straight down to its ASIO
/// side, a leg inside its service's frame, a device's loop). Across two
/// columns: out of the facing sides. Inside one: out of one side and back
/// into it, toward the other columns, and between two of them where fewer
/// sources run.
pub fn sides(g: &Graph, cols: &[usize], count: usize) -> Vec<Option<(Side, Side)>> {
    let plain = |k: usize| {
        let e = &g.edges[k];
        subcols::across(e) && !machines::rows::hidden_leg(g, e)
    };
    // The sources of the lines that run in the gap right of column `c`.
    let sources = |c: usize| -> Vec<usize> {
        let mut all: Vec<usize> = (0..g.edges.len())
            .filter(|&k| plain(k))
            .map(|k| (g.edges[k].from, cols[g.edges[k].from], cols[g.edges[k].to]))
            .filter(|&(_, a, z)| a.min(z) <= c && c < a.max(z))
            .map(|(from, _, _)| from)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let gaps: Vec<Vec<usize>> = (0..count.saturating_sub(1)).map(sources).collect();
    let inside = |from: usize, c: usize| -> Side {
        let with = |all: &Vec<usize>| all.len() + usize::from(!all.contains(&from));
        match (c.checked_sub(1).and_then(|l| gaps.get(l)), gaps.get(c)) {
            (Some(l), Some(r)) if with(l) < with(r) => Side::Left,
            (Some(_), None) => Side::Left,
            _ => Side::Right,
        }
    };
    (0..g.edges.len())
        .map(|k| {
            let e = &g.edges[k];
            // A bridge that is a machine's row (#260): its ASIO side stands
            // under the frame, so its two ways run beside it (a straight
            // line would cross the rows below it): into Dante on the left,
            // out of it on the right.
            if let Sel::Bridge { to_dante, .. } = e.sel {
                let device = if to_dante { e.to } else { e.from };
                let side = if to_dante { Side::Left } else { Side::Right };
                return machine_of(g, device).map(|_| (side, side));
            }
            if !plain(k) {
                return None;
            }
            Some(match cols[e.from].cmp(&cols[e.to]) {
                std::cmp::Ordering::Less => (Side::Right, Side::Left),
                std::cmp::Ordering::Greater => (Side::Left, Side::Right),
                std::cmp::Ordering::Equal => {
                    let s = inside(e.from, cols[e.from]);
                    (s, s)
                }
            })
        })
        .collect()
}

/// Which lines end in one arrow at a receiver (#345), per line the first
/// line of its group: the Dante lines of one state and one latency into one
/// side of one box. They are one thing to say, so they carry one label; a
/// line in trouble always stands alone.
pub fn bundles(g: &Graph, sides: &[Option<(Side, Side)>]) -> Vec<usize> {
    let key = |k: usize| {
        let e = &g.edges[k];
        let one = matches!(e.sel, Sel::Link { .. })
            && e.from != e.to
            && e.wrong().is_none()
            && matches!(e.state, State::Ok | State::Unknown);
        one.then(|| (e.to, sides[k].map(|s| s.1), e.state, e.shown(false)))
    };
    (0..g.edges.len())
        .map(|k| {
            let mine = key(k);
            (0..k)
                .find(|&j| mine.is_some() && key(j) == mine)
                .unwrap_or(k)
        })
        .collect()
}

/// A place on a box's side: the lines that meet the box there, and its
/// room.
type Port = (Vec<usize>, f64);

/// How the lines share box `node`'s side `side`, top to bottom. The lines
/// leaving a box leave by one port; those coming in end by their bundle,
/// each with room for its label. Ordered by where they head (`toward`).
fn ports(
    g: &Graph,
    sides: &[Option<(Side, Side)>],
    bundle: &[usize],
    (node, side): (usize, Side),
    toward: &dyn Fn(usize) -> f64,
) -> Vec<Port> {
    let mut out: Vec<usize> = Vec::new();
    let mut into: Vec<(usize, Vec<usize>)> = Vec::new();
    for (k, e) in g.edges.iter().enumerate() {
        let Some((a, z)) = sides[k] else { continue };
        if e.from == node && a == side {
            out.push(k);
        }
        if e.to == node && z == side {
            match into.iter_mut().find(|(b, _)| *b == bundle[k]) {
                Some((_, ks)) => ks.push(k),
                None => into.push((bundle[k], vec![k])),
            }
        }
    }
    let mut all: Vec<Port> = into
        .into_iter()
        .map(|(b, ks)| {
            let room = if g.edges[b].has_text() {
                PORT_LABEL
            } else {
                PORT_BARE
            };
            (ks, room)
        })
        .collect();
    if !out.is_empty() {
        all.push((out, PORT_BARE));
    }
    let mean = |ks: &[usize]| ks.iter().map(|&k| toward(k)).sum::<f64>() / ks.len() as f64;
    all.sort_by(|a, b| {
        mean(&a.0)
            .total_cmp(&mean(&b.0))
            .then_with(|| a.0.cmp(&b.0))
    });
    all
}

/// The room each box needs for the lines at its sides.
pub fn least(g: &Graph, sides: &[Option<(Side, Side)>], bundle: &[usize]) -> Vec<f64> {
    let need = |node: usize, side: Side| -> f64 {
        ports(g, sides, bundle, (node, side), &|_| 0.0)
            .iter()
            .map(|p| p.1)
            .sum()
    };
    (0..g.nodes.len())
        .map(|i| need(i, Side::Left).max(need(i, Side::Right)))
        .collect()
}

/// A gap's lines: the one left of column `i` for gap `i`, the last one
/// right of the last column.
#[derive(Debug, Default)]
struct Gap {
    wires: Vec<Wire>,
    lanes: Lanes,
    /// The room its two edges keep for arrows and labels.
    left: f64,
    right: f64,
}

/// Every line's way, the columns' places still open.
pub struct Plan {
    /// Per line: the height it leaves its box at and the one it enters at.
    ends: Vec<(f64, f64)>,
    gaps: Vec<Gap>,
    /// Per line: its gaps in the way it runs, each with its wire there.
    hops: Vec<Vec<(usize, usize)>>,
    /// How far down a line runs.
    pub bottom: f64,
}

/// Where the columns stand on a page.
pub struct Columns {
    pub xs: Vec<f64>,
    pub width: f64,
    /// Each gap's left and right edge.
    gaps: Vec<(f64, f64)>,
}

/// A line's points from its box to the other, and the places its label may
/// take, best first.
pub struct Way {
    pub points: Vec<(f64, f64)>,
    /// Whether each point is a bend (drawn round).
    pub round: Vec<bool>,
}

/// The lines' ways between the boxes `rects` (their heights; `gy` the
/// heights of the gaps [`subcols::Grid::gaps`] keeps).
pub fn plan(
    g: &Graph,
    grid: &subcols::Grid,
    rects: &[Rect],
    gy: &[f64],
    sides: &[Option<(Side, Side)>],
    bundle: &[usize],
) -> Plan {
    let cols = &grid.cols;
    let mut passes = Passes::rooms(g, grid, rects, gy, sides);
    let mut heights = Heights::of(g, sides, bundle, rects, &|k, node| {
        // Where line `k` heads from `node`: where it passes the column
        // nearest to it (#213), else its other end.
        let e = &g.edges[k];
        let other = if e.from == node { e.to } else { e.from };
        passes
            .of(e.from, cols[e.from], cols[e.to])
            .into_iter()
            .min_by_key(|(c, _)| c.abs_diff(cols[node]))
            .map_or_else(|| rects[other].mid_y(), |(_, y)| y)
    });
    passes.settle(&heights, cols);
    heights.straighten(g, sides, cols, rects, &passes);
    // Each line through its gaps.
    let mut gaps: Vec<Gap> = (0..=grid.count).map(|_| Gap::default()).collect();
    let mut hops = vec![Vec::new(); g.edges.len()];
    for (k, e) in g.edges.iter().enumerate() {
        let Some((a, z)) = sides[k] else { continue };
        let (ca, cz) = (cols[e.from], cols[e.to]);
        let (y1, y2) = heights.ends[k];
        let mut hop = |gap: usize, from: End, to: End| {
            hops[k].push((gap, gaps[gap].wires.len()));
            gaps[gap].wires.push(Wire {
                line: k,
                source: e.from,
                from,
                to,
            });
        };
        let end = |y: f64, side: Side| End {
            y,
            left: side == Side::Right,
        };
        if a == z {
            let gap = ca + usize::from(a == Side::Right);
            hop(gap, end(y1, a), end(y2, z));
            continue;
        }
        let mut at = y1;
        for (c, y) in passes.of(e.from, ca, cz) {
            // Out of this gap into the column it passes.
            let gap = if a == Side::Right { c } else { c + 1 };
            hop(gap, end(at, a), end(y, z));
            at = y;
        }
        let gap = if a == Side::Right { cz } else { cz + 1 };
        hop(gap, end(at, a), end(y2, z));
    }
    for (i, gap) in gaps.iter_mut().enumerate() {
        gap.lanes = lanes::plan(&gap.wires);
        // A label's room at each edge: beside the arrow of a line that ends
        // here (what is wrong with a line lies over the trunks).
        let room = |left: bool| {
            let labels = gap
                .wires
                .iter()
                .filter(|w| w.to.left == left)
                .filter(|w| {
                    let e = &g.edges[w.line];
                    e.has_text() && hops[w.line].last().is_some_and(|h| h.0 == i)
                })
                .map(|w| {
                    let e = &g.edges[w.line];
                    LABEL_AT + short_width(e).unwrap_or_else(|| label_width(e, false)) + LABEL_END
                });
            let any = gap
                .wires
                .iter()
                .any(|w| w.from.left == left || w.to.left == left);
            labels.fold(if any { ARROW } else { 0.0 }, f64::max)
        };
        let loops = g
            .edges
            .iter()
            .filter(|e| e.from == e.to && cols[e.from] + 1 == i)
            .map(|e| LOOP + label_width(e, false) + LABEL_END)
            .fold(0.0, f64::max);
        (gap.left, gap.right) = (room(true).max(loops), room(false));
    }
    let bottom = passes.all.iter().map(|p| p.y).fold(0.0, f64::max);
    Plan {
        ends: heights.ends,
        gaps,
        hops,
        bottom,
    }
}

impl Plan {
    /// The columns on a page `room` wide, or as wide as they need: the gaps
    /// take what the page gives, the rest stands beside them.
    pub fn columns(&self, room: f64) -> Columns {
        let last = self.gaps.len() - 1;
        let wide = |i: usize, lane: f64| {
            let g = &self.gaps[i];
            let least = if i == 0 || i == last {
                MARGIN
            } else {
                GAP_LEAST
            };
            (g.left + g.right + g.lanes.count.saturating_sub(1) as f64 * lane)
                .ceil()
                .max(least)
        };
        let least: Vec<f64> = (0..=last).map(|i| wide(i, LANE_LEAST)).collect();
        let good: Vec<f64> = (0..=last).map(|i| wide(i, LANE)).collect();
        let most: Vec<f64> = (0..=last)
            .map(|i| {
                if i == 0 || i == last {
                    good[i]
                } else {
                    good[i].max(GAP_MOST)
                }
            })
            .collect();
        let sum = |v: &[f64]| v.iter().sum::<f64>();
        let mut spare = room - last as f64 * BOX_W - sum(&least);
        let mut gaps = least.clone();
        for (from, to) in [(&least, &good), (&good, &most)] {
            let want = sum(to) - sum(from);
            if spare <= 0.0 || want <= 0.0 {
                continue;
            }
            let part = (spare / want).min(1.0);
            for i in 0..=last {
                gaps[i] += ((to[i] - from[i]) * part).floor();
            }
            spare -= want * part;
        }
        let used = last as f64 * BOX_W + sum(&gaps);
        let width = used.max(room);
        // Boxes stand on whole units: their frames are sharp.
        let mut x = ((width - used) / 2.0).floor();
        let mut xs = Vec::with_capacity(last);
        let mut edges = Vec::with_capacity(gaps.len());
        for (i, w) in gaps.iter().enumerate() {
            edges.push((x, x + w));
            x += w;
            if i < last {
                xs.push(x);
                x += BOX_W;
            }
        }
        Columns {
            xs,
            width,
            gaps: edges,
        }
    }

    /// Where lane `lane` of gap `i` stands.
    fn lane_x(&self, at: &Columns, i: usize, lane: usize) -> f64 {
        let (g, (x0, x1)) = (&self.gaps[i], at.gaps[i]);
        let (a, z) = (x0 + g.left, x1 - g.right);
        let steps = g.lanes.count.saturating_sub(1).max(1) as f64;
        let step = ((z - a) / steps).clamp(0.0, LANE_MOST);
        let used = step * g.lanes.count.saturating_sub(1) as f64;
        (a + z - used) / 2.0 + lane as f64 * step
    }

    /// Line `k`'s points between its boxes `from` and `to` (`sides`: the
    /// ones it leaves and enters by).
    pub fn way(
        &self,
        k: usize,
        (from, to): (Rect, Rect),
        (a, z): (Side, Side),
        at: &Columns,
    ) -> Way {
        let edge = |r: Rect, s: Side| if s == Side::Right { r.x + r.w } else { r.x };
        let (y1, y2) = self.ends[k];
        let mut points = vec![(edge(from, a), y1)];
        let mut round = vec![false];
        for &(i, w) in &self.hops[k] {
            let g = &self.gaps[i];
            let Some(lane) = g.lanes.of[w] else { continue };
            let x = self.lane_x(at, i, lane);
            let (wire, bends) = (&g.wires[w], g.lanes.bends[w]);
            if wire.from.y != wire.to.y {
                points.extend([(x, wire.from.y), (x, wire.to.y)]);
                round.extend([bends.0, bends.1]);
            }
        }
        points.push((edge(to, z), y2));
        round.push(false);
        Way { points, round }
    }

    /// Every place more than two ways of one trunk meet, with the lines
    /// that turn there.
    pub fn dots(&self, at: &Columns) -> Vec<super::Dot> {
        self.gaps
            .iter()
            .enumerate()
            .flat_map(|(i, g)| g.lanes.dots.iter().map(move |d| (i, d)))
            .map(|(i, d)| super::Dot {
                x: self.lane_x(at, i, d.lane),
                y: d.y,
                lines: d.lines.clone(),
            })
            .collect()
    }
}

/// The heights the lines leave and enter their boxes at.
struct Heights {
    ends: Vec<(f64, f64)>,
    ports: Vec<PortAt>,
}

/// A port with its place.
struct PortAt {
    node: usize,
    side: Side,
    y: f64,
    /// A label stands at it.
    label: bool,
    /// The box whose lines meet here, when they are all one box's.
    source: Option<usize>,
}

impl Heights {
    /// Each side's ports in the middle of it, on the side's own steps.
    fn of(
        g: &Graph,
        sides: &[Option<(Side, Side)>],
        bundle: &[usize],
        rects: &[Rect],
        toward: &dyn Fn(usize, usize) -> f64,
    ) -> Heights {
        let mut h = Heights {
            ends: vec![(0.0, 0.0); g.edges.len()],
            ports: Vec::new(),
        };
        for (node, r) in rects.iter().enumerate() {
            for side in [Side::Left, Side::Right] {
                let all = ports(g, sides, bundle, (node, side), &|k| toward(k, node));
                let sum: f64 = all.iter().map(|p| p.1).sum();
                // Every port the same share more than it needs.
                let more = ((r.h - sum) / (all.len() + 1) as f64).max(0.0);
                let half = if side == Side::Right { 0.0 } else { STEP / 2.0 };
                let mut top = r.y;
                for (ks, room) in all {
                    top += more;
                    let y = ((top + room / 2.0 - half) / STEP).round() * STEP + half;
                    top += room;
                    let first = g.edges[ks[0]].from;
                    h.ports.push(PortAt {
                        node,
                        side,
                        y,
                        label: room == PORT_LABEL,
                        source: ks
                            .iter()
                            .all(|&k| g.edges[k].from == first)
                            .then_some(first),
                    });
                    for k in ks {
                        // Out and in may share a side: the end meant is
                        // `node`'s.
                        if g.edges[k].from == node && sides[k].is_some_and(|s| s.0 == side) {
                            h.ends[k].0 = y;
                        } else {
                            h.ends[k].1 = y;
                        }
                    }
                }
            }
        }
        h
    }

    /// The ports at `side` of the boxes in column `c`.
    fn at(&self, cols: &[usize], c: usize, side: Side) -> impl Iterator<Item = &PortAt> {
        self.ports
            .iter()
            .filter(move |p| cols[p.node] == c && p.side == side)
    }

    /// No little steps: a port nearly level with where all its lines across
    /// come from or go to next (the other box, or the column they pass)
    /// moves level with it, where the box and the gap have the room; its
    /// lines within the column move along, a port is one place.
    fn straighten(
        &mut self,
        g: &Graph,
        sides: &[Option<(Side, Side)>],
        cols: &[usize],
        rects: &[Rect],
        passes: &Passes,
    ) {
        // The height line `k` has next to its port at box `node`.
        let beside = |ends: &[(f64, f64)], k: usize, node: usize| {
            let e = &g.edges[k];
            let all = passes.of(e.from, cols[e.from], cols[e.to]);
            if e.from == node {
                all.first().map_or(ends[k].1, |p| p.1)
            } else {
                all.last().map_or(ends[k].0, |p| p.1)
            }
        };
        for i in 0..self.ports.len() {
            let PortAt { node, side, y, .. } = self.ports[i];
            let out = |k: usize, s: (Side, Side)| g.edges[k].from == node && s.0 == side;
            let into = |k: usize, s: (Side, Side)| g.edges[k].to == node && s.1 == side;
            let mine: Vec<usize> = (0..g.edges.len())
                .filter(|&k| {
                    sides[k].is_some_and(|s| {
                        (out(k, s) && self.ends[k].0 == y) || (into(k, s) && self.ends[k].1 == y)
                    })
                })
                .collect();
            let across = || {
                let far = mine
                    .iter()
                    .filter(|&&k| sides[k].is_some_and(|s| s.0 != s.1));
                far.map(|&k| beside(&self.ends, k, node))
            };
            let Some(to) = across().next() else {
                continue;
            };
            let near = (to - y).abs() <= STEP && across().all(|n| n == to);
            if to == y || !near || !self.free(i, to, cols, rects, passes) {
                continue;
            }
            for k in mine {
                if g.edges[k].from == node {
                    self.ends[k].0 = to;
                } else {
                    self.ends[k].1 = to;
                }
            }
            self.ports[i].y = to;
        }
    }

    /// Whether port `i` may stand at `to`, where its lines have their next
    /// height: off its box's corners and its other ports, and off every
    /// other line of the gap.
    fn free(&self, i: usize, to: f64, cols: &[usize], rects: &[Rect], passes: &Passes) -> bool {
        let PortAt {
            node,
            side,
            y,
            label,
            ..
        } = self.ports[i];
        let (r, c) = (rects[node], cols[node]);
        let gap = c + usize::from(side == Side::Right);
        let left = gap.checked_sub(1);
        let heights = left
            .into_iter()
            .flat_map(|l| self.at(cols, l, Side::Right).map(|p| p.y))
            .chain(self.at(cols, gap, Side::Left).map(|p| p.y))
            .chain(left.into_iter().flat_map(|l| passes.at(l).map(|p| p.y)))
            .chain(passes.at(gap).map(|p| p.y));
        let apart = |p: &PortAt| {
            if label && p.label {
                PORT_LABEL
            } else {
                PORT_BARE
            }
        };
        to > r.y + 4.0
            && to < r.y + r.h - 4.0
            && self
                .at(cols, c, side)
                .filter(|p| p.node == node && p.y != y)
                .all(|p| (p.y - to).abs() >= apart(p))
            && heights
                .filter(|&o| o != y && o != to)
                .all(|o| (o - to).abs() >= PASS)
    }
}

/// One source's lines past one column.
struct Pass {
    from: usize,
    col: usize,
    /// Its straight way's height there.
    way: f64,
    room: usize,
    /// The height it was given there; `None`: any in its room.
    want: Option<f64>,
    y: f64,
}

/// Room for lines in a column: between two boxes, or under the last.
struct Room {
    low: f64,
    high: f64,
    mid: f64,
}

/// Where the lines pass the columns between their ends: a source's lines
/// pass one column together, between its boxes (#345: a line behind a box
/// reads as that box's).
struct Passes {
    all: Vec<Pass>,
    rooms: Vec<Vec<Room>>,
}

impl Passes {
    /// The room each source's lines take in each column they pass: the one
    /// kept for them, else the nearest to their straight way with a place
    /// left.
    fn rooms(
        g: &Graph,
        grid: &subcols::Grid,
        rects: &[Rect],
        gy: &[f64],
        sides: &[Option<(Side, Side)>],
    ) -> Passes {
        let mut p = Passes {
            all: Vec::new(),
            rooms: Vec::new(),
        };
        for c in 0..grid.count {
            // The column's boxes top to bottom: a machine by its frame.
            let mut col: Vec<&Rect> = (0..g.nodes.len())
                .filter(|&i| {
                    grid.cols[i] == c
                        && machine_of(g, i).is_none()
                        && machines::rows::framed(g, i).is_none()
                })
                .map(|i| &rects[i])
                .collect();
            col.sort_by(|a, b| a.y.total_cmp(&b.y));
            let kept: Vec<(usize, f64)> = grid
                .gaps
                .iter()
                .zip(gy)
                .filter(|(gap, _)| gap.col == c)
                .map(|(gap, y)| (gap.from, *y))
                .collect();
            let room = |low: f64, high: f64| Room {
                low: low + PASS_BOX,
                high: high - PASS_BOX,
                mid: (low + high) / 2.0,
            };
            // Over the first box only where the layout kept a gap there.
            let over = col.first().map(|r| room(super::TOP, r.y));
            let mut rooms: Vec<Room> = over
                .into_iter()
                .filter(|r| r.low < r.high)
                .chain(col.windows(2).map(|w| room(w[0].y + w[0].h, w[1].y)))
                .collect();
            // Under the last box; a column with none is all room.
            let under = col.last().map_or(super::TOP, |r| r.y + r.h);
            rooms.push(Room {
                low: under + PASS_BOX,
                high: f64::INFINITY,
                mid: under + PASS_UNDER,
            });
            // The sources that pass here, by their straight way's height.
            let mut ways: Vec<(usize, f64, usize)> = Vec::new();
            for (k, e) in g.edges.iter().enumerate() {
                let (a, z) = (grid.cols[e.from], grid.cols[e.to]);
                if !sides[k].is_some_and(|s| s.0 != s.1) || c <= a.min(z) || c >= a.max(z) {
                    continue;
                }
                let t = (c as f64 - a as f64) / (z as f64 - a as f64);
                let (y1, y2) = (rects[e.from].mid_y(), rects[e.to].mid_y());
                let way = y1 + (y2 - y1) * t;
                match ways.iter_mut().find(|w| w.0 == e.from) {
                    Some(w) => (w.1, w.2) = (w.1 + way, w.2 + 1),
                    None => ways.push((e.from, way, 1)),
                }
            }
            let mut ways: Vec<(usize, f64)> = ways
                .into_iter()
                .map(|(from, sum, n)| (from, sum / n as f64))
                .collect();
            ways.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let mut taken = vec![0usize; rooms.len()];
            for (from, way) in ways {
                let has = |r: &Room, n: usize| r.low + n as f64 * PASS <= r.high;
                let own = kept.iter().find(|x| x.0 == from).map(|x| x.1);
                let want = own.or(col.is_empty().then_some(way));
                let at = want.unwrap_or(way);
                let off = |i: usize| {
                    let r: &Room = &rooms[i];
                    ((r.low - at).max(at - r.high).max(0.0), (r.mid - at).abs())
                };
                let r = (0..rooms.len())
                    .filter(|&i| has(&rooms[i], taken[i]))
                    .min_by(|&i, &j| {
                        let (a, b) = (off(i), off(j));
                        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
                    })
                    .unwrap_or(rooms.len() - 1);
                taken[r] += 1;
                p.all.push(Pass {
                    from,
                    col: c,
                    way: at,
                    room: r,
                    want,
                    y: want.unwrap_or(rooms[r].mid),
                });
            }
            p.rooms.push(rooms);
        }
        p
    }

    /// The passes of column `c`.
    fn at(&self, c: usize) -> impl Iterator<Item = &Pass> {
        self.all.iter().filter(move |p| p.col == c)
    }

    /// Where a line of box `from` passes the columns between column `a`
    /// (its own) and `z`, in the way it runs.
    fn of(&self, from: usize, a: usize, z: usize) -> Vec<(usize, f64)> {
        let mut out: Vec<(usize, f64)> = self
            .all
            .iter()
            .filter(|p| p.from == from && a.min(z) < p.col && p.col < a.max(z))
            .map(|p| (p.col, p.y))
            .collect();
        out.sort_by_key(|p| if a < z { p.0 } else { usize::MAX - p.0 });
        out
    }

    /// Each pass's height in its room: apart from the others there and off
    /// the lines beside it; level with the line's own way before or after
    /// it where that is free (no little steps), else as near to the room's
    /// middle as that goes.
    fn settle(&mut self, heights: &Heights, cols: &[usize]) {
        // The second time round every neighbour has its height.
        for c in (0..self.rooms.len()).chain(0..self.rooms.len()) {
            let mut taken: Vec<(Option<usize>, f64)> = heights
                .at(cols, c + 1, Side::Left)
                .map(|p| (p.source, p.y))
                .chain(self.at(c + 1).map(|p| (Some(p.from), p.y)))
                .collect();
            if let Some(l) = c.checked_sub(1) {
                let ports = heights.at(cols, l, Side::Right);
                taken.extend(ports.map(|p| (p.source, p.y)));
                taken.extend(self.at(l).map(|p| (Some(p.from), p.y)));
            }
            let last = self.rooms[c].len() - 1;
            for (r, room) in self.rooms[c].iter().enumerate() {
                let mut mine: Vec<usize> = (0..self.all.len())
                    .filter(|&i| self.all[i].col == c && self.all[i].room == r)
                    .collect();
                mine.sort_by(|&a, &b| self.all[a].way.total_cmp(&self.all[b].way));
                let mut low = room.low;
                let half = mine.len().saturating_sub(1) as f64 / 2.0;
                for (n, &i) in mine.iter().enumerate() {
                    let from = self.all[i].from;
                    let want = self.all[i]
                        .want
                        .unwrap_or(room.mid + (n as f64 - half) * PASS);
                    let after = (mine.len() - 1 - n) as f64 * PASS;
                    let lowest = low.max(want - LOOK);
                    let high = (room.high - after).min(want.max(low) + LOOK).max(lowest);
                    let off = |y: f64| {
                        taken
                            .iter()
                            .filter(|t| **t != (Some(from), y))
                            .map(|t| (t.1 - y).abs())
                            .fold(PASS + 1.0, f64::min)
                    };
                    let level = taken
                        .iter()
                        .filter(|t| t.0 == Some(from))
                        .map(|t| t.1)
                        .find(|&y| y >= lowest && y <= high && off(y) >= PASS);
                    let y = level.unwrap_or_else(|| {
                        let mut best = lowest.ceil();
                        let mut y = best;
                        while y <= high {
                            let better = off(y) > off(best) + 0.01
                                || (off(y) > off(best) - 0.01
                                    && (y - want).abs() < (best - want).abs());
                            if better {
                                best = y;
                            }
                            y += 1.0;
                        }
                        best
                    });
                    if off(y) < PASS_LEAST && r != last {
                        // No free height between these two boxes: under the
                        // last one.
                        self.all[i].room = last;
                        self.all[i].want = None;
                        continue;
                    }
                    self.all[i].y = y;
                    low = y + PASS;
                }
            }
        }
    }
}
