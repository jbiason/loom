//! An account's configuration file,
//! `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`.
//!
//! The first run writes it.

use std::{collections::HashSet, fmt, fs, io, num::NonZeroU32, str::FromStr};

use chrono::NaiveDate;
use loom_client::spinner::config::write_private;
pub use loom_client::spinner::config::{LoomConfig, parse_name, path};
use serde::{Deserialize, Serialize};

use crate::{mailbox::INBOX, tls::Fingerprint};

/// Errors from the configuration file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Serialize(#[from] toml::ser::Error),

    /// It can be read, but makes no sense.
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub struct Config {
    /// Whose emails to bring; any other is ignored.
    pub from: Vec<String>,

    /// The folder where emails in the inbox go after they're brought. Without
    /// one, they stay.
    pub archive: Option<String>,

    /// How many minutes to wait between checks for new emails.
    #[serde(default = "default_interval")]
    pub interval: NonZeroU32,
    pub loom: LoomConfig,
    pub imap: ImapConfig,
    #[serde(default)]
    pub filters: Vec<Filter>,
}

/// 5 minutes.
pub fn default_interval() -> NonZeroU32 {
    NonZeroU32::new(5).expect("it isn't zero")
}

/// How to reach the mailbox.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ImapConfig {
    /// The server's name or IP address.
    pub server: String,
    pub port: u16,
    pub encryption: Encryption,

    /// The only certificate to trust, instead of the ones the system does.
    pub certificate: Option<Fingerprint>,
    pub username: String,
    pub password: String,
}

/// When the encryption starts.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    /// With the connection.
    Tls,

    /// When asked for, before logging in.
    StartTls,
}

/// Which emails go to a thread: the ones with a keyword, in a folder, or
/// both.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Filter {
    /// The thread's name in Loom.
    pub thread: String,

    /// The word that marks an email for the thread, either in its subject,
    /// after an `@`, or in the address it's sent to, after a `+`. It's kept
    /// without them.
    pub keyword: Option<String>,

    /// The folder whose emails go to the thread, by its readable name.
    pub folder: Option<String>,

    /// Which of the folder's emails to bring; all of them, without it.
    pub since: Option<Since>,
}

/// The limit for the emails of a folder: a day (`2026-12-01`), or `now`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub enum Since {
    /// The ones sent on this day or later.
    Day(NaiveDate),

    /// The ones that get to the folder after the filter is added, whenever
    /// they were sent: they may be moved there later.
    Now,
}

impl fmt::Display for Since {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Day(day) => day.fmt(f),
            Self::Now => f.write_str("now"),
        }
    }
}

impl FromStr for Since {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "now" => Ok(Self::Now),
            day => parse_day(day)
                .map(Self::Day)
                .map_err(|error| format!("{error} or `now`")),
        }
    }
}

impl TryFrom<String> for Since {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Since> for String {
    fn from(since: Since) -> Self {
        since.to_string()
    }
}

/// Reads a day.
pub fn parse_day(day: &str) -> Result<NaiveDate, String> {
    day.parse()
        .map_err(|_| format!("{day:?} isn't a day (such as 2026-12-01)"))
}

/// Checks a keyword, given with or without its `@`, and returns it in
/// lowercase.
pub fn parse_keyword(keyword: &str) -> Result<String, String> {
    let keyword = keyword.strip_prefix('@').unwrap_or(keyword);
    let valid = !keyword.is_empty()
        && keyword
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(keyword.to_ascii_lowercase())
    } else {
        Err(format!(
            "{keyword:?} isn't a keyword: use only letters without accents, digits, - and _"
        ))
    }
}

/// Checks an email address, and returns it in lowercase. Only finds typos:
/// what's really valid is much more complicated.
pub fn parse_address(address: &str) -> Result<String, String> {
    let address = address.trim();
    match address.split_once('@') {
        Some((user, host))
            if !user.is_empty()
                && !host.is_empty()
                && !host.contains('@')
                && !address.contains(|c: char| c.is_whitespace() || "<>,\"\\".contains(c)) =>
        {
            Ok(address.to_lowercase())
        }
        _ => Err(format!("{address:?} isn't an email address")),
    }
}

/// Loads the configuration of `name`, or returns `None` if it doesn't exist.
/// The error says which file it is.
pub fn load(name: &str) -> Result<Option<Config>, String> {
    Config::load(name).map_err(|error| format!("failed to load {}: {error}", path(name).display()))
}

impl Config {
    /// Loads the configuration of `name`, or returns `None` if it doesn't
    /// exist.
    fn load(name: &str) -> Result<Option<Self>, Error> {
        match fs::read_to_string(path(name)) {
            Ok(text) => Self::read(&text).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Reads the text of a configuration file, and checks it.
    fn read(text: &str) -> Result<Self, Error> {
        let mut config: Self = toml::from_str(text)?;
        config.check().map_err(Error::Invalid)?;
        Ok(config)
    }

    /// Checks what the types can't, since the file may be written by hand,
    /// and writes addresses, keywords and the inbox always in the same way.
    pub fn check(&mut self) -> Result<(), String> {
        if self.from.is_empty() {
            return Err("`from` has no addresses, so no email would be brought".to_owned());
        }
        for address in &mut self.from {
            *address = parse_address(address)?;
        }
        if let Some(archive) = &self.archive
            && archive.eq_ignore_ascii_case(INBOX)
        {
            return Err("`archive` is the inbox, where the emails are already".to_owned());
        }
        let mut keywords = HashSet::new();
        let mut folders = HashSet::new();
        for filter in &mut self.filters {
            let thread = &filter.thread;
            if thread.trim().is_empty() {
                return Err("a filter has no thread".to_owned());
            }
            if filter.keyword.is_none() && filter.folder.is_none() {
                return Err(format!(
                    "the filter for {thread:?} has no keyword and no folder"
                ));
            }
            if filter.since.is_some() && filter.folder.is_none() {
                return Err(format!(
                    "the filter for {thread:?} has `since`, which is only for folders"
                ));
            }
            if let Some(keyword) = &mut filter.keyword {
                *keyword = parse_keyword(keyword)?;
                if !keywords.insert(keyword.clone()) {
                    return Err(format!("two filters have the keyword {keyword:?}"));
                }
            }
            if let Some(folder) = &mut filter.folder {
                if folder.eq_ignore_ascii_case(INBOX) {
                    INBOX.clone_into(folder);
                }
                if !folders.insert(folder.clone()) {
                    return Err(format!("two filters have the folder {folder:?}"));
                }
            }
        }
        Ok(())
    }

    /// Tells how to send an email with `keyword`.
    pub fn how_to_send(&self, keyword: &str) -> String {
        let address = self.from[0].replacen('@', &format!("+{keyword}@"), 1);
        format!("Send to {address}, or with @{keyword} in the subject.")
    }

    /// Saves it as the configuration of `name`, readable only by the user,
    /// since it holds the token and the password.
    pub fn save(&self, name: &str) -> Result<(), Error> {
        Ok(write_private(&path(name), &toml::to_string(self)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAST: &str = r#"
        from = ["You@Example.com"]
        [loom]
        url = "http://127.0.0.1:8081"
        token = "loom_sp_1"
        [imap]
        server = "imap.example.com"
        port = 993
        encryption = "tls"
        username = "you"
        password = "secret"
    "#;

    /// The error for a configuration with only what it needs and these filters.
    fn error(filters: &str) -> String {
        Config::read(&format!("{LEAST}\n{filters}"))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn reads_what_it_writes() {
        let config = Config {
            from: vec!["you@example.com".to_owned()],
            archive: Some("Archive".to_owned()),
            interval: default_interval(),
            loom: LoomConfig {
                url: "http://127.0.0.1:8081".to_owned(),
                token: "loom_sp_1".to_owned(),
            },
            imap: ImapConfig {
                server: "127.0.0.1".to_owned(),
                port: 1143,
                encryption: Encryption::StartTls,
                certificate: Some("ab".repeat(32).parse().unwrap()),
                username: "you@example.com".to_owned(),
                password: " \"quoted\" ".to_owned(),
            },
            filters: vec![
                Filter {
                    thread: "My Travels Around Europe".to_owned(),
                    keyword: Some("mtae".to_owned()),
                    ..Filter::default()
                },
                Filter {
                    thread: "Trips".to_owned(),
                    folder: Some("Loom/Trips".to_owned()),
                    since: Some("2026-06-01".parse().unwrap()),
                    ..Filter::default()
                },
                Filter {
                    thread: "Work".to_owned(),
                    folder: Some("Work".to_owned()),
                    since: Some(Since::Now),
                    ..Filter::default()
                },
            ],
        };
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("encryption = \"starttls\""), "{text}");
        assert!(text.contains("since = \"2026-06-01\""), "{text}");
        assert!(text.contains("since = \"now\""), "{text}");
        assert_eq!(Config::read(&text).unwrap(), config);
    }

    #[test]
    fn fills_in_what_is_missing() {
        let config = Config::read(LEAST).unwrap();
        assert_eq!(config.from, ["you@example.com"]);
        assert_eq!(config.archive, None);
        assert_eq!(config.interval, default_interval());
        assert_eq!(config.imap.certificate, None);
        assert!(config.filters.is_empty());
    }

    #[test]
    fn refuses_what_makes_no_sense() {
        let nobody = LEAST.replace("\"You@Example.com\"", "");
        assert!(matches!(Config::read(&nobody), Err(Error::Invalid(_))));

        let archive = format!("archive = \"Inbox\"\n{LEAST}");
        assert!(matches!(Config::read(&archive), Err(Error::Invalid(_))));

        let filter = |fields: &str| format!("[[filters]]\nthread = \"A\"\n{fields}\n");
        assert!(error(&filter("")).contains("no keyword and no folder"));
        assert!(error(&filter("keyword = \"two words\"")).contains("isn't a keyword"));
        assert!(
            error(&filter("keyword = \"a\"\nsince = \"2026-06-01\"")).contains("only for folders")
        );
        let twice = filter("keyword = \"a\"") + &filter("keyword = \"@A\"");
        assert!(error(&twice).contains("two filters have the keyword \"a\""));
        let twice = filter("folder = \"A\"").repeat(2);
        assert!(error(&twice).contains("two filters have the folder \"A\""));
        let twice = filter("folder = \"INBOX\"") + &filter("folder = \"Inbox\"");
        assert!(error(&twice).contains("two filters have the folder \"INBOX\""));
        let all = filter("folder = \"A\"\nsince = \"all\"");
        assert!(error(&all).contains("isn't a day (such as 2026-12-01) or `now`"));
    }

    #[test]
    fn checks_addresses() {
        assert_eq!(
            parse_address(" Me+x@Example.com ").as_deref(),
            Ok("me+x@example.com")
        );
        for wrong in [
            "",
            "me",
            "@example.com",
            "me@",
            "a@b@c",
            "Me <me@example.com>",
        ] {
            assert!(parse_address(wrong).is_err(), "{wrong}");
        }
    }
}
