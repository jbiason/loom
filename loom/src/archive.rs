//! The ZIP file that `export` writes and `import` reads:
//!
//! ```text
//! loom.json                      threads, entries and spinners
//! loom.toml                      Loom's configuration, with the account
//! spinners/<name>/config.toml    a spinner's configuration
//! spinners/<name>/state.toml     how far it got, if it started already
//! attachments/ab/cd/<sha256>     the attached files, laid out as on disk
//! ```

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The names of `loom.json` and `loom.toml` in the ZIP file.
pub const JOURNAL: &str = "loom.json";
pub const CONFIG: &str = "loom.toml";

/// The version of `loom.json`'s format, to raise when it changes in a way
/// that whoever reads it has to know about.
pub const VERSION: u32 = 1;

/// The name in the ZIP file of a spinner's configuration.
pub fn spinner_config(name: &str) -> String {
    format!("spinners/{name}/config.toml")
}

/// The name in the ZIP file of a spinner's state.
pub fn spinner_state(name: &str) -> String {
    format!("spinners/{name}/state.toml")
}

/// The name in the ZIP file of the attached file with this hash.
pub fn attachment(sha256: &str) -> String {
    format!("attachments/{}/{}/{sha256}", &sha256[..2], &sha256[2..4])
}

/// Where the configuration files are on disk. The spinners decide where
/// theirs are (see `spinner` in `loom-client`), so both have to agree.
pub struct Places {
    /// Loom's configuration file.
    pub loom: PathBuf,

    /// The directory of the spinners' configurations.
    pub spinners: PathBuf,

    /// The directory of the spinners' states.
    pub states: PathBuf,
}

impl Places {
    /// Where the configuration of the spinner `name` is.
    pub fn spinner_config(&self, name: &str) -> PathBuf {
        self.spinners.join(format!("{name}.toml"))
    }

    /// Where the state of the spinner `name` is.
    pub fn spinner_state(&self, name: &str) -> PathBuf {
        self.states.join(name).join("state.toml")
    }
}

/// The configuration files, Loom's and its spinners', as they are on disk.
pub struct Settings {
    pub loom: Vec<u8>,
    pub spinners: Vec<SpinnerFiles>,
}

/// A spinner's files. Only the ones on this computer: Loom doesn't know
/// about those of a spinner running on another.
pub struct SpinnerFiles {
    /// The name it runs with, not the one it has in Loom.
    pub name: String,
    pub config: Vec<u8>,

    /// `None` if it has none yet.
    pub state: Option<Vec<u8>>,
}

impl Settings {
    /// The names of the spinners.
    pub fn spinners(&self) -> impl Iterator<Item = &str> {
        self.spinners.iter().map(|spinner| spinner.name.as_str())
    }
}

/// What's in the database, as written to `loom.json`.
///
/// The ids are there so that an import can keep them: browsers keep attached
/// files by their address, which has the id, and links to a thread have its.
#[derive(Deserialize, Serialize)]
pub struct Journal {
    pub version: u32,
    pub threads: Vec<Thread>,

    /// From the first one saved.
    pub entries: Vec<Entry>,
    pub spinners: Vec<Spinner>,
}

#[derive(Deserialize, Serialize)]
pub struct Thread {
    pub id: i32,
    pub name: String,
    pub color: String,
}

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub id: i32,

    /// In UTC, like all dates here, as in "2026-12-26T10:00:00Z".
    pub date: String,

    /// Its thread's name.
    pub thread: String,
    pub content: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub source: Option<String>,
    pub external_id: Option<String>,
    pub source_url: Option<String>,
    pub attachments: Vec<Attachment>,
}

#[derive(Deserialize, Serialize)]
pub struct Attachment {
    pub id: i32,
    pub name: String,
    pub content_type: String,
    pub sha256: String,
    pub created_at: String,
}

#[derive(Deserialize, Serialize)]
pub struct Spinner {
    pub id: i32,
    pub name: String,
    pub source: String,

    /// The token's hash, so that the one in the spinner's configuration goes
    /// on working after an import. The token can't be found out from it.
    pub token_hash: Option<String>,
    pub last_seen: Option<String>,
}

impl Journal {
    /// The hashes of the attached files, each one once.
    pub fn files(&self) -> Vec<&str> {
        let mut files: Vec<&str> = self
            .entries
            .iter()
            .flat_map(|entry| &entry.attachments)
            .map(|attachment| attachment.sha256.as_str())
            .collect();
        files.sort_unstable();
        files.dedup();
        files
    }
}
