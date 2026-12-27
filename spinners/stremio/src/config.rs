//! An account's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it.

use std::{fs, io, num::NonZeroU32};

use loom_client::spinner::config::write_private;
pub use loom_client::spinner::config::{LoomConfig, parse_name, path};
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
    /// The thread the movies and episodes go into.
    pub thread: String,

    /// How many minutes to wait between checks.
    #[serde(default = "default_interval")]
    pub interval: NonZeroU32,

    /// Whether to bring what's marked as watched by hand too, not only what's
    /// played.
    #[serde(default)]
    pub marked: bool,
    pub loom: LoomConfig,
    pub stremio: StremioConfig,
}

/// Stremio only keeps when a title was last watched, so checking often is
/// what gives each episode its own time.
pub fn default_interval() -> NonZeroU32 {
    NonZeroU32::new(15).expect("it isn't zero")
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct StremioConfig {
    /// From logging in with a link. It opens the whole account.
    pub key: String,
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
    /// since it holds Loom's token and Stremio's key.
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
            thread: "Watched \"quoted\"".to_owned(),
            interval: NonZeroU32::new(30).unwrap(),
            marked: true,
            loom: LoomConfig {
                url: "http://127.0.0.1:8081".to_owned(),
                token: "loom_sp_1".to_owned(),
            },
            stremio: StremioConfig {
                key: "a+b/c=".to_owned(),
            },
        };
        let text = toml::to_string(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn fills_in_what_is_missing() {
        let config: Config = toml::from_str(
            r#"
            thread = "Watched"
            [loom]
            url = "http://127.0.0.1:8081"
            token = "loom_sp_1"
            [stremio]
            key = "abc"
            "#,
        )
        .unwrap();
        assert_eq!(config.interval, default_interval());
        assert!(!config.marked);
    }
}
