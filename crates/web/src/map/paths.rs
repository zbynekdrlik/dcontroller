//! The Map's line paths (#213, #345): a line between two boxes is level
//! and upright pieces with round bends (its points from [`super::route`]),
//! a device's loop on itself one curve, a bridge's way a short straight
//! line. Each gives its SVG path and where its label may sit, best first
//! ([`super::labels`] picks the ones drawn). Pure.

use super::Rect;
use super::route::Way;

/// `p`'s three last points as a path's `C` piece.
fn cubic(p: [(f64, f64); 4]) -> String {
    format!(
        " C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
        p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1
    )
}

/// How round a line's bends are.
const BEND: f64 = 7.0;

/// A line through its points: straight from each to the next, round where
/// it bends.
pub fn line(w: &Way) -> String {
    let p = &w.points;
    let mut d = format!("M{:.1},{:.1}", p[0].0, p[0].1);
    for i in 1..p.len() {
        let (x, y) = p[i];
        let next = p.get(i + 1).filter(|_| w.round[i]);
        let Some(&(nx, ny)) = next else {
            d.push_str(&format!(" L{x:.1},{y:.1}"));
            continue;
        };
        let (px, py) = p[i - 1];
        let long = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() + (a.1 - b.1).abs();
        // Half of a short piece: the bend at its other end has the rest.
        let r = BEND
            .min(long((px, py), (x, y)) / 2.0)
            .min(long((x, y), (nx, ny)) / 2.0);
        let toward = |(ax, ay): (f64, f64), by: f64| {
            (x + (ax - x).clamp(-by, by), y + (ay - y).clamp(-by, by))
        };
        let (a, z) = (toward((px, py), r), toward((nx, ny), r));
        d.push_str(&format!(" L{:.1},{:.1}", a.0, a.1));
        // A quarter of a circle, near enough.
        let k = r * 0.45;
        d.push_str(&cubic([a, toward((px, py), k), toward((nx, ny), k), z]));
    }
    d
}

/// Where a line's label, `lw` wide, may sit: beside its receiver's arrow
/// first (`into`: which way the gap is from there), as the latency is the
/// receiver's, then back along the line.
pub fn spots(points: &[(f64, f64)], into: f64, lw: f64) -> Vec<(f64, f64)> {
    let (x, y) = points[points.len() - 1];
    let mut out = vec![(x + (lw / 2.0 + 16.0) * into, y)];
    for w in points.windows(2).rev() {
        let (a, z) = (w[1], w[0]);
        let steps = (((a.0 - z.0).abs() + (a.1 - z.1).abs()) / 24.0)
            .ceil()
            .max(1.0) as usize;
        out.extend((1..=steps).map(|i| {
            let t = i as f64 / steps as f64;
            (a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t)
        }));
    }
    out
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
    let d = format!(
        "M{x:.1},{:.1}{}",
        y - 12.0,
        cubic([
            (x, y - 12.0),
            (x + 64.0, y - 34.0),
            (x + 64.0, y + 34.0),
            (x, y + 12.0),
        ])
    );
    (d, vec![(x + 48.0 + lw / 2.0, y)])
}
