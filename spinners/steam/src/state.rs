//! What an account had played at the last check, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.
//!
//! Steam only tells how long each game was played in total, so this is what
//! tells what's new.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    num::NonZeroU32,
};

use chrono::{DateTime, Days, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

use crate::{
    playtime::{self, Part, Span},
    steam::Playtime,
};

/// How many of the last days are kept, to be sent again if they gain any time.
const KEPT_DAYS: u64 = 14;

/// The default is nothing: a lost file means starting from now, as in the
/// first run.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// When the first check was. What was played before doesn't count.
    pub start: Option<DateTime<Utc>>,

    /// The days with something that isn't in Loom yet.
    pub unsent: BTreeSet<NaiveDate>,

    /// How long each game was played, ever, by its number.
    #[serde(with = "by_number")]
    pub games: BTreeMap<u32, Total>,

    /// When the games were seen open, since the last time that counted.
    #[serde(with = "by_number")]
    pub seen: BTreeMap<u32, Vec<Span>>,

    /// What was played in each of the last days.
    pub days: BTreeMap<NaiveDate, Day>,
}

/// How long a game was played, at the last check.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Total {
    pub minutes: u32,

    /// When it was last closed.
    pub closed: DateTime<Utc>,
}

/// What was played in a day.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Day {
    /// Since when Steam fails to tell the achievements of its games, if it
    /// does.
    pub failing: Option<DateTime<Utc>>,

    /// Each game, by its number.
    #[serde(with = "by_number")]
    pub games: BTreeMap<u32, Part>,
}

/// What a check found.
pub struct Check<'a> {
    /// When it was.
    pub at: DateTime<Utc>,

    /// The game open then.
    pub playing: Option<u32>,
    pub playtimes: &'a [Playtime],

    /// The minutes between checks.
    pub interval: NonZeroU32,

    /// Where days start and end.
    pub timezone: Tz,
}

impl State {
    /// Notes (without saving it) what was played since the last check, and in
    /// which days. The first time, only how things are.
    pub fn note(&mut self, check: &Check) {
        // Twice the interval, as a check can fail or take long.
        let gap = TimeDelta::minutes(i64::from(check.interval.get()) * 2);
        if let Some(id) = check.playing {
            playtime::see(self.seen.entry(id).or_default(), check.at, gap);
        }

        if let Some(start) = self.start {
            for game in check.playtimes {
                let known = self.games.get(&game.id).copied();
                // If it wasn't closed since the last check, it's still open.
                let open = known.map_or(check.playing == Some(game.id), |known| {
                    game.closed <= known.closed
                });
                let end = if open {
                    check.at
                } else {
                    game.closed.min(check.at)
                };
                let minutes = gained(known, game.minutes, end - start);
                if minutes == 0 {
                    continue;
                }
                let mut spans = self.seen.remove(&game.id).unwrap_or_default();
                playtime::see(&mut spans, end, gap);
                self.add(game.id, minutes, end, &spans, check);
                // What it was seen open until now is counted already.
                if check.playing == Some(game.id) {
                    playtime::see(self.seen.entry(game.id).or_default(), check.at, gap);
                }
            }
        } else {
            self.start = Some(check.at);
        }

        for game in check.playtimes {
            let total = Total {
                minutes: game.minutes,
                closed: game.closed,
            };
            self.games.insert(game.id, total);
        }
        self.forget(oldest(check));
    }

    /// Adds the `minutes` gained by a game to the days it was played in (see
    /// `playtime::by_day`).
    fn add(&mut self, game: u32, minutes: u32, end: DateTime<Utc>, spans: &[Span], check: &Check) {
        for (day, part) in playtime::by_day(minutes, end, spans, check.timezone) {
            let Part { minutes, until } = part;
            // Sending it again would replace all it had with only this.
            if day < oldest(check) {
                tracing::warn!(game, minutes, %day, "Played too long ago; leaving it out");
                continue;
            }
            tracing::info!(game, minutes, %day, "Played");
            let games = &mut self.days.entry(day).or_default().games;
            let known = games.entry(game).or_default();
            known.minutes += minutes;
            known.until = known.until.max(until);
            self.unsent.insert(day);
        }
    }

    /// Forgets the days before `oldest` that are in Loom, and when games were
    /// seen open before it.
    fn forget(&mut self, oldest: NaiveDate) {
        let unsent = &self.unsent;
        self.days
            .retain(|day, _| *day >= oldest || unsent.contains(day));
        self.seen.retain(|_, spans| {
            spans
                .last()
                .is_some_and(|span| span.until.date_naive() >= oldest)
        });
    }

    /// Loads the state of `name`, or the default if it has none.
    pub fn load(name: &str) -> io::Result<Self> {
        match fs::read_to_string(path(name)) {
            Ok(text) => toml::from_str(&text).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Saves it as the state of `name`.
    pub fn save(&self, name: &str) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        write_private(&path(name), &text)
    }
}

/// The oldest day that is kept.
fn oldest(check: &Check) -> NaiveDate {
    let today = check.at.with_timezone(&check.timezone).date_naive();
    today - Days::new(KEPT_DAYS)
}

/// How many of a game's `minutes` came since it was `known`.
///
/// One that wasn't known is new if all of them fit in the time since the first
/// check (`since`), with one more for Steam rounding them up. Otherwise, it's
/// an old one that Steam didn't tell about before.
fn gained(known: Option<Total>, minutes: u32, since: TimeDelta) -> u32 {
    match known {
        Some(known) => minutes.saturating_sub(known.minutes),
        None if TimeDelta::minutes(minutes.into()) <= since + TimeDelta::minutes(1) => minutes,
        None => 0,
    }
}

/// Reads and writes maps by a game's number. TOML only has text as keys.
mod by_number {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    /// Writes the numbers as text.
    pub fn serialize<T: Serialize, S: Serializer>(
        map: &BTreeMap<u32, T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_map(map.iter().map(|(id, value)| (id.to_string(), value)))
    }

    /// Reads the numbers from text.
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<u32, T>, D::Error> {
        BTreeMap::<String, T>::deserialize(deserializer)?
            .into_iter()
            .map(|(id, value)| Ok((id.parse().map_err(D::Error::custom)?, value)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time in December 2026, in UTC.
    fn time(day: u32, time: &str) -> DateTime<Utc> {
        format!("2026-12-{day:02}T{time}Z").parse().unwrap()
    }

    /// A day in December 2026.
    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    /// A game as Steam tells it.
    fn game(id: u32, minutes: u32, closed: DateTime<Utc>) -> Playtime {
        Playtime {
            id,
            minutes,
            closed,
        }
    }

    /// Notes a check, every 15 minutes, with days in UTC.
    fn check(state: &mut State, at: DateTime<Utc>, playing: Option<u32>, playtimes: &[Playtime]) {
        state.note(&Check {
            at,
            playing,
            playtimes,
            interval: NonZeroU32::new(15).unwrap(),
            timezone: Tz::UTC,
        });
    }

    /// The minutes of each game in a day.
    fn games(state: &State, day: u32) -> Vec<(u32, u32)> {
        let day = state.days.get(&date(day));
        let games = day.into_iter().flat_map(|day| &day.games);
        games.map(|(id, part)| (*id, part.minutes)).collect()
    }

    #[test]
    fn counts_from_the_first_check() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        check(
            &mut state,
            time(23, "20:00:00"),
            None,
            &[game(10, 600, old)],
        );
        assert!(state.days.is_empty() && state.unsent.is_empty());

        let closed = time(23, "20:50:00");
        let playtimes = [game(10, 621, closed)];
        check(&mut state, time(23, "21:00:00"), None, &playtimes);
        assert_eq!(games(&state, 23), [(10, 21)]);
        assert_eq!(state.days[&date(23)].games[&10].until, closed);
        assert_eq!(state.unsent, [date(23)].into());

        // Nothing new.
        let before = toml::to_string(&state).unwrap();
        check(&mut state, time(23, "21:15:00"), None, &playtimes);
        assert_eq!(toml::to_string(&state).unwrap(), before);
    }

    #[test]
    fn adds_to_a_day_already_sent() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        check(
            &mut state,
            time(23, "20:00:00"),
            None,
            &[game(10, 0, old), game(20, 5, old)],
        );
        let evening = game(10, 30, time(23, "21:00:00"));
        check(
            &mut state,
            time(23, "21:05:00"),
            None,
            &[evening.clone(), game(20, 5, old)],
        );
        state.unsent.clear();

        let night = game(20, 125, time(24, "01:00:00"));
        check(&mut state, time(24, "01:05:00"), None, &[evening, night]);
        assert_eq!(games(&state, 23), [(10, 30), (20, 60)]);
        assert_eq!(games(&state, 24), [(20, 60)]);
        assert_eq!(state.unsent, [date(23), date(24)].into());
    }

    #[test]
    fn finds_the_day_of_a_suspended_game() {
        let mut state = State::default();
        let known = [game(10, 600, time(1, "12:00:00"))];
        check(&mut state, time(23, "21:30:00"), None, &known);
        for at in ["21:45:00", "22:00:00", "22:15:00", "22:30:00"] {
            check(&mut state, time(23, at), Some(10), &known);
        }
        check(&mut state, time(24, "07:10:00"), Some(10), &known);
        assert!(state.days.is_empty());

        let playtimes = [game(10, 660, time(24, "07:13:00"))];
        check(&mut state, time(24, "07:25:00"), None, &playtimes);
        assert_eq!(games(&state, 23), [(10, 57)]);
        assert_eq!(games(&state, 24), [(10, 3)]);
        assert!(state.seen.is_empty());
    }

    #[test]
    fn counts_a_game_still_open() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        check(
            &mut state,
            time(23, "23:30:00"),
            Some(10),
            &[game(10, 600, old)],
        );
        check(
            &mut state,
            time(23, "23:50:00"),
            Some(10),
            &[game(10, 620, old)],
        );
        assert_eq!(games(&state, 23), [(10, 20)]);

        // Only what comes after that counts now.
        let closed = time(24, "00:05:00");
        check(
            &mut state,
            time(24, "00:06:00"),
            None,
            &[game(10, 635, closed)],
        );
        assert_eq!(games(&state, 23), [(10, 30)]);
        assert_eq!(games(&state, 24), [(10, 5)]);
    }

    #[test]
    fn tells_new_games_from_old_ones() {
        let mut state = State::default();
        check(&mut state, time(23, "12:00:00"), None, &[]);
        let playtimes = [
            game(10, 45, time(23, "13:00:00")),
            // Last played before the first check.
            game(20, 45, time(22, "13:00:00")),
            // Played for longer than there was since then.
            game(30, 5000, time(23, "13:00:00")),
            // Still open, so it was never closed.
            game(40, 65, DateTime::UNIX_EPOCH),
        ];
        check(&mut state, time(23, "13:05:00"), Some(40), &playtimes);
        assert_eq!(games(&state, 23), [(10, 45), (40, 65)]);

        // From then on, they're all known.
        let playtimes = [game(30, 5010, time(23, "14:00:00"))];
        check(&mut state, time(23, "14:05:00"), None, &playtimes);
        assert_eq!(games(&state, 23), [(10, 45), (30, 10), (40, 65)]);
    }

    #[test]
    fn takes_a_smaller_total_as_the_new_one() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        for (minutes, at) in [(600, "12:00:00"), (500, "12:15:00")] {
            check(&mut state, time(23, at), None, &[game(10, minutes, old)]);
        }
        assert!(state.days.is_empty());
        let playtimes = [game(10, 510, time(23, "12:29:00"))];
        check(&mut state, time(23, "12:30:00"), None, &playtimes);
        assert_eq!(games(&state, 23), [(10, 10)]);
    }

    #[test]
    fn keeps_the_last_days() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        check(
            &mut state,
            time(1, "12:00:00"),
            None,
            &[game(10, 0, old), game(20, 0, old)],
        );
        let mut playtimes = [game(10, 10, time(2, "12:00:00")), game(20, 0, old)];
        check(&mut state, time(2, "12:05:00"), None, &playtimes);

        // It isn't in Loom yet, so it stays.
        check(&mut state, time(30, "12:00:00"), None, &playtimes);
        assert_eq!(games(&state, 2), [(10, 10)]);
        state.unsent.clear();
        check(&mut state, time(30, "12:15:00"), None, &playtimes);
        assert!(state.days.is_empty());

        // Too late for that day.
        playtimes[1] = game(20, 10, time(3, "12:00:00"));
        check(&mut state, time(30, "12:30:00"), None, &playtimes);
        assert!(state.days.is_empty() && state.unsent.is_empty());
        assert_eq!(state.games[&20].minutes, 10);
    }

    #[test]
    fn reads_what_it_writes() {
        let mut state = State::default();
        let old = time(1, "12:00:00");
        check(
            &mut state,
            time(23, "20:00:00"),
            Some(20),
            &[game(10, 600, old)],
        );
        let playtimes = [game(10, 621, time(23, "20:50:00"))];
        check(&mut state, time(23, "21:00:00"), Some(20), &playtimes);
        assert!(!state.seen.is_empty() && !state.days.is_empty());
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            toml::from_str::<State>("other = 1").unwrap(),
            State::default()
        );
    }
}
