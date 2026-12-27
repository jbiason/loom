//! The spinners' configuration files,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`: where they are, how to
//! write them, and the part that is the same in all of them.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use etcetera::base_strategy::{BaseStrategy, Xdg};
use serde::{Deserialize, Serialize};

/// How to reach Loom.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct LoomConfig {
    /// The API's address.
    pub url: String,

    /// From Loom's settings page.
    pub token: String,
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
}
