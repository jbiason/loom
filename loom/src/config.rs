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

use crate::config_dir;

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
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Config {
    pub account: AccountConfig,
    /// Optional; files without a `[display]` section use its defaults.
    #[serde(default)]
    pub display: DisplayConfig,
}

/// The only account, used to log in to the web UI.
#[derive(Debug, Deserialize, Serialize)]
pub struct AccountConfig {
    pub username: String,
    /// The password hashed with Argon2id, in the `$argon2id$...` format,
    /// which includes the salt and the parameters.
    pub password_hash: String,
}

/// How Loom shows things in the web UI.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct DisplayConfig {
    /// The timezone dates are shown in, as an IANA name like
    /// `"America/Sao_Paulo"`. When missing, the system's timezone is used.
    pub timezone: Option<String>,
}

impl DisplayConfig {
    /// The timezone dates are shown in: the one in the file, or the system's.
    pub fn timezone(&self) -> Result<Tz, Error> {
        match &self.timezone {
            Some(name) => name
                .parse()
                .map_err(|_| Error::InvalidTimezone(name.clone())),
            None => Ok(system_timezone()),
        }
    }
}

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
