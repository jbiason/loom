//! When days start and end in a timezone, for the spinners that make an entry
//! per day.

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;

/// How long after a day is over it's sent, so that the last of what
/// happened in it has time to arrive.
const DELAY: TimeDelta = TimeDelta::hours(3);

/// The newest day that can be sent at `now`.
pub fn last_ready(now: DateTime<Utc>, timezone: Tz) -> NaiveDate {
    let today = (now - DELAY).with_timezone(&timezone).date_naive();
    today - Days::new(1)
}

/// The first moment of `day`. Usually midnight, but where the clocks move
/// forward at midnight that hour is skipped, and the day starts later.
pub fn start(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    let midnight = day.and_time(NaiveTime::MIN);
    // More than a day, for the places that skipped a whole one by moving
    // across the date line.
    (0..48)
        .find_map(|hours| {
            let time = midnight + TimeDelta::hours(hours);
            timezone.from_local_datetime(&time).earliest()
        })
        .expect("no timezone ever skipped two days")
        .with_timezone(&Utc)
}

/// The end of `day`, which is when the next one starts.
pub fn end(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    start(day + Days::new(1), timezone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time, from RFC 3339.
    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// A day, from `YYYY-MM-DD`.
    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn waits_after_a_day_is_over() {
        let ready = |now| last_ready(time(now), Tz::America__Sao_Paulo).to_string();
        // 02:59 and 03:00 there.
        assert_eq!(ready("2026-12-26T05:59:59Z"), "2026-12-24");
        assert_eq!(ready("2026-12-26T06:00:00Z"), "2026-12-25");
        assert_eq!(ready("2026-12-27T05:59:59Z"), "2026-12-25");
    }

    #[test]
    fn finds_where_days_start() {
        for (day, timezone, at) in [
            ("2026-12-26", Tz::UTC, "2026-12-26T00:00:00Z"),
            ("2026-12-26", Tz::America__Sao_Paulo, "2026-12-26T03:00:00Z"),
            // The clocks moved from 00:00 to 01:00.
            ("2018-11-04", Tz::America__Sao_Paulo, "2018-11-04T03:00:00Z"),
            // They moved from 00:00 back to 23:00 of the day before.
            ("2018-02-18", Tz::America__Sao_Paulo, "2018-02-18T03:00:00Z"),
            // They moved from 01:00 back to 00:00: the first one counts.
            ("2026-11-01", Tz::America__Havana, "2026-11-01T04:00:00Z"),
            // A day that didn't exist starts with the next one.
            ("2011-12-30", Tz::Pacific__Apia, "2011-12-30T10:00:00Z"),
            ("2011-12-31", Tz::Pacific__Apia, "2011-12-30T10:00:00Z"),
        ] {
            assert_eq!(start(date(day), timezone), time(at), "{day} {timezone}");
        }
    }
}
