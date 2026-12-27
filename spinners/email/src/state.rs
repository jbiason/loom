//! How far an account's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
};

use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

/// What was imported.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// How far the inbox was read for emails with keywords.
    pub inbox: Option<Position>,
    /// How far each filter's folder was read, by its name. One for the inbox
    /// has its own, since it's added at another time than the keywords.
    pub folders: BTreeMap<String, Position>,
    /// The ids of the emails sent to Loom. An email is sent only once: it never
    /// changes, so sending it again could only undo what the user did in Loom.
    pub sent: BTreeSet<String>,
}

/// How far a folder was read.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Position {
    /// Changes if the server numbers the folder's emails again
    /// (`UIDVALIDITY`), and then `last` means nothing.
    pub validity: u32,
    /// The number (UID) of the last email read; new ones have higher ones.
    pub last: u32,
    /// The numbers of the emails that Loom refused, to try again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub refused: BTreeSet<u32>,
}

impl Position {
    pub fn new(validity: u32, last: u32) -> Self {
        Self {
            validity,
            last,
            refused: BTreeSet::new(),
        }
    }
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
        let position = Position::new(7, 11);
        let state = State {
            inbox: Some(Position {
                refused: [9, 10].into(),
                ..position.clone()
            }),
            folders: [("INBOX", position.clone()), ("Loom/São Paulo", position)]
                .map(|(name, position)| (name.to_owned(), position))
                .into(),
            sent: ["a/b@example.com".to_owned()].into(),
        };
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
        assert_eq!(toml::from_str::<State>("").unwrap(), State::default());
    }
}
