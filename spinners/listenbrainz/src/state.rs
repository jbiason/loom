//! How far a user's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.json`.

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
    /// The first day handled; the ones before it aren't brought.
    pub start: Option<NaiveDate>,
    /// The last day whose plays were handled: sent, refused by Loom, or
    /// without any.
    pub last: Option<NaiveDate>,
    /// The days Loom refused, to try again.
    pub refused: BTreeSet<NaiveDate>,
    /// How many plays each of the last days had when it was handled.
    pub plays: BTreeMap<NaiveDate, usize>,
}

impl State {
    /// The first day not handled yet; `None` if none was.
    pub fn next(&self) -> Option<NaiveDate> {
        self.last?.succ_opt()
    }

    /// Notes (without saving it) that `day` was handled, with this many
    /// plays.
    pub fn handled(&mut self, day: NaiveDate, plays: usize) {
        self.start.get_or_insert(day);
        self.last = Some(day);
        self.plays.insert(day, plays);
        while self.plays.len() > COUNTED_DAYS {
            self.plays.pop_first();
        }
    }

    /// Loads the state of `name`, or the default if it has none.
    pub fn load(name: &str) -> io::Result<Self> {
        match fs::read(path(name)) {
            Ok(text) => Ok(serde_json::from_slice(&text)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Saves it as the state of `name`.
    pub fn save(&self, name: &str) -> io::Result<()> {
        write_private(&path(name), &serde_json::to_string_pretty(self)?)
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
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            serde_json::from_str::<State>(r#"{"other": 1}"#).unwrap(),
            State::default()
        );
    }

    #[test]
    fn goes_on_from_the_last_day() {
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let mut state = State::default();
        assert_eq!(state.next(), None);
        for handled in 1..=20 {
            state.handled(day(handled), 0);
        }
        assert_eq!(state.next(), Some(day(21)));
        assert_eq!(state.start, Some(day(1)));
        assert_eq!(state.plays.len(), COUNTED_DAYS);
        assert_eq!(state.plays.first_key_value(), Some((&day(7), &0)));
    }
}
