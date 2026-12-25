//! The lines in one gap between two columns (#345, mockup
//! `docs/mockups/map-lines-v1.html`): every source has one trunk, a
//! vertical piece in a lane of its own, and a level piece to each end its
//! lines have in the gap. The lanes stand in the order that makes the
//! fewest crossings. Pure: [`super::route`] says what runs in the gap and
//! draws it.

/// Where a line comes into the gap or leaves it: a height on its left or
/// its right edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct End {
    pub y: f64,
    pub left: bool,
}

/// One line's way through the gap. The lines of one `source` that come in
/// at one place are one trunk; those that leave at one place end in one
/// arrow, or pass the next column as one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    pub line: usize,
    pub source: usize,
    pub from: End,
    pub to: End,
}

/// A place on a trunk where more than two ways meet: its height and the
/// lines that turn there.
#[derive(Debug, Clone, PartialEq)]
pub struct Dot {
    pub lane: usize,
    pub y: f64,
    pub lines: Vec<usize>,
}

/// The gap's lanes, from the left.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lanes {
    pub count: usize,
    /// Each wire's lane; `None`: it runs straight across, no trunk.
    pub of: Vec<Option<usize>>,
    /// Whether a wire only bends where it comes to its trunk and where it
    /// leaves it (drawn round); else another way meets it there (a dot).
    pub bends: Vec<(bool, bool)>,
    pub dots: Vec<Dot>,
}

/// Up to so many trunks every order is tried.
const EXACT: usize = 12;
/// A crossing weighs more than any length of the level pieces.
const CROSSING: u32 = 10_000;
/// Two trunks one above the other stand in one lane when they are this far
/// apart.
const APART: f64 = 18.0;

/// A trunk: where its source comes in, every height it has, its wires.
struct Net {
    source: usize,
    from: End,
    low: f64,
    high: f64,
    wires: Vec<usize>,
}

/// A level piece from an edge of the gap to the trunks that meet it.
struct Rail {
    end: End,
    nets: Vec<usize>,
}

impl Rail {
    fn set(&self) -> u128 {
        self.nets.iter().fold(0, |s, &n| s | bit(n))
    }
}

/// Trunk `n` in a set. Past 128 sources in one gap the order is only a
/// guess; nothing breaks.
fn bit(n: usize) -> u128 {
    1 << (n % 128)
}

/// The lanes for `wires`.
pub fn plan(wires: &[Wire]) -> Lanes {
    let (nets, rails, net_of) = nets(wires);
    let order = order(&nets, &rails);
    // Trunks that never meet at one height share a lane.
    let mut lane = vec![0usize; nets.len()];
    for (k, &n) in order.iter().enumerate() {
        lane[n] = order[..k]
            .iter()
            .filter(|&&o| nets[o].low < nets[n].high + APART && nets[n].low < nets[o].high + APART)
            .map(|&o| lane[o] + 1)
            .max()
            .unwrap_or(0);
    }
    // The ways that meet at trunk `n` at one height.
    let ways = |n: usize, y: f64| -> usize {
        let (mut left, mut right) = (false, false);
        for r in rails.iter().filter(|r| r.end.y == y) {
            if r.nets.contains(&n) {
                let on = |far: &dyn Fn(usize) -> bool| r.nets.iter().any(|&o| far(lane[o]));
                left |= r.end.left || on(&|l| l < lane[n]);
                right |= !r.end.left || on(&|l| l > lane[n]);
            }
        }
        [left, right, nets[n].low < y, nets[n].high > y]
            .iter()
            .filter(|w| **w)
            .count()
    };
    let mut dots: Vec<Dot> = Vec::new();
    for (n, net) in nets.iter().enumerate() {
        let mut heights = vec![(net.from.y, net.wires.clone())];
        for &w in &net.wires {
            match heights.iter_mut().find(|h| h.0 == wires[w].to.y) {
                Some(h) if h.0 != net.from.y => h.1.push(w),
                Some(_) => {}
                None => heights.push((wires[w].to.y, vec![w])),
            }
        }
        for (y, ws) in heights {
            if ways(n, y) > 2 {
                dots.push(Dot {
                    lane: lane[n],
                    y,
                    lines: ws.iter().map(|&w| wires[w].line).collect(),
                });
            }
        }
    }
    Lanes {
        count: lane.iter().map(|l| l + 1).max().unwrap_or(0),
        of: net_of.iter().map(|n| n.map(|n| lane[n])).collect(),
        bends: wires
            .iter()
            .zip(&net_of)
            .map(|(w, n)| {
                n.map_or((false, false), |n| {
                    (ways(n, w.from.y) == 2, ways(n, w.to.y) == 2)
                })
            })
            .collect(),
        dots,
    }
}

/// The trunks, the level pieces, and each wire's trunk (`None` for one that
/// runs straight across by itself).
fn nets(wires: &[Wire]) -> (Vec<Net>, Vec<Rail>, Vec<Option<usize>>) {
    let straight = |w: &Wire| {
        w.from.y == w.to.y
            && w.from.left != w.to.left
            && !wires.iter().any(|o| {
                o.line != w.line && (o.to == w.to || (o.source == w.source && o.from == w.from))
            })
    };
    let mut nets: Vec<Net> = Vec::new();
    let mut rails: Vec<Rail> = Vec::new();
    let mut net_of = Vec::with_capacity(wires.len());
    for (k, w) in wires.iter().enumerate() {
        if straight(w) {
            net_of.push(None);
            continue;
        }
        let same = |n: &Net| n.source == w.source && n.from == w.from;
        let n = nets.iter().position(same).unwrap_or_else(|| {
            nets.push(Net {
                source: w.source,
                from: w.from,
                low: w.from.y,
                high: w.from.y,
                wires: Vec::new(),
            });
            rails.push(Rail {
                end: w.from,
                nets: vec![nets.len() - 1],
            });
            nets.len() - 1
        });
        nets[n].low = nets[n].low.min(w.to.y);
        nets[n].high = nets[n].high.max(w.to.y);
        nets[n].wires.push(k);
        match rails.iter_mut().find(|r| r.end == w.to) {
            Some(r) if r.nets.contains(&n) => {}
            Some(r) => r.nets.push(n),
            None => rails.push(Rail {
                end: w.to,
                nets: vec![n],
            }),
        }
        net_of.push(Some(n));
    }
    (nets, rails, net_of)
}

/// What it costs to stand trunk `n` right after the trunks in `before`,
/// with the rest right of it: the level pieces it crosses, then their
/// length in lanes. It hangs on which trunks stand left of it, not on
/// their order.
fn cost(nets: &[Net], rails: &[(End, u128)], n: usize, before: u128) -> u32 {
    let place = before.count_ones();
    let mut sum = 0;
    for &(end, set) in rails {
        if set & bit(n) != 0 {
            // The piece ends at the trunk farthest from its edge.
            let last = if end.left {
                set & !bit(n) & !before == 0
            } else {
                set & before == 0
            };
            if last {
                sum += if end.left {
                    place + 1
                } else {
                    nets.len() as u32 - place
                };
            }
            continue;
        }
        let passes = if end.left {
            set & !before != 0
        } else {
            set & before != 0
        };
        if passes && nets[n].low < end.y && end.y < nets[n].high {
            sum += CROSSING;
        }
    }
    sum
}

/// The trunks from left to right with the fewest crossings: the best of
/// all orders up to [`EXACT`] trunks (each set of the leftmost ones keeps
/// its best order), past that the cheapest next one each time.
fn order(nets: &[Net], rails: &[Rail]) -> Vec<usize> {
    let rails: Vec<(End, u128)> = rails.iter().map(|r| (r.end, r.set())).collect();
    let count = nets.len();
    if count > EXACT {
        let mut out: Vec<usize> = Vec::with_capacity(count);
        let mut before = 0u128;
        while out.len() < count {
            let next = (0..count)
                .filter(|n| !out.contains(n))
                .min_by_key(|&n| cost(nets, &rails, n, before));
            let Some(n) = next else { break };
            out.push(n);
            before |= bit(n);
        }
        return out;
    }
    let mut best = vec![(u32::MAX, 0usize); 1 << count];
    best[0].0 = 0;
    for set in 0..best.len() {
        for n in (0..count).filter(|n| set & (1 << n) == 0) {
            let sum = best[set].0 + cost(nets, &rails, n, set as u128);
            let with = &mut best[set | (1 << n)];
            if sum < with.0 {
                *with = (sum, n);
            }
        }
    }
    let mut set = best.len() - 1;
    let mut out = Vec::with_capacity(count);
    while set != 0 {
        let n = best[set].1;
        out.push(n);
        set &= !(1 << n);
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(y: f64, left: bool) -> End {
        End { y, left }
    }

    /// A height with its edge (`L`, `R`).
    type At = (f64, bool);

    /// Wires from (source, in, out).
    fn wires(all: &[(usize, At, At)]) -> Vec<Wire> {
        all.iter()
            .enumerate()
            .map(|(line, &(source, (y1, l1), (y2, l2)))| Wire {
                line,
                source,
                from: end(y1, l1),
                to: end(y2, l2),
            })
            .collect()
    }

    const L: bool = true;
    const R: bool = false;

    /// How many level pieces cross an upright one of another source, in
    /// lanes as drawn.
    fn crossings(all: &[Wire], lanes: &Lanes) -> usize {
        let mut seen: Vec<(u64, bool, usize)> = Vec::new();
        for (k, w) in all.iter().enumerate() {
            for e in [w.from, w.to] {
                // The piece runs from its edge to the farthest trunk of
                // those that share it.
                let on: Vec<usize> = (0..all.len())
                    .filter(|&j| all[j].from == e || all[j].to == e)
                    .collect();
                let at = |j: usize| lanes.of[j].unwrap() as i64;
                let far = on
                    .iter()
                    .map(|&j| if e.left { at(j) } else { -at(j) })
                    .max();
                for (j, o) in all.iter().enumerate() {
                    if on.iter().any(|&i| all[i].source == o.source) {
                        continue;
                    }
                    let (low, high) = all
                        .iter()
                        .filter(|x| x.source == o.source)
                        .flat_map(|x| [x.from.y, x.to.y])
                        .fold((f64::MAX, f64::MIN), |a, y| (a.0.min(y), a.1.max(y)));
                    let near = if e.left { at(j) } else { -at(j) };
                    let hit = near < far.unwrap() && low < e.y && e.y < high;
                    let key = (e.y.to_bits(), e.left, o.source);
                    if hit && !seen.contains(&key) {
                        seen.push(key);
                    }
                }
            }
            assert!(lanes.of[k].is_some());
        }
        seen.len()
    }

    #[test]
    fn a_source_has_one_trunk_and_a_dot_where_it_branches() {
        // One source into three boxes across, one of them level with it.
        let w = wires(&[
            (0, (100.0, L), (40.0, R)),
            (0, (100.0, L), (100.0, R)),
            (0, (100.0, L), (160.0, R)),
        ]);
        let p = plan(&w);
        assert_eq!((p.count, p.of.clone()), (1, vec![Some(0); 3]));
        // Its lines meet where it comes in; the two ends of the trunk bend.
        assert_eq!(
            p.dots,
            [Dot {
                lane: 0,
                y: 100.0,
                lines: vec![0, 1, 2]
            }]
        );
        assert_eq!(p.bends, [(false, true), (false, false), (false, true)]);
    }

    #[test]
    fn a_line_alone_bends_twice_and_a_level_one_not_at_all() {
        let p = plan(&wires(&[
            (0, (100.0, L), (40.0, R)),
            (1, (200.0, L), (200.0, R)),
        ]));
        assert_eq!((p.count, p.of.clone()), (1, vec![Some(0), None]));
        assert_eq!(p.bends, [(true, true), (false, false)]);
        assert_eq!(p.dots, []);
    }

    #[test]
    fn two_sources_into_one_arrow_meet_at_a_dot() {
        let w = wires(&[(0, (40.0, L), (100.0, R)), (1, (160.0, L), (100.0, R))]);
        let p = plan(&w);
        // The one nearer to the arrow is joined there, the other bends.
        let near = if p.of[0] > p.of[1] { 0 } else { 1 };
        assert_eq!(p.dots.len(), 1, "{p:?}");
        assert_eq!(p.dots[0].lines, [near]);
        assert_eq!(p.bends[1 - near], (true, true));
        assert_eq!(crossings(&w, &p), 0);
    }

    #[test]
    fn the_lanes_stand_where_the_fewest_lines_cross() {
        // Three lines down side by side: only the lowest first keeps them
        // apart.
        let w = wires(&[
            (0, (10.0, L), (280.0, R)),
            (1, (20.0, L), (290.0, R)),
            (2, (30.0, L), (300.0, R)),
        ]);
        let p = plan(&w);
        assert_eq!(p.of, [Some(2), Some(1), Some(0)]);
        assert_eq!(crossings(&w, &p), 0);
        // Out and back on one side: the wider one farther out.
        let w = wires(&[(0, (10.0, L), (100.0, L)), (1, (40.0, L), (70.0, L))]);
        let p = plan(&w);
        assert_eq!(p.of, [Some(1), Some(0)]);
        assert_eq!(crossings(&w, &p), 0);
    }

    #[test]
    fn trunks_one_above_the_other_share_a_lane() {
        let w = wires(&[
            (0, (10.0, L), (60.0, R)),
            (1, (100.0, L), (160.0, R)),
            (2, (130.0, L), (200.0, R)),
        ]);
        let p = plan(&w);
        assert_eq!(p.count, 2);
        assert_eq!(p.of[0], Some(0));
        assert_ne!(p.of[1], p.of[2]);
    }

    #[test]
    fn the_order_found_is_the_best_of_all_and_many_sources_get_one_too() {
        let mut seed = 5u64;
        let mut pick = |m: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % m
        };
        for _ in 0..60 {
            // Five sources, each at its own height, into shared arrows.
            let mut all = Vec::new();
            for s in 0..5usize {
                let from = (s as f64 * 24.0, pick(2) == 0);
                for _ in 0..=pick(3) {
                    all.push((s, from, (200.0 + 12.0 * pick(6) as f64, pick(2) == 0)));
                }
            }
            let w = wires(&all);
            let found = crossings(&w, &plan(&w));
            // Every order of the five, each in a lane of its own.
            let mut least = usize::MAX;
            let mut order = [0usize, 1, 2, 3, 4];
            let mut c = [0usize; 5];
            let mut see = |order: &[usize; 5]| {
                let lanes = Lanes {
                    of: w
                        .iter()
                        .map(|x| order.iter().position(|&o| o == x.source))
                        .collect(),
                    ..Lanes::default()
                };
                least = least.min(crossings(&w, &lanes));
            };
            see(&order);
            let mut i = 0;
            while i < 5 {
                if c[i] < i {
                    let other = if i % 2 == 0 { 0 } else { c[i] };
                    order.swap(other, i);
                    see(&order);
                    c[i] += 1;
                    i = 0;
                } else {
                    c[i] = 0;
                    i += 1;
                }
            }
            assert_eq!(found, least, "{w:?}");
        }
        // Twenty sources: more than every order can be tried for.
        let all: Vec<_> = (0..20)
            .map(|s| (s, (s as f64 * 12.0, L), (600.0 + s as f64 * 12.0, R)))
            .collect();
        let w = wires(&all);
        let p = plan(&w);
        assert_eq!(p.count, 20);
        assert_eq!(crossings(&w, &p), 0);
    }
}
