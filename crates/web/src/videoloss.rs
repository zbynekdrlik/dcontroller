//! Where a JPEG XS line lost its pictures (#283, owner 17.12.2026: "musi
//! byt jasne ci sa stratili framy lebo sa nestihli spracovat alebo sa
//! nestihli prijat"): the main place in plain words, every place's count,
//! and each loss with its time, how busy the PC was and its programs. Pure.
//!
//! Everything is counted in pictures. A picture lost beside (within
//! [`LOSS_NEAR_S`]) a loss on its receiver's PC was lost by the PC; with
//! none beside it, while the PC counted, before the PC; while nobody
//! counted, it is not known. The PC's packets (of all its traffic) only
//! name the place.

use crate::map::num;
use dcontroller_api::{LOSS_NEAR_S, VideoHistory, VideoLoss, VideoPoint};

/// The tile's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub main: &'static str,
    pub detail: String,
}

/// Where the pictures of `h` were lost, received by `node`; `None` when
/// none was.
pub fn reason(node: &str, h: &VideoHistory) -> Option<Reason> {
    let (mut on_pc, mut before, mut unknown, mut late) = (0, 0, 0, 0);
    let mut beside: Vec<&VideoLoss> = Vec::new();
    for (i, p) in h.points.iter().enumerate() {
        // It holds what was lost since the read before it, however long
        // its node was silent.
        let was = match i.checked_sub(1) {
            Some(i) => Some(h.points[i].t),
            None => h.before,
        };
        let step = p.t - was.unwrap_or(p.t);
        late += p.late.unwrap_or(0);
        let lost = p.lost + p.nothing.unwrap_or(0);
        if lost == 0 {
            continue;
        }
        let (from, to) = (p.t - step - LOSS_NEAR_S, p.t + LOSS_NEAR_S);
        let near: Vec<&VideoLoss> = h
            .losses
            .iter()
            .filter(|l| hits_video(l) && (from..=to).contains(&l.t))
            .collect();
        if !near.is_empty() {
            on_pc += lost;
            for l in near {
                if !beside.iter().any(|b| b.t == l.t) {
                    beside.push(l);
                }
            }
        } else if h.measured.iter().any(|(a, b)| *a <= from && to <= *b) {
            before += lost;
        } else {
            unknown += lost;
        }
    }
    let places = [
        (on_pc, "Not received in time"),
        (late, "Not processed in time"),
        (before, "Lost before the PC"),
        (unknown, "Not known"),
    ];
    // The most pictures; the first place on a tie.
    let most = places.iter().map(|p| p.0).max().filter(|n| *n > 0)?;
    let main = places.iter().find(|p| p.0 == most)?.1;
    let sum = |f: fn(&VideoLoss) -> u64| beside.iter().map(|l| f(l)).sum::<u64>();
    let stages = [
        (sum(|l| l.card), "network card"),
        (sum(|l| l.kernel), "kernel"),
        (sum(|l| l.queue_video), "video queue"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{what} {}", num(n)))
    .collect::<Vec<_>>()
    .join(", ");
    let pictures = |n: u64| format!("{} {}", num(n), if n == 1 { "picture" } else { "pictures" });
    let mut parts = Vec::new();
    if on_pc > 0 {
        parts.push(format!(
            "{} while {node} dropped packets ({stages})",
            pictures(on_pc)
        ));
    }
    if late > 0 {
        parts.push(format!("{} taken too late by OBS", pictures(late)));
    }
    if before > 0 {
        parts.push(format!("{} while {node} dropped nothing", pictures(before)));
    }
    if unknown > 0 {
        parts.push(format!("{} not measured on {node}", pictures(unknown)));
    }
    // A count its node does not publish is none, not 0.
    let none = |f: fn(&VideoPoint) -> Option<u64>| h.points.iter().all(|p| f(p).is_none());
    let silent: Vec<&str> = [
        (none(|p| p.late), "taken too late"),
        (none(|p| p.nothing), "never arrived"),
    ]
    .into_iter()
    .filter(|(no, _)| *no)
    .map(|(_, what)| what)
    .collect();
    if !silent.is_empty() {
        parts.push(format!("{node} does not count: {}", silent.join(", ")));
    }
    Some(Reason {
        main,
        detail: parts.join(" · "),
    })
}

/// Whether a PC's loss can have hit the video: another program's queue
/// alone cannot.
fn hits_video(l: &VideoLoss) -> bool {
    l.card + l.kernel + l.queue_video > 0
}

/// How busy the PC was.
fn busy(l: &VideoLoss) -> String {
    l.busy_pct
        .map_or_else(|| "–".to_owned(), |b| format!("{b:.0} %"))
}

/// One loss of the range, as its row says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub t: i64,
    pub place: String,
    pub busy: String,
    /// The programs behind it, percent of the whole PC each.
    pub top: String,
}

impl Row {
    /// The loss in one line, without what the node did not say.
    pub fn words(&self) -> String {
        let busy = (self.busy != "–").then(|| format!("PC busy {}", self.busy));
        [Some(self.place.clone()), busy, Some(self.top.clone())]
            .into_iter()
            .flatten()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// The newest loss on the PC that can have hit the video.
pub fn last(h: &VideoHistory) -> Option<Row> {
    h.losses.iter().rev().find(|l| hits_video(l)).map(row)
}

fn row(l: &VideoLoss) -> Row {
    let other = l.queue.saturating_sub(l.queue_video);
    let place = [
        (l.card, "network card"),
        (l.kernel, "kernel"),
        (l.queue_video, "video queue"),
        (other, "another program's queue"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{what} {}", num(n)))
    .collect::<Vec<_>>()
    .join(" · ");
    Row {
        t: l.t,
        place,
        busy: busy(l),
        top: l.top.join(", "),
    }
}

/// The most rows the list shows.
pub const ROWS: usize = 200;

/// Every loss of the last two days by the minute, newest first: the PC's, and the
/// pictures lost (which their node does not time with a busy PC).
pub fn rows(h: &VideoHistory) -> Vec<Row> {
    let pictures = h.recent_points.iter().filter_map(|p| {
        let place = [
            (p.lost, "damaged pictures"),
            (p.late.unwrap_or(0), "OBS too late, pictures"),
            (p.nothing.unwrap_or(0), "never arrived, pictures"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{what} {}", num(n)))
        .collect::<Vec<_>>()
        .join(" · ");
        (!place.is_empty()).then(|| Row {
            t: p.t,
            place,
            busy: "–".to_owned(),
            top: String::new(),
        })
    });
    let mut out: Vec<Row> = h.recent.iter().map(row).chain(pictures).collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.t));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loss(t: i64, card: u64, queue: u64, queue_video: u64) -> VideoLoss {
        VideoLoss {
            t,
            card,
            queue,
            queue_video,
            ..VideoLoss::default()
        }
    }

    /// Reads 10 s apart, `(t, damaged, late)`.
    fn history(
        points: &[(i64, u64, u64)],
        losses: Vec<VideoLoss>,
        measured: &[(i64, i64)],
    ) -> VideoHistory {
        VideoHistory {
            points: points
                .iter()
                .map(|(t, lost, late)| VideoPoint {
                    t: *t,
                    lost: *lost,
                    late: Some(*late),
                    nothing: Some(0),
                    ..VideoPoint::default()
                })
                .collect(),
            losses,
            measured: measured.to_vec(),
            ..VideoHistory::default()
        }
    }

    #[test]
    fn each_picture_goes_to_the_loss_beside_it() {
        let h = history(
            &[
                (990, 0, 0),
                (1000, 38, 0),
                (1010, 0, 3),
                (4990, 0, 0),
                (5000, 5, 0),
            ],
            vec![
                loss(985, 586, 13_385, 9493),
                loss(3000, 1, 0, 0),
                loss(4990, 0, 50, 0),
            ],
            &[(0, 9000)],
        );
        let r = reason("stream-pp", &h).unwrap();
        assert_eq!(r.main, "Not received in time");
        // The card's drop at 3000 hit no picture, the other program's queue
        // at 4990 is no loss of the video: those 5 were lost before the PC.
        assert_eq!(
            r.detail,
            "38 pictures while stream-pp dropped packets (network card 586, video queue 9 493) · 3 pictures taken too late by OBS · 5 pictures while stream-pp dropped nothing"
        );
        // One unrelated drop never takes hundreds lost at another time.
        let h = history(
            &[(0, 0, 0), (10, 0, 0), (4990, 0, 0), (5000, 500, 0)],
            vec![loss(1, 1, 0, 0)],
            &[(0, 9000)],
        );
        assert_eq!(reason("x", &h).unwrap().main, "Lost before the PC");
        // Most taken too late.
        let h = history(
            &[(0, 1, 0), (10, 0, 43)],
            vec![loss(1, 9, 0, 0)],
            &[(-900, 900)],
        );
        assert_eq!(reason("x", &h).unwrap().main, "Not processed in time");
        assert_eq!(
            reason("x", &history(&[(0, 0, 0)], vec![loss(1, 9, 0, 0)], &[])),
            None
        );
    }

    #[test]
    fn a_read_after_a_silent_node_holds_all_of_its_silence() {
        // 5 minutes silent, the PC's loss at their start: beside it.
        let h = history(
            &[(1000, 0, 0), (1010, 0, 0), (1310, 9, 0)],
            vec![loss(1015, 4, 0, 0)],
            &[(0, 9000)],
        );
        assert_eq!(reason("x", &h).unwrap().main, "Not received in time");
        // What its node does not count is said, not taken as 0.
        let mut h = h;
        h.points.iter_mut().for_each(|p| p.nothing = None);
        let d = reason("x", &h).unwrap().detail;
        assert!(d.ends_with(" · x does not count: never arrived"), "{d}");
    }

    #[test]
    fn the_ranges_first_read_reaches_back_to_the_one_before_it() {
        let mut h = history(&[(1300, 9, 0)], vec![loss(1015, 4, 0, 0)], &[(0, 9000)]);
        h.before = Some(1010);
        assert_eq!(reason("x", &h).unwrap().main, "Not received in time");
    }

    #[test]
    fn what_nobody_counted_is_not_known_never_lost_before_the_pc() {
        // Before the PC began to count, and too fresh for its next sample.
        for measured in [vec![], vec![(2000, 9000)], vec![(0, 1010)]] {
            let h = history(&[(990, 0, 0), (1000, 1, 0)], Vec::new(), &measured);
            let r = reason("stream-snv", &h).unwrap();
            assert_eq!(
                (r.main, r.detail.as_str()),
                ("Not known", "1 picture not measured on stream-snv"),
                "{measured:?}"
            );
        }
    }

    #[test]
    fn the_losses_are_newest_first_with_the_busy_pc_and_its_programs() {
        let loss = |t, card, queue, queue_video| VideoLoss {
            t,
            card,
            queue,
            queue_video,
            busy_pct: Some(85.4),
            top: vec!["python3 25".into(), "chrome 18".into()],
            ..VideoLoss::default()
        };
        let h = VideoHistory {
            recent_points: vec![
                VideoPoint {
                    t: 15,
                    late: Some(2),
                    ..VideoPoint::default()
                },
                VideoPoint {
                    t: 16,
                    late: Some(0),
                    ..VideoPoint::default()
                },
            ],
            losses: vec![loss(10, 380, 3892, 0), loss(20, 0, 50, 0)],
            recent: vec![loss(10, 380, 3892, 0), loss(20, 0, 50, 0)],
            ..VideoHistory::default()
        };
        let r = rows(&h);
        assert_eq!(r.iter().map(|r| r.t).collect::<Vec<_>>(), [20, 15, 10]);
        assert_eq!(r[0].place, "another program's queue 50");
        assert_eq!(r[1].place, "OBS too late, pictures 2");
        assert_eq!(
            (r[2].place.as_str(), r[2].busy.as_str(), r[2].top.as_str()),
            (
                "network card 380 · another program's queue 3 892",
                "85 %",
                "python3 25, chrome 18"
            )
        );
        // The last loss is one that can have hit the video.
        assert_eq!(last(&h).unwrap().t, 10);
        assert_eq!(
            last(&h).unwrap().words(),
            "network card 380 · another program's queue 3 892 · PC busy 85 % · python3 25, chrome 18"
        );
        assert_eq!(r[1].words(), "OBS too late, pictures 2");
    }
}
