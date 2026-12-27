//! How far an account's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.

use std::{collections::BTreeMap, fs, io};

use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

/// What was imported. The default is nothing: a lost file only means
/// importing the whole account again, which replaces the entries instead of
/// adding them twice.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// The id of the last post handled; the ones after it are new. `None`
    /// to start from the account's first.
    pub last: Option<String>,

    /// The ids of posts up to `last` that still have to be sent.
    pub pending: Vec<String>,

    /// When each of the newest posts was last edited, by id, as of when it
    /// was handled: if the server has another date, it was edited since. Empty
    /// if it never was, since TOML has no null. Only posts handled are here,
    /// so that editing one from before the start doesn't bring it.
    pub edits: BTreeMap<String, String>,
}

impl State {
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
        let state = State {
            last: Some("12".to_owned()),
            pending: vec!["12".to_owned()],
            edits: BTreeMap::from([
                ("11".to_owned(), String::new()),
                ("12".to_owned(), "2026-12-26T10:00:00Z".to_owned()),
            ]),
        };
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            toml::from_str::<State>("other = 1").unwrap(),
            State::default()
        );
    }
}
