//! Where a JPEG XS line lost its pictures (#283, owner 17.12.2026: "musi
//! byt jasne ci sa stratili framy lebo sa nestihli spracovat alebo sa
//! nestihli prijat"): the main place in plain words, every place's count,
//! and each loss with its time, how busy the PC was and its programs. Pure.
//!
//! The PC's counts are packets of its whole network card (the video
//! queue: of its JPEG XS sockets), the link's own are pictures: never one
//! sum, and the main place is judged by pictures.

use crate::map::num;
use dcontroller_api::{VideoConn, VideoHistory, VideoLoss, VideoWhy};

/// The tile's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub main: &'static str,
    pub detail: String,
}

/// What the range of `h` holds, as the Map's windows give it.
pub fn in_range(h: &VideoHistory) -> VideoWhy {
    let mut w = VideoWhy::default();
    for p in &h.points {
        w.late += p.late.unwrap_or(0);
        w.nothing += p.nothing.unwrap_or(0);
    }
    for l in &h.losses {
        w.card += l.card;
        w.kernel += l.kernel;
        w.queue += l.queue_video;
    }
    w
}

/// Where the pictures were lost: `damaged` ones and `w`'s; `None` when
/// none was.
pub fn reason(c: &VideoConn, damaged: u64, w: VideoWhy) -> Option<Reason> {
    let received = damaged + w.nothing;
    if received + w.late == 0 {
        return None;
    }
    let on_pc = w.card + w.kernel + w.queue;
    let main = if w.late > received {
        "Not processed in time"
    } else if c.stages && on_pc == 0 && c.stages_unread.is_empty() {
        "Lost before the PC"
    } else {
        "Not received in time"
    };
    let some = |n: u64, text: &str| (n > 0).then(|| format!("{text} {}", num(n)));
    let mut parts: Vec<String> = [
        some(w.card, "network card dropped packets:"),
        some(w.kernel, "kernel dropped packets:"),
        some(w.queue, "video queue full, packets:"),
        some(w.nothing, "pictures that never arrived:"),
        some(w.late, "pictures OBS took too late:"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !c.stages {
        parts.push(format!("{} does not say where", c.node));
    } else if !c.stages_unread.is_empty() {
        parts.push(format!("not read: {}", c.stages_unread.join(", ")));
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
pub const ROWS: usize = 100;

/// Every loss of the range, newest first: the PC's, and the pictures OBS
/// took too late or that never arrived (which their node does not time
/// with a busy PC). At most [`ROWS`].
pub fn rows(h: &VideoHistory) -> Vec<Row> {
    let pictures = h.points.iter().filter_map(|p| {
        let place = [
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
    let mut out: Vec<Row> = h.losses.iter().map(row).chain(pictures).collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.t));
    out.truncate(ROWS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::VideoPoint;

    fn conn(stages: bool, unread: &[&str]) -> VideoConn {
        VideoConn {
            node: "stream-pp".into(),
            kind: "jxs".into(),
            stages,
            stages_unread: unread.iter().map(|s| (*s).to_owned()).collect(),
            ..VideoConn::default()
        }
    }

    #[test]
    fn the_main_place_is_where_most_pictures_were_lost() {
        let c = conn(true, &[]);
        let why = |w, damaged| reason(&c, damaged, w).unwrap();
        let w = VideoWhy {
            card: 586,
            queue: 9493,
            late: 3,
            ..VideoWhy::default()
        };
        assert_eq!(
            why(w, 38),
            Reason {
                main: "Not received in time",
                detail: "network card dropped packets: 586 · video queue full, packets: 9 493 · pictures OBS took too late: 3".into(),
            }
        );
        // More pictures taken too late than damaged: the PC's packets,
        // a count of another unit, do not outweigh them.
        assert_eq!(
            why(VideoWhy { late: 43, ..w }, 38).main,
            "Not processed in time"
        );
        // The PC dropped nothing and says so: before it.
        assert_eq!(why(VideoWhy::default(), 5).main, "Lost before the PC");
        assert_eq!(reason(&c, 0, VideoWhy::default()), None);
        // Packets another link lost: this one lost no picture, no reason.
        assert_eq!(
            reason(
                &c,
                0,
                VideoWhy {
                    card: 9,
                    ..VideoWhy::default()
                }
            ),
            None
        );
    }

    #[test]
    fn a_counter_not_read_or_not_published_never_says_nothing_was_dropped() {
        let r = reason(&conn(true, &["card"]), 5, VideoWhy::default()).unwrap();
        assert_eq!(
            (r.main, r.detail.as_str()),
            ("Not received in time", "not read: card")
        );
        let r = reason(&conn(false, &[]), 5, VideoWhy::default()).unwrap();
        assert_eq!(
            (r.main, r.detail.as_str()),
            ("Not received in time", "stream-pp does not say where")
        );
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
            points: vec![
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
        let w = in_range(&h);
        assert_eq!((w.card, w.queue, w.late), (380, 0, 2));
    }
}
