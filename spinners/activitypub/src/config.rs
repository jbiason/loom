//! An account's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it, and `--login` replaces its token.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    num::NonZeroU32,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use etcetera::base_strategy::{BaseStrategy, Xdg};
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
pub struct LoomConfig {
    /// The API's address.
    pub url: String,
    /// From Loom's settings page.
    pub token: String,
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

/// Where the configuration of `name` is.
///
/// # Panics
///
/// If the home directory can't be found.
pub fn path(name: &str) -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .config_dir()
        .join("loom/spinners")
        .join(format!("{name}.toml"))
}

/// Checks an account's name. It names files, so it's only letters, digits,
/// `-` and `_`.
pub fn parse_name(name: &str) -> Result<String, String> {
    let valid = !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(name.to_owned())
    } else {
        Err("use only letters, digits, - and _".to_owned())
    }
}

/// Writes a file only the user can read, creating its directory. It's
/// written apart and then renamed, so a crash leaves the old file or the new
/// one, never half of it.
pub fn write_private(path: &Path, text: &str) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    // Left by a crash; created again below, so its permissions are right.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_file_names() {
        for name in ["mastodon", "my-pixelfed", "a_1"] {
            assert_eq!(parse_name(name).as_deref(), Ok(name));
        }
        for name in ["", "../loom", "a/b", "a b", ".hidden", "-x", "é"] {
            assert!(parse_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn reads_what_it_writes() {
        let config = Config {
            thread: "Toots \"quoted\"".to_owned(),
            replies: true,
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
