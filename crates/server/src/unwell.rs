//! For how long a thing has not been well (#345), counted read after read:
//! one count for the devices' clocks, the dsync nodes and the services.
//! Pure: the times are given in.

use std::time::Duration;

use dcontroller_api::HELD_MS;

/// The steps an answer says a count in: a page that compares two answers
/// finds a new one once a step, never at every read.
const STEP_MS: u64 = 10_000;

/// The count, ms, at a read that finds the thing `ill` or not: since the
/// first read that did, `None` while it is well. `before`: the count at the
/// read before it, and how long ago that read was; one more than `gap` ago
/// says nothing of the time between them, so the count starts anew.
pub fn count(ill: bool, before: Option<(Option<u64>, Duration)>, gap: Duration) -> Option<u64> {
    let so_far = before.filter(|(_, ago)| *ago <= gap).and_then(|(ms, ago)| {
        let ago = u64::try_from(ago.as_millis()).unwrap_or(u64::MAX);
        ms.map(|ms| ms.saturating_add(ago))
    });
    ill.then(|| so_far.unwrap_or(0))
}

/// A count as an answer says it: whole [`STEP_MS`], never above
/// [`HELD_MS`], the most anybody asks.
pub fn said(ms: u64) -> u64 {
    ms.min(HELD_MS) / STEP_MS * STEP_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: Duration = Duration::from_secs(10);

    #[test]
    fn a_trouble_is_counted_from_its_first_read_and_forgotten_once_well() {
        let two = Duration::from_millis(2_100);
        assert_eq!(count(false, None, GAP), None);
        // The first read of all, and the first one after a good one.
        assert_eq!(count(true, None, GAP), Some(0));
        assert_eq!(count(true, Some((None, two)), GAP), Some(0));
        assert_eq!(count(true, Some((Some(0), two)), GAP), Some(2_100));
        assert_eq!(count(true, Some((Some(2_100), two)), GAP), Some(4_200));
        assert_eq!(count(false, Some((Some(4_200), two)), GAP), None);
    }

    #[test]
    fn a_gap_in_the_reads_starts_the_count_anew() {
        assert_eq!(count(true, Some((Some(50_000), GAP)), GAP), Some(60_000));
        let over = GAP + Duration::from_millis(1);
        assert_eq!(count(true, Some((Some(50_000), over)), GAP), Some(0));
    }

    #[test]
    fn an_answer_says_whole_steps_and_a_minute_at_most() {
        assert_eq!(
            [0, 9_999, 10_000, 59_999, 60_000, 61_000, u64::MAX].map(said),
            [0, 0, 10_000, 50_000, 60_000, 60_000, 60_000]
        );
    }
}
