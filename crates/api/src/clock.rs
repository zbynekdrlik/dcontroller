//! Bratislava's clock: the one place that knows summer time, for the
//! server's words and days and the event plan (#259, #345, #386).

use time::{Date, Duration, Month, OffsetDateTime, Time, Weekday};

/// Hours ahead of UTC at `unix`: CET, and CEST from the last Sunday of March
/// to the last Sunday of October, 01:00 UTC.
fn ahead(unix: i64) -> Option<i64> {
    let year = OffsetDateTime::from_unix_timestamp(unix).ok()?.year();
    let last_sunday = |month: Month| {
        let mut d = Date::from_calendar_date(year, month, 31).ok()?;
        while d.weekday() != Weekday::Sunday {
            d = d.previous_day()?;
        }
        Some(d.with_hms(1, 0, 0).ok()?.assume_utc().unix_timestamp())
    };
    let summer = unix >= last_sunday(Month::March)? && unix < last_sunday(Month::October)?;
    Some(if summer { 2 } else { 1 })
}

/// A unix time as Bratislava's clock shows it (its date and time; the
/// offset stays UTC's).
pub fn local(unix: i64) -> Option<OffsetDateTime> {
    let t = OffsetDateTime::from_unix_timestamp(unix).ok()?;
    t.checked_add(Duration::hours(ahead(unix)?))
}

/// The unix time at which Bratislava's clock shows `time` on `day`: the
/// first of two in October's double hour, the hour after in March's missing
/// one.
pub fn unix_of(day: Date, time: Time) -> Option<i64> {
    let shown = day.with_time(time).assume_utc().unix_timestamp();
    let summer = shown - 2 * 3600;
    Some(if ahead(summer)? == 2 {
        summer
    } else {
        shown - 3600
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_of_the_day_is_the_same_both_ways_in_winter_and_in_summer() {
        let day = |y, m, d| Date::from_calendar_date(y, m, d).unwrap();
        let at = |h, m| Time::from_hms(h, m, 0).unwrap();
        // 27.12.2026 08:00 CET, 5.7.2026 08:00 CEST.
        let winter = unix_of(day(2026, Month::December, 27), at(8, 0)).unwrap();
        assert_eq!(winter, 1_798_354_800);
        let summer = unix_of(day(2026, Month::July, 5), at(8, 0)).unwrap();
        assert_eq!(summer, 1_783_231_200);
        for (unix, hour) in [(winter, 8), (summer, 8)] {
            let t = local(unix).unwrap();
            assert_eq!((t.hour(), t.minute()), (hour, 0));
        }
        // The night of 28 to 29.3.2026: 02:30 is not there.
        let gap = unix_of(day(2026, Month::March, 29), at(2, 30)).unwrap();
        assert_eq!(local(gap).unwrap().hour(), 3);
        // 25.10.2026 has 02:30 twice: the first.
        let twice = unix_of(day(2026, Month::October, 25), at(2, 30)).unwrap();
        assert_eq!(local(twice).unwrap().hour(), 2);
        assert_eq!(local(twice + 3600).unwrap().hour(), 2);
    }
}
