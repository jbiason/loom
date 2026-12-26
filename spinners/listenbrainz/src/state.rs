//! How far a user's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.json`.

use std::{fs, io};

use chrono::NaiveDate;
use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

/// What was imported. The default is nothing: a lost file only means
/// importing the whole history again, which replaces the entries instead of
/// adding them twice.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// The first day to bring; the ones before it never are. `None` for the
    /// whole history.
    pub start: Option<NaiveDate>,
}

impl State {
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
        let state = State {
            start: NaiveDate::from_ymd_opt(2026, 12, 1),
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(text, r#"{"start":"2026-12-01"}"#);
        assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            serde_json::from_str::<State>(r#"{"other": 1}"#).unwrap(),
            State::default()
        );
    }
}
