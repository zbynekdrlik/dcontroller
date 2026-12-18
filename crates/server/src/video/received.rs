//! The frames a video connection received in its node's newest read
//! (#294): camera-box counts an OBS input's `frames_received` since
//! `counters_since`, and a frozen input (resolume-pp switched off behind
//! `ndi:strih-pp:CG-obs`) is still reported, with the same count, the
//! same last latency and its node answering. Only the count's growth
//! between two reads says frames arrive, so the event's readiness
//! (`crate::readiness`) reads it.

use super::Counters;

/// What `now`'s received frames grew by since `before`: a new run or a
/// reconnect (`counters_since`), or a count that fell, counts its new
/// value from zero. `None` while its node counts none, on the first read
/// that counts (what it counted came before dcontroller looked), and on a
/// read after an ask of the node that failed (`missed`: `before` is older
/// than one read, and the frames it counted before an input froze would
/// make the frozen input look alive for a read).
pub fn delta_received(before: Option<&Counters>, now: &Counters, missed: bool) -> Option<u64> {
    let z = now.received?;
    let b = before.filter(|_| !missed)?;
    let a = b.received?;
    let fresh = b.run_id != now.run_id || b.since != now.since;
    Some(if fresh || z < a { z } else { z - a })
}

#[cfg(test)]
mod tests {
    use super::super::ConnRead;
    use super::*;

    fn read(run: &str, since: &str, received: Option<u64>) -> Counters {
        Counters {
            run_id: run.into(),
            since: since.into(),
            received,
            ..Counters::default()
        }
    }

    #[test]
    fn the_frames_a_read_received_are_what_its_count_grew_by_and_a_frozen_input_is_zero() {
        let first = read("r1", "s1", Some(1000));
        // The first read: what it counted came before dcontroller looked.
        assert_eq!(delta_received(None, &first), None);
        // Frames arriving: ~30 a second over a 10 s read.
        let next = read("r1", "s1", Some(1300));
        assert_eq!(delta_received(Some(&first), &next), Some(300));
        // The source off behind the input: reported, the count unmoved.
        assert_eq!(delta_received(Some(&next), &next), Some(0));
        // A new run, a reconnect, a count that fell: from zero.
        assert_eq!(
            delta_received(Some(&next), &read("r2", "s1", Some(40))),
            Some(40)
        );
        // The same run's follower restarted (`counters_since` moved, the
        // cumulative count did not): its growth, never the whole count
        // (review of PR #295: a frozen input read ok for a read).
        assert_eq!(
            delta_received(Some(&next), &read("r1", "s2", Some(2000))),
            Some(700)
        );
        assert_eq!(
            delta_received(Some(&next), &read("r1", "s2", Some(1300))),
            Some(0)
        );
        assert_eq!(
            delta_received(Some(&next), &read("r1", "s1", Some(7))),
            Some(7)
        );
        // A node that counts none, or starts to count: no figure yet.
        assert_eq!(delta_received(Some(&next), &read("r1", "s1", None)), None);
        assert_eq!(delta_received(Some(&read("r1", "s1", None)), &next), None);
        // The node silent for a read (one ask timed out), then back in the
        // same run: its growth since the last read it answered, never "not
        // compared" (review of PR #295: the strip flashed red for a read).
        let back = read("r1", "s1", Some(1300));
        assert_eq!(delta_received(Some(&first), &back), Some(300));
        assert_eq!(delta_received(Some(&back), &back), Some(0));
    }

    #[test]
    fn a_received_count_of_the_wrong_type_is_none_and_never_refuses_the_read() {
        let c = |json: &str| serde_json::from_str::<ConnRead>(json).unwrap();
        let counted = c(r#"{"id": "ndi:strih-pp:CG-obs", "frames_received": 98765}"#);
        assert_eq!(Counters::of("r1", &counted).received, Some(98765));
        for odd in [r#""98765""#, "-1", "1.5", "null"] {
            let conn = c(&format!(r#"{{"id": "a", "frames_received": {odd}}}"#));
            assert_eq!(Counters::of("r1", &conn).received, None, "{odd}");
        }
        assert_eq!(Counters::of("r1", &c(r#"{"id": "a"}"#)).received, None);
    }
}
