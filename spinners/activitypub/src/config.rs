//! An account's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it, and `--login` replaces its token.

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
    /// The thread the posts go into.
    pub thread: String,

    /// Whether to bring the replies to other people too.
    #[serde(default)]
    pub replies: bool,

    /// Whether to bring the descriptions of images and other files (alt text)
    /// too.
    #[serde(default)]
    pub descriptions: bool,

    /// How many minutes to wait between checks for new posts.
    #[serde(default = "default_interval")]
    pub interval: NonZeroU32,
    pub loom: LoomConfig,
    pub server: ServerConfig,
}

/// 15 minutes.
pub fn default_interval() -> NonZeroU32 {
    NonZeroU32::new(15).expect("it isn't zero")
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct ServerConfig {
    /// The server's address, such as `https://mastodon.social`.
    pub url: String,
    pub token: String,

    /// The account's id there, which never changes, unlike the username.
    pub account_id: String,

    /// Only to tell the user which account it is.
    pub username: String,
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
    /// since it holds both tokens.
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
            thread: "Toots \"quoted\"".to_owned(),
            replies: true,
            descriptions: true,
            interval: default_interval(),
            loom: LoomConfig {
                url: "http://127.0.0.1:8081".to_owned(),
                token: "loom_sp_1".to_owned(),
            },
            server: ServerConfig {
                url: "https://mastodon.example".to_owned(),
                token: "abc".to_owned(),
                account_id: "42".to_owned(),
                username: "me".to_owned(),
            },
        };
        let text = toml::to_string(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }
}
