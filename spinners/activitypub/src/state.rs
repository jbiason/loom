//! How far an account's import got, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.json`, and the lock that lets
//! only one process at a time run for a name.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::PathBuf,
};

use etcetera::base_strategy::{BaseStrategy, Xdg};
use serde::{Deserialize, Serialize};

use crate::config::write_private;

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
    /// was handled: if the server has another date, it was edited since. Only
    /// posts handled are here, so that editing one from before the start
    /// doesn't bring it.
    pub edits: BTreeMap<String, Option<String>>,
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

/// Where the state of `name` is.
pub fn path(name: &str) -> PathBuf {
    directory(name).join("state.json")
}

/// What `lock` answers.
pub enum Lock {
    /// Locked, for as long as the file is open.
    Held(File),
    /// Another process has it.
    Taken,
}

/// Locks `name`. The system lets go of the lock when the process ends,
/// however it ends, so a crash never leaves it locked.
pub fn lock(name: &str) -> io::Result<Lock> {
    let directory = directory(name);
    fs::create_dir_all(&directory)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock::Held(file)),
        Err(TryLockError::WouldBlock) => Ok(Lock::Taken),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// The directory of the state of `name`.
///
/// # Panics
///
/// If the home directory can't be found.
fn directory(name: &str) -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .state_dir()
        .expect("XDG always has a state directory")
        .join("loom/spinners")
        .join(name)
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
                ("11".to_owned(), None),
                ("12".to_owned(), Some("2026-12-26T10:00:00Z".to_owned())),
            ]),
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
        // What a later version adds or an older one lacks isn't an error.
        assert_eq!(
            serde_json::from_str::<State>(r#"{"other": 1}"#).unwrap(),
            State::default()
        );
    }
}
