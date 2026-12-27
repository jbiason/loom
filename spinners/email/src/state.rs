//! How far an account's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.

use std::{collections::BTreeMap, io};

use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

/// What was imported.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// How far each folder was read, by its name.
    pub folders: BTreeMap<String, Position>,
}

/// How far a folder was read.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Position {
    /// Changes if the server numbers the folder's emails again
    /// (`UIDVALIDITY`), and then `last` means nothing.
    pub validity: u32,
    /// The number (UID) of the last email read; new ones have higher ones.
    pub last: u32,
}

impl State {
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
        let position = Position {
            validity: 7,
            last: 11,
        };
        let state = State {
            folders: [("INBOX", position), ("Loom/São Paulo", position)]
                .map(|(name, position)| (name.to_owned(), position))
                .into(),
        };
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
    }
}
