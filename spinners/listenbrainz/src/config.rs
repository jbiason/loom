//! A user's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it.

use std::{fs, io, num::NonZeroU32};

use loom_client::spinner::config::write_private;
pub use loom_client::spinner::config::{LoomConfig, parse_name, path};
use serde::{Deserialize, Serialize};
use spinner_listenbrainz::{
    listenbrainz::{DEFAULT_API, DEFAULT_SITE},
    timezone::Timezone,
};

/// Errors from the configuration file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("both `plays` and `loved` are off, so there's nothing to bring")]
    Nothing,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct Config {
    /// The thread the songs go into.
    pub thread: String,

    /// Whether to bring the songs played.
    #[serde(default = "on")]
    pub plays: bool,

    /// Whether to bring the songs loved.
    #[serde(default = "on")]
    pub loved: bool,

    /// Where days start and end.
    #[serde(default)]
    pub timezone: Timezone,

    /// How many minutes to wait between checks for a new day to bring.
    /// Sleeping until the day is ready instead would end late if the computer
    /// is suspended in the meantime.
    #[serde(default = "default_interval")]
    pub interval: NonZeroU32,
    pub loom: LoomConfig,
    pub listenbrainz: ListenBrainzConfig,
}

/// For what's on unless the configuration says otherwise.
fn on() -> bool {
    true
}

/// An hour.
pub fn default_interval() -> NonZeroU32 {
    NonZeroU32::new(60).expect("it isn't zero")
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct ListenBrainzConfig {
    /// The user's token, from ListenBrainz's settings page.
    pub token: String,

    /// The API's address.
    #[serde(default = "default_api")]
    pub api: String,

    /// The site's address, for links.
    #[serde(default = "default_site")]
    pub site: String,
}

/// The address of ListenBrainz's own API.
fn default_api() -> String {
    DEFAULT_API.to_owned()
}

/// The address of ListenBrainz's own site.
fn default_site() -> String {
    DEFAULT_SITE.to_owned()
}

impl Config {
    /// Loads the configuration of `name`, or returns `None` if it doesn't
    /// exist.
    pub fn load(name: &str) -> Result<Option<Self>, Error> {
        match fs::read_to_string(path(name)) {
            Ok(text) => Self::read(&text).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Reads the text of a configuration file. It has to bring something.
    fn read(text: &str) -> Result<Self, Error> {
        let config: Self = toml::from_str(text)?;
        if !config.plays && !config.loved {
            return Err(Error::Nothing);
        }
        Ok(config)
    }

    /// Saves it as the configuration of `name`, readable only by the user,
    /// since it holds both tokens.
    pub fn save(&self, name: &str) -> Result<(), Error> {
        Ok(write_private(&path(name), &toml::to_string(self)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAST: &str = r#"
        thread = "Music"
        [loom]
        url = "http://127.0.0.1:8081"
        token = "loom_sp_1"
        [listenbrainz]
        token = "1-2"
    "#;

    #[test]
    fn reads_what_it_writes() {
        let config = Config {
            thread: "Music \"quoted\"".to_owned(),
            plays: false,
            loved: true,
            timezone: "Europe/Berlin".parse().unwrap(),
            interval: NonZeroU32::new(30).unwrap(),
            loom: LoomConfig {
                url: "http://127.0.0.1:8081".to_owned(),
                token: "loom_sp_1".to_owned(),
            },
            listenbrainz: ListenBrainzConfig {
                token: "1-2".to_owned(),
                api: "http://localhost:8100".to_owned(),
                site: "http://localhost:8100".to_owned(),
            },
        };
        let text = toml::to_string(&config).unwrap();
        assert_eq!(Config::read(&text).unwrap(), config);
    }

    #[test]
    fn fills_in_what_is_missing() {
        let config = Config::read(LEAST).unwrap();
        assert!(config.plays && config.loved);
        assert_eq!(config.timezone, Timezone::Loom);
        assert_eq!(config.interval, default_interval());
        assert_eq!(config.listenbrainz.api, DEFAULT_API);
        assert_eq!(config.listenbrainz.site, DEFAULT_SITE);
    }

    #[test]
    fn refuses_what_makes_no_sense() {
        let nothing = format!("plays = false\nloved = false\n{LEAST}");
        assert!(matches!(Config::read(&nothing), Err(Error::Nothing)));
        let unknown = format!("timezone = \"Sao Paulo\"\n{LEAST}");
        let error = Config::read(&unknown).unwrap_err().to_string();
        assert!(error.contains("unknown timezone \"Sao Paulo\""), "{error}");
    }
}
