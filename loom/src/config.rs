//! Loom's configuration file, `$XDG_CONFIG_HOME/loom/loom.toml`.
//!
//! Loom creates the file on the first run, with the account, and only reads it
//! afterwards.

use std::{io, path::PathBuf};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use tokio::fs::{self, OpenOptions};

use crate::{config_dir, upload};

/// Errors from the configuration file.
///
/// The messages include the underlying error, since they are only shown in
/// the terminal, to the person running Loom.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read the configuration file: {0}")]
    Read(#[source] io::Error),
    #[error("the configuration file is invalid: {0}")]
    Parse(#[source] toml::de::Error),
    #[error("failed to convert the configuration to TOML: {0}")]
    Serialize(#[source] toml::ser::Error),
    #[error("failed to write the configuration file: {0}")]
    Write(#[source] io::Error),
    #[error("failed to hash the password: {0}")]
    Hash(#[source] argon2::password_hash::Error),
    #[error("the password hash in the configuration file is invalid: {0}")]
    InvalidHash(#[source] argon2::password_hash::phc::Error),
    #[error("unknown timezone in the configuration file: {0:?}")]
    InvalidTimezone(String),
    #[error("invalid month format in the configuration file: {0:?}")]
    InvalidMonthFormat(String),
    #[error("invalid time format in the configuration file: {0:?}")]
    InvalidTimeFormat(String),
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Config {
    pub account: AccountConfig,

    /// Optional; files without a `[display]` section use its defaults.
    #[serde(default)]
    pub display: DisplayConfig,

    /// Optional, like `display`.
    #[serde(default)]
    pub beads: BeadsConfig,
}

/// The only account, used to log in to the web UI and the API.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AccountConfig {
    pub username: String,

    /// The password hashed with Argon2id, in the `$argon2id$...` format,
    /// which includes the salt and the parameters.
    pub password_hash: String,
}

/// How Loom shows things in the web UI.
///
/// Missing fields (e.g. removed by hand) take their value from `Default`.
#[derive(Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct DisplayConfig {
    /// The timezone dates are shown in, as an IANA name like
    /// `"America/Sao_Paulo"`. Asked on the first run; the default is the
    /// system's timezone.
    pub timezone: String,

    /// How months are written in the timeline's headers, in chrono's
    /// `strftime` codes, e.g. `"%Y-%m"`. Not asked on the first run, which
    /// writes the default, `DEFAULT_MONTH_FORMAT`.
    pub month_format: String,

    /// How times are written, in the same codes, e.g. `"%-I:%M %p"` for
    /// "10:30 PM". Not asked on the first run, which writes the default,
    /// `DEFAULT_TIME_FORMAT`.
    pub time_format: String,

    /// The colors of the web UI. Not asked on the first run, which writes the
    /// default, `Theme::System`.
    pub theme: Theme,
}

impl Default for DisplayConfig {
    /// The system's timezone, `DEFAULT_MONTH_FORMAT`, `DEFAULT_TIME_FORMAT`
    /// and the default theme.
    fn default() -> Self {
        Self {
            timezone: system_timezone().name().to_owned(),
            month_format: DEFAULT_MONTH_FORMAT.to_owned(),
            time_format: DEFAULT_TIME_FORMAT.to_owned(),
            theme: Theme::default(),
        }
    }
}

/// The colors of the web UI, written in lowercase in the file, e.g.
/// `"dark"`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Light or dark, whichever the browser asks for (usually the system's).
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    /// Its name, as written in the file.
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// What Loom takes as beads (attached files).
///
/// Missing fields take their value from `Default`.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct BeadsConfig {
    /// The largest one, in megabytes, unless the command line or the
    /// environment gives another (see `Cli`). Not asked on the first run,
    /// which writes the default.
    pub limit: upload::Limit,
}

/// The month format when none is set: e.g. "December 2026".
pub const DEFAULT_MONTH_FORMAT: &str = "%B %Y";

/// The time format when none is set: e.g. "22:30".
pub const DEFAULT_TIME_FORMAT: &str = "%H:%M";

impl AccountConfig {
    /// An account with the password hashed with a random salt.
    pub fn new(username: &str, password: &str) -> Result<Self, Error> {
        let password_hash = Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(Error::Hash)?
            .to_string();
        Ok(Self {
            username: username.to_owned(),
            password_hash,
        })
    }

    /// Whether `password` matches the stored hash.
    pub fn verify(&self, password: &str) -> Result<bool, Error> {
        let hash = PasswordHash::new(&self.password_hash).map_err(Error::InvalidHash)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok())
    }
}

impl Config {
    /// Loads the configuration file, or returns `None` if it doesn't exist.
    pub async fn load() -> Result<Option<Self>, Error> {
        match fs::read_to_string(path()).await {
            Ok(text) => toml::from_str(&text).map(Some).map_err(Error::Parse),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::Read(error)),
        }
    }

    /// Creates the configuration file, readable only by the user.
    ///
    /// Fails if the file already exists, so it never overwrites it.
    pub async fn save(&self) -> Result<(), Error> {
        let text = toml::to_string(self).map_err(Error::Serialize)?;
        fs::create_dir_all(config_dir())
            .await
            .map_err(Error::Write)?;

        // Created empty first, with its final permissions, so the password
        // hash is never in a file other users can read.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path())
            .await
            .map_err(Error::Write)?;
        fs::write(path(), text).await.map_err(Error::Write)
    }
}

/// The system's timezone, or UTC when it can't be found (e.g. in containers
/// without `/etc/localtime`).
pub fn system_timezone() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
        .unwrap_or(Tz::UTC)
}

/// Path of the configuration file.
pub fn path() -> PathBuf {
    config_dir().join("loom.toml")
}

#[cfg(test)]
mod tests {
    use super::{Config, Theme};

    #[test]
    fn the_limit_for_beads_is_optional() {
        let limit = |section: &str| {
            let account = "[account]\nusername = 'me'\npassword_hash = 'x'\n";
            toml::from_str::<Config>(&format!("{account}{section}"))
                .map(|config| config.beads.limit.megabytes())
        };
        assert_eq!(limit("").unwrap(), 30);
        assert_eq!(limit("[beads]").unwrap(), 30);
        assert_eq!(limit("[beads]\nlimit = 50").unwrap(), 50);
        assert!(limit("[beads]\nlimit = 0").is_err());
    }

    #[test]
    fn the_theme_is_optional() {
        let theme = |section: &str| {
            let account = "[account]\nusername = 'me'\npassword_hash = 'x'\n";
            toml::from_str::<Config>(&format!("{account}{section}"))
                .map(|config| config.display.theme)
        };
        assert_eq!(theme("").unwrap(), Theme::System);
        assert_eq!(theme("[display]").unwrap(), Theme::System);
        assert_eq!(theme("[display]\ntheme = 'system'").unwrap(), Theme::System);
        assert_eq!(theme("[display]\ntheme = 'light'").unwrap(), Theme::Light);
        assert_eq!(theme("[display]\ntheme = 'dark'").unwrap(), Theme::Dark);
        assert!(theme("[display]\ntheme = 'drak'").is_err());
    }
}
