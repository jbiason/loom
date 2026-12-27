//! What an account had watched at the last check, in
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`.
//!
//! Stremio only tells how things are now, so this is what tells what's new.

use std::{collections::BTreeMap, fs, io};

use chrono::{DateTime, Utc};
use loom_client::spinner::config::write_private;
pub use loom_client::spinner::state::{Lock, lock, path};
use serde::{Deserialize, Serialize};

use crate::{
    compare,
    stremio::{Kind, Playback, Title},
};

/// The default is nothing: a lost file only means starting from now, as in the
/// first run.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// When the first check was. What was watched before is only brought with
    /// `past`.
    pub start: Option<DateTime<Utc>>,

    /// Whether to bring what was watched before the first check too, as chosen
    /// in the first run.
    pub past: bool,

    /// What was found but isn't in Loom yet, from the oldest.
    pub pending: Vec<Watch>,

    /// Every title Stremio has, by its id.
    pub titles: BTreeMap<String, Seen>,
}

/// A movie or an episode that was watched.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Watch {
    pub kind: Kind,

    /// The id of the movie or the series.
    pub title: String,

    /// The name Stremio has for it.
    pub name: String,

    /// The id of the movie, again, or of the episode.
    pub video: String,

    /// When its title was last watched, as of the check that found it.
    pub at: DateTime<Utc>,

    /// Which time this was, as far as it's known: 2 for the second.
    #[serde(default = "once")]
    pub times: u32,
}

/// The `times` of what wasn't watched before.
fn once() -> u32 {
    1
}

/// A title, as it was at the last check.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Seen {
    /// When it had changed, as in `Stremio::changes`.
    pub changed: i64,

    /// For a movie that was watched, how much of it has to be played, ever, to
    /// count as watched again (see `compare::again_at`).
    pub again_at: Option<u64>,
    pub playback: Playback,

    /// How many times the movie, or each episode, was watched, by its id. Only
    /// has the ones found to be watched again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub times: BTreeMap<String, u32>,
}

impl State {
    /// The ids of the titles that aren't as they were at the last check.
    pub fn changed<'a>(&self, changes: &'a BTreeMap<String, i64>) -> Vec<&'a str> {
        changes
            .iter()
            .filter(|(id, changed)| {
                self.titles
                    .get(*id)
                    .is_none_or(|seen| seen.changed != **changed)
            })
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// Notes (without saving it) how `title` is now, and what was watched of
    /// it since the last check.
    pub fn note(&mut self, title: Title, changed: i64, found: Vec<Watch>) {
        let before = self.titles.get(&title.id).and_then(|seen| seen.again_at);
        let again_at = match title.kind {
            Kind::Movie if found.is_empty() => before.or_else(|| compare::again_at(&title.state)),
            Kind::Movie => compare::again_at(&title.state),
            Kind::Series | Kind::Other => None,
        };
        let mut times = self
            .titles
            .remove(&title.id)
            .map(|seen| seen.times)
            .unwrap_or_default();
        for watch in &found {
            if watch.times > 1 {
                times.insert(watch.video.clone(), watch.times);
            } else {
                times.remove(&watch.video);
            }
        }
        self.titles.insert(
            title.id,
            Seen {
                changed,
                again_at,
                playback: title.state,
                times,
            },
        );
        self.pending.extend(found);
        self.pending.sort_by_key(|watch| watch.at);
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

    /// A movie watched once, for this long in all.
    fn title(overall_time_watched: u64) -> Title {
        Title {
            id: "tt1160419".to_owned(),
            name: "Dune".to_owned(),
            kind: Kind::Movie,
            state: Playback {
                last_watched: Some("2026-12-27T21:40:00Z".parse().unwrap()),
                flagged_watched: 1,
                overall_time_watched,
                duration: 100,
                ..Playback::default()
            },
        }
    }

    /// The time that movie was watched.
    fn watch() -> Watch {
        Watch {
            kind: Kind::Movie,
            title: "tt1160419".to_owned(),
            name: "Dune".to_owned(),
            video: "tt1160419".to_owned(),
            at: "2026-12-27T21:40:00Z".parse().unwrap(),
            times: 1,
        }
    }

    #[test]
    fn reads_what_it_writes() {
        let mut state = State {
            start: Some("2026-12-27T12:00:00Z".parse().unwrap()),
            ..State::default()
        };
        let again = Watch {
            times: 2,
            ..watch()
        };
        state.note(title(100), 5, vec![again]);
        let text = toml::to_string(&state).unwrap();
        assert_eq!(toml::from_str::<State>(&text).unwrap(), state);
    }

    #[test]
    fn keeps_how_many_times() {
        let mut state = State::default();
        let mut times = |found| {
            state.note(title(100), 5, found);
            state.titles["tt1160419"].times.get("tt1160419").copied()
        };
        assert_eq!(times(vec![watch()]), None);
        let again = Watch {
            times: 2,
            ..watch()
        };
        assert_eq!(times(vec![again]), Some(2));
        assert_eq!(times(Vec::new()), Some(2));
        // Unmarked by hand in Stremio, and then watched.
        assert_eq!(times(vec![watch()]), None);
    }

    #[test]
    fn tells_what_changed() {
        let mut state = State::default();
        state.note(title(100), 5, Vec::new());
        let changes =
            |changed| BTreeMap::from([("tt1160419".to_owned(), changed), ("tt0".to_owned(), 1)]);
        assert_eq!(state.changed(&changes(5)), ["tt0"]);
        assert_eq!(state.changed(&changes(6)), ["tt0", "tt1160419"]);
    }

    #[test]
    fn moves_the_next_time_only_when_watched() {
        let mut state = State::default();
        let mut again_at = |overall, found| {
            state.note(title(overall), 5, found);
            state.titles["tt1160419"].again_at
        };
        assert_eq!(again_at(100, Vec::new()), Some(170));
        assert_eq!(again_at(150, Vec::new()), Some(170));
        assert_eq!(again_at(180, vec![watch()]), Some(250));
    }
}
