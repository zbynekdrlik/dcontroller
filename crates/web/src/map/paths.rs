//! The Map's line paths (#213): every line is drawn from one cubic
//! formatter — a curve between two columns (straight through the gap it
//! keeps in each sub-column of "no place set" it passes), an arc out of a
//! column's side and back, a device's loop on itself — and a bridge's way
//! as a short straight line. Each gives its SVG path and where its label
//! may sit, best first ([`super::labels`] picks the ones drawn). Pure.

use super::Rect;

/// A cubic's point at `t`.
pub fn bezier(p: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    (
        (0..4).map(|i| w[i] * p[i].0).sum(),
        (0..4).map(|i| w[i] * p[i].1).sum(),
    )
}

/// Where a label may sit along a curve, best first: a line that crosses a
/// column has fewer free places, so along all of it.
const ALONG: [f64; 13] = [
    0.5, 0.36, 0.64, 0.26, 0.74, 0.18, 0.82, 0.44, 0.56, 0.31, 0.69, 0.12, 0.88,
];

/// `p`'s three last points as a path's `C` piece.
fn cubic(p: [(f64, f64); 4]) -> String {
    format!(
        " C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
        p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1
    )
}

/// One curve as a whole path, its label's places along all of it.
fn one(p: [(f64, f64); 4]) -> (String, Vec<(f64, f64)>) {
    (
        format!("M{:.1},{:.1}{}", p[0].0, p[0].1, cubic(p)),
        ALONG.iter().map(|&t| bezier(p, t)).collect(),
    )
}

/// A line through `points`: from the first to the last, curving from each
/// point to the next and straight through each gap (`points` = start, a
/// gap's way in and out per gap passed, end). Its label's places: along the
/// middle curve first.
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
        d.push_str(&cubic(p));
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

/// Inside one column: an arc out of a side (`right`) from `(x1, y1)` and
/// back in at `(x2, y2)`.
pub fn arc((x1, y1): (f64, f64), (x2, y2): (f64, f64), right: bool) -> (String, Vec<(f64, f64)>) {
    let out = (36.0 + (y2 - y1).abs() * 0.25).min(110.0) * if right { 1.0 } else { -1.0 };
    one([(x1, y1), (x1 + out, y1), (x2 + out, y2), (x2, y2)])
}

/// A bridge's way: a short vertical line between the bridge and its ASIO
/// side, `a` the line's start and `z` its end.
pub fn bridge(a: Rect, z: Rect, to_dante: bool) -> (String, Vec<(f64, f64)>) {
    let (dev, asio) = if to_dante { (z, a) } else { (a, z) };
    let x = dev.x + dev.w * if to_dante { 0.27 } else { 0.73 };
    let (y1, y2) = if to_dante {
        (asio.y, dev.y + dev.h)
    } else {
        (dev.y + dev.h, asio.y)
    };
    (
        format!("M{x:.1},{y1:.1} L{x:.1},{y2:.1}"),
        // One label above the other: a count of underruns is wide.
        vec![(x, (y1 + y2) / 2.0 + if to_dante { -12.0 } else { 12.0 })],
    )
}

/// A device subscribed to itself: a loop on its box's right side, its
/// label (`lw` wide) beside it.
pub fn self_loop(a: Rect, lw: f64) -> (String, Vec<(f64, f64)>) {
    let (x, y) = (a.x + a.w, a.mid_y());
    let (d, _) = one([
        (x, y - 12.0),
        (x + 64.0, y - 34.0),
        (x + 64.0, y + 34.0),
        (x, y + 12.0),
    ]);
    (d, vec![(x + 48.0 + lw / 2.0, y)])
}
