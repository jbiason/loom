//! In which days a game was played. Steam only tells how long that was in
//! total, and when the game was last closed.
//!
//! The time is counted back from when the game was closed. That alone would be
//! wrong for a game left open with the computer suspended, which Steam doesn't
//! count: so each check notes the game that is open, and the time when it
//! wasn't seen is skipped.
//!
//! Nothing here uses the network, the disk or the clock.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use loom_client::days;
use serde::{Deserialize, Serialize};

/// A stretch of time.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Span {
    pub from: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

/// What was played of a game in a day.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Part {
    pub minutes: u32,

    /// When it stopped being played, in that day.
    pub until: DateTime<Utc>,
}

/// Adds to `spans`, given from the oldest, that the game was open at `at`. If
/// it had been seen no longer than `gap` before, it was open since then.
pub fn see(spans: &mut Vec<Span>, at: DateTime<Utc>, gap: TimeDelta) {
    match spans.last_mut() {
        Some(last) if at <= last.until => {}
        Some(last) if at - last.until <= gap => last.until = at,
        _ => spans.push(Span {
            from: at,
            until: at,
        }),
    }
}

/// Splits the `minutes` a game was played by day, counting back from `end`,
/// when it was closed or last seen open. The time between the `spans` when it
/// was seen open is skipped. What doesn't fit in them was before the first
/// one: the game was opened some time before it was seen.
pub fn by_day(
    minutes: u32,
    end: DateTime<Utc>,
    spans: &[Span],
    timezone: Tz,
) -> BTreeMap<NaiveDate, Part> {
    // Find when it was played, from the newest.
    let mut played = Vec::new();
    let mut left = TimeDelta::minutes(minutes.into());
    let mut until = end;
    for span in spans.iter().rev() {
        until = until.min(span.until);
        let from = span.from.max(until - left);
        if from < until {
            played.push(Span { from, until });
            left -= until - from;
            until = from;
        }
    }
    played.push(Span {
        from: until - left,
        until,
    });

    // Cut that where days end, from the oldest. The total is rounded instead
    // of each part, so that the parts add up to it.
    let mut parts: BTreeMap<_, Part> = BTreeMap::new();
    let mut total = TimeDelta::zero();
    let mut counted = 0;
    for Span { mut from, until } in played.into_iter().rev() {
        while from < until {
            let day = from.with_timezone(&timezone).date_naive();
            let to = until.min(days::end(day, timezone));
            total += to - from;
            let rounded = (total + TimeDelta::seconds(30)).num_minutes();
            let part = parts.entry(day).or_insert(Part {
                minutes: 0,
                until: to,
            });
            part.minutes += u32::try_from(rounded - counted).expect("the total only grows");
            part.until = to;
            counted = rounded;
            from = to;
        }
    }
    parts.retain(|_, part| part.minutes > 0);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: TimeDelta = TimeDelta::minutes(30);

    /// A time on December 23rd, or the 24th, in UTC.
    fn time(day: u32, time: &str) -> DateTime<Utc> {
        format!("2026-12-{day}T{time}Z").parse().unwrap()
    }

    /// The spans of a game seen open at these times.
    fn seen(times: &[DateTime<Utc>]) -> Vec<Span> {
        let mut spans = Vec::new();
        for at in times {
            see(&mut spans, *at, GAP);
        }
        spans
    }

    /// The minutes of each day, by its number in the month.
    fn minutes(minutes: u32, end: DateTime<Utc>, spans: &[Span], timezone: Tz) -> Vec<(u32, u32)> {
        use chrono::Datelike;
        by_day(minutes, end, spans, timezone)
            .into_iter()
            .map(|(day, part)| (day.day(), part.minutes))
            .collect()
    }

    #[test]
    fn joins_the_times_seen() {
        let spans = seen(&[
            time(23, "20:00:00"),
            time(23, "20:15:00"),
            time(23, "20:45:00"),
            // Not in order, which the clock being set back can cause.
            time(23, "20:30:00"),
            time(23, "21:15:01"),
        ]);
        assert_eq!(
            spans,
            [
                Span {
                    from: time(23, "20:00:00"),
                    until: time(23, "20:45:00"),
                },
                Span {
                    from: time(23, "21:15:01"),
                    until: time(23, "21:15:01"),
                },
            ]
        );
    }

    #[test]
    fn counts_back_from_the_end() {
        let end = time(24, "00:30:00");
        assert_eq!(minutes(20, end, &[], Tz::UTC), [(24, 20)]);
        assert_eq!(minutes(90, end, &[], Tz::UTC), [(23, 60), (24, 30)]);
        // It's still the 23rd there.
        assert_eq!(minutes(90, end, &[], Tz::America__Sao_Paulo), [(23, 90)]);
        assert!(minutes(0, end, &[], Tz::UTC).is_empty());
        assert_eq!(minutes(60, time(24, "00:00:00"), &[], Tz::UTC), [(23, 60)]);
    }

    #[test]
    fn tells_when_it_stopped_in_each_day() {
        let parts = by_day(90, time(24, "00:30:00"), &[], Tz::UTC);
        let ends: Vec<_> = parts.values().map(|part| part.until).collect();
        assert_eq!(ends, [time(24, "00:00:00"), time(24, "00:30:00")]);
    }

    #[test]
    fn skips_the_time_suspended() {
        // Opened at 21:39, suspended at 22:44, and closed the next morning.
        let end = time(24, "07:13:00");
        let mut spans = seen(&[
            time(23, "21:50:00"),
            time(23, "22:05:00"),
            time(23, "22:20:00"),
            time(23, "22:35:00"),
            time(24, "07:11:00"),
        ]);
        see(&mut spans, end, GAP);
        assert_eq!(minutes(64, end, &spans, Tz::UTC), [(23, 62), (24, 2)]);
        // Without having seen it, it's all in the wrong day.
        assert_eq!(minutes(64, end, &[], Tz::UTC), [(24, 64)]);
    }

    #[test]
    fn parts_add_up() {
        // 30 seconds past the minute, on both sides of midnight.
        let end = time(24, "00:10:30");
        assert_eq!(minutes(21, end, &[], Tz::UTC), [(23, 11), (24, 10)]);
        // Less than half a minute isn't a part.
        let end = time(24, "00:00:20");
        assert_eq!(minutes(5, end, &[], Tz::UTC), [(23, 5)]);
    }

    #[test]
    fn ignores_what_was_seen_after_the_end() {
        let spans = seen(&[time(23, "20:00:00"), time(23, "22:00:00")]);
        let end = time(23, "20:10:00");
        assert_eq!(by_day(5, end, &spans, Tz::UTC).len(), 1);
        assert!(
            by_day(5, end, &spans, Tz::UTC)
                .values()
                .all(|part| part.until <= end)
        );
    }
}
