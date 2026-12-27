//! How far a user's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
};

use chrono::NaiveDate;
use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

/// How many of the last days handled have their plays counted, to notice the
/// ones that arrive late.
const COUNTED_DAYS: usize = 14;

/// What was imported. The default is nothing: a lost file only means starting
/// from yesterday again, as in the first run.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// The first day to bring: the last one that was ready in the first run,
    /// or an earlier one the user asked for.
    pub start: Option<NaiveDate>,

    /// The last day whose plays were handled: sent, refused by Loom, or
    /// without any.
    pub last: Option<NaiveDate>,

    /// The days whose plays Loom refused, to try again.
    pub refused: BTreeSet<NaiveDate>,

    /// How many plays each of the last days had when it was handled.
    pub plays: BTreeMap<NaiveDate, usize>,

    /// How many loved songs were sent for each day that has any.
    pub loved: BTreeMap<NaiveDate, usize>,
}

impl State {
    /// Notes (without saving it) that the plays of `day` were handled, and
    /// how many it had. It may have been handled before.
    pub fn handled(&mut self, day: NaiveDate, plays: usize) {
        self.last = self.last.max(Some(day));
        self.plays.insert(day, plays);
        while self.plays.len() > COUNTED_DAYS {
            self.plays.pop_first();
        }
    }

    /// Whether anything was sent for `day` or later, or could have been.
    pub fn reached(&self, day: NaiveDate) -> bool {
        self.last >= Some(day) || self.loved.range(day..).next().is_some()
    }

    /// Forgets (without saving it) what was done from `day` on, so that it's
    /// the next one.
    pub fn go_to(&mut self, day: NaiveDate) {
        self.start = Some(self.start.map_or(day, |start| start.min(day)));
        self.last = day.pred_opt();
        self.refused.split_off(&day);
        self.plays.split_off(&day);
        self.loved.split_off(&day);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut state = State {
            refused: [day].into(),
            ..State::default()
        };
        state.handled(day, 3);
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            toml::from_str::<State>("other = 1").unwrap(),
            State::default()
        );
    }

    #[test]
    fn counts_the_last_days() {
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let mut state = State::default();
        for handled in 1..=20 {
            state.handled(day(handled), 0);
        }
        assert_eq!(state.last, Some(day(20)));
        assert_eq!(state.plays.len(), COUNTED_DAYS);
        assert_eq!(state.plays.first_key_value(), Some((&day(7), &0)));
    }

    #[test]
    fn handles_a_day_again() {
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let mut state = State::default();
        for handled in 5..=20 {
            state.handled(day(handled), 1);
        }
        state.handled(day(10), 2);
        // Too old to be counted.
        state.handled(day(5), 2);
        assert_eq!(state.last, Some(day(20)));
        assert_eq!(state.plays[&day(10)], 2);
        assert_eq!(state.plays.first_key_value(), Some((&day(7), &1)));
    }

    #[test]
    fn goes_to_another_day() {
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let mut state = State {
            start: Some(day(5)),
            refused: [day(6), day(8)].into(),
            loved: [(day(5), 1), (day(9), 1)].into(),
            ..State::default()
        };
        for handled in 5..=8 {
            state.handled(day(handled), 1);
        }
        assert!(state.reached(day(9)));
        assert!(!state.reached(day(10)));

        state.go_to(day(7));
        assert_eq!(state.start, Some(day(5)));
        assert_eq!(state.last, Some(day(6)));
        assert_eq!(state.refused, [day(6)].into());
        assert_eq!(state.plays, [(day(5), 1), (day(6), 1)].into());
        assert_eq!(state.loved, [(day(5), 1)].into());

        state.go_to(day(1));
        assert_eq!(state.start, Some(day(1)));
        assert!(state.plays.is_empty());
    }
}
