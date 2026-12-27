//! An account's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it.

use std::{collections::BTreeSet, fs, io, num::NonZeroU32};

pub use loom_client::spinner::config::{LoomConfig, parse_name, path};
use loom_client::{spinner::config::write_private, timezone::Timezone};
use serde::{Deserialize, Serialize};

/// Errors from the configuration file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct Config {
    /// The thread the days go into.
    pub thread: String,

    /// How many minutes to wait between checks.
    #[serde(default = "default_interval")]
    pub interval: NonZeroU32,

    /// Where days start and end.
    #[serde(default)]
    pub timezone: Timezone,

    /// The games to leave out, by the number in their address in the store,
    /// since names can change.
    #[serde(default)]
    pub ignore: BTreeSet<u32>,
    pub loom: LoomConfig,
    pub steam: SteamConfig,
}

/// Steam only tells how long each game was played in total, so checking often
/// is what tells when that was.
pub fn default_interval() -> NonZeroU32 {
    NonZeroU32::new(15).expect("it isn't zero")
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct SteamConfig {
    /// The user's API key.
    pub key: String,

    /// The number of the user's profile. The key doesn't tell it.
    pub id: u64,
}

impl Config {
    /// Loads the configuration of `name`, or returns `None` if it doesn't
    /// exist.
    pub fn load(name: &str) -> Result<Option<Self>, Error> {
        match fs::read_to_string(path(name)) {
            Ok(text) => Ok(Some(toml::from_str(&text)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Saves it as the configuration of `name`, readable only by the user,
    /// since it holds Loom's token and Steam's key.
    pub fn save(&self, name: &str) -> Result<(), Error> {
        Ok(write_private(&path(name), &toml::to_string(self)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let config = Config {
            thread: "Games \"quoted\"".to_owned(),
            interval: NonZeroU32::new(30).unwrap(),
            timezone: "Europe/Berlin".parse().unwrap(),
            ignore: [20, 10].into(),
            loom: LoomConfig {
                url: "http://127.0.0.1:8081".to_owned(),
                token: "loom_sp_1".to_owned(),
            },
            steam: SteamConfig {
                key: "0123ABCD".to_owned(),
                id: 76_561_197_960_265_729,
            },
        };
        let text = toml::to_string(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn fills_in_what_is_missing() {
        let config: Config = toml::from_str(
            r#"
            thread = "Games"
            [loom]
            url = "http://127.0.0.1:8081"
            token = "loom_sp_1"
            [steam]
            key = "0123ABCD"
            id = 76561197960265729
            "#,
        )
        .unwrap();
        assert_eq!(config.interval, default_interval());
        assert_eq!(config.timezone, Timezone::Loom);
        assert!(config.ignore.is_empty());
    }
}
