//! The arithmetic of a history kept in tiers (fine rows for a day, minutes
//! for 30 days, hours for a year), one for the latency history
//! (`history.rs`) and the switch ports (`switches/store.rs`, #215): which
//! rows a rollup rewrites, the hours a catch-up walks, a range's bucket and
//! the buckets' starts. Pure: the SQL stays with each store.

/// `t` rounded up to a whole `unit`.
pub fn ceil(t: i64, unit: i64) -> i64 {
    (t + unit - 1).div_euclid(unit) * unit
}

/// The fine rows a rollup at `at` turns into minutes, `[from, to)`: whole
/// minutes only (a part would replace a complete row), from `window`
/// before the minute `at` is in, never before the fine tier's prune edge
/// (`now - keep_fine`, rounded up to a minute).
pub fn minute_span(at: i64, window: i64, now: i64, keep_fine: i64) -> (i64, i64) {
    let minute = at - at.rem_euclid(60);
    (
        ((minute - window).div_euclid(60) * 60).max(ceil(now - keep_fine, 60)),
        minute,
    )
}

/// The minutes a rollup at `at` turns into hours, `[from, to)`: whole hours
/// only, from `window` before the hour before `at`'s, never before the
/// minutes' prune edge.
pub fn hour_span(at: i64, window: i64, now: i64, keep_minutes: i64) -> (i64, i64) {
    let hour = at - at.rem_euclid(3600);
    (
        ((hour - 3600 - window).div_euclid(3600) * 3600).max(ceil(now - keep_minutes, 3600)),
        hour,
    )
}

/// The window each catch-up step rolls: an hour and a minute.
pub const CATCH_UP_WINDOW: i64 = 3600 + 60;

/// The `at` of each catch-up step from the hour holding `since` up to
/// `now`, an hour at a time, so the store is never held long.
pub fn catch_up_steps(since: i64, now: i64) -> Vec<i64> {
    let mut at = since - since.rem_euclid(3600);
    let mut out = Vec::new();
    while at < now {
        out.push((at + 3600).min(now));
        at += 3600;
    }
    out
}

/// The bucket of a range of `span_s` read from a tier of `unit` seconds:
/// at most `points` buckets, each a whole number of units.
pub fn step(span_s: i64, unit: i64, points: i64) -> i64 {
    let per = (span_s.max(1) + points - 1) / points;
    ((per + unit - 1) / unit).max(1) * unit
}

/// The buckets' starts from `from` to `to`, on whole steps (the first one
/// holds `from`).
pub fn buckets(from: i64, to: i64, step: i64) -> Vec<i64> {
    let first = from - from.rem_euclid(step);
    (0..)
        .map(|k| first + k * step)
        .take_while(|&b| b <= to)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rollup_rewrites_whole_minutes_and_hours_inside_the_keep() {
        let now = 1_800_003_725;
        // 10 min back from the minute `now` is in.
        assert_eq!(
            minute_span(now, 600, now, 24 * 3600),
            (1_800_003_120, 1_800_003_720)
        );
        // Never before the fine tier's prune edge.
        assert_eq!(
            minute_span(now, 10 * 86_400, now, 3600).0,
            ceil(now - 3600, 60)
        );
        // The hour before `now`'s, 10 min more, whole hours.
        assert_eq!(
            hour_span(now, 600, now, 30 * 86_400),
            (1_799_996_400, 1_800_003_600)
        );
        assert_eq!(ceil(61, 60), 120);
        assert_eq!(ceil(60, 60), 60);
    }

    #[test]
    fn a_catch_up_walks_an_hour_at_a_time_to_now() {
        assert_eq!(catch_up_steps(7_300, 14_000), [10_800, 14_000]);
        // Mid-hour: that hour once, up to now.
        assert_eq!(catch_up_steps(14_000, 14_000), [14_000]);
        assert!(catch_up_steps(14_400, 14_400).is_empty());
    }

    #[test]
    fn a_range_takes_few_buckets_of_whole_units_on_whole_steps() {
        assert_eq!(step(300, 10, 1500), 10);
        assert_eq!(step(6 * 3600, 10, 1500), 20);
        assert_eq!(step(7 * 86_400, 60, 1500), 420);
        assert_eq!(step(1, 3600, 1500), 3600);
        assert_eq!(buckets(1_005, 1_030, 10), [1_000, 1_010, 1_020, 1_030]);
    }
}
