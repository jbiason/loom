//! The mailbox, through IMAP. Its functions block, like the rest of the
//! spinner: the async ones they use stay in here.
//!
//! Nothing here changes the mailbox: folders are opened with `EXAMINE`,
//! which only reads.

use std::{io, time::Duration};

use async_imap::{
    Client, Session,
    types::{Mailbox as Status, NameAttribute},
};
use chrono::NaiveDate;
use futures_util::TryStreamExt;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    runtime::{Builder, Runtime},
    time::timeout,
};
use tokio_rustls::{client::TlsStream, rustls::pki_types::ServerName};

use crate::{
    config::{Encryption, ImapConfig},
    email::Email,
    folder_name,
    state::Position,
    tls::{self, Rejected},
};

/// The folder where emails arrive. Every server has it, by this name.
pub const INBOX: &str = "INBOX";

/// How long the server may take to answer.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How many emails' headers to ask for in one request.
const HEADERS_AT_ONCE: usize = 200;

/// The longest line taken before the encryption starts.
const MAX_LINE: usize = 8 * 1024;

/// Why something with the mailbox failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0:?} isn't a server's name or IP address")]
    BadServer(String),
    /// The server didn't answer, or not in full. It may work later.
    #[error("can't reach the mail server: {0}")]
    Unreachable(#[from] io::Error),
    #[error(
        "the mail server's certificate isn't trusted: {}; its SHA-256 is {}",
        .0.reason, .0.fingerprint
    )]
    Untrusted(Rejected),
    #[error("the mail server refused the login: {0}")]
    WrongLogin(String),
    /// The server answered that it can't or won't.
    #[error("the mail server refused: {0}")]
    Refused(String),
    /// The server answered something that makes no sense.
    #[error("the mail server's answer can't be understood: {0}")]
    BadAnswer(String),
}

impl From<async_imap::error::Error> for Error {
    fn from(error: async_imap::error::Error) -> Self {
        use async_imap::error::Error as Imap;
        match error {
            Imap::Io(error) => Self::Unreachable(error),
            Imap::ConnectionLost => Self::Unreachable(io::ErrorKind::ConnectionAborted.into()),
            Imap::No(answer) | Imap::Bad(answer) => Self::Refused(message(&answer).to_owned()),
            error => Self::BadAnswer(error.to_string()),
        }
    }
}

/// The server's own words in an error of `async_imap`'s, which has them as
/// `code: None, info: Some("...")`.
fn message(answer: &str) -> &str {
    answer
        .split_once("info: Some(\"")
        .and_then(|(_, info)| info.strip_suffix("\")"))
        .unwrap_or(answer)
}

/// An encrypted connection, not logged in yet.
pub struct Connection {
    runtime: Runtime,
    client: Client<TlsStream<TcpStream>>,
}

impl Connection {
    /// Connects to the server. The username and password aren't used yet.
    pub fn open(config: &ImapConfig) -> Result<Self, Error> {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let client = wait(&runtime, connect(config))?;
        Ok(Self { runtime, client })
    }

    /// Logs in.
    pub fn login(self, username: &str, password: &str) -> Result<Mailbox, Error> {
        let Self { runtime, client } = self;
        let session = wait(&runtime, async {
            client
                .login(username, password)
                .await
                .map_err(|(error, _)| match error.into() {
                    Error::Refused(answer) => Error::WrongLogin(answer),
                    error => error,
                })
        })?;
        Ok(Mailbox { runtime, session })
    }
}

/// A folder of the mailbox.
#[derive(Debug, PartialEq)]
pub struct Folder {
    /// Its readable name, with those of the folders it's in.
    pub name: String,
    /// Whether the server marks it as the one for archived emails.
    pub is_archive: bool,
}

/// The name of the folder in `folders` that the user means by `name`. Only
/// the inbox's ignores case. If there's none, the error shows the ones there
/// are.
pub fn find_folder(folders: &[Folder], name: &str) -> Result<String, String> {
    if name.eq_ignore_ascii_case(INBOX) {
        return Ok(INBOX.to_owned());
    }
    if folders.iter().any(|folder| folder.name == name) {
        return Ok(name.to_owned());
    }
    let names: String = folders
        .iter()
        .map(|folder| format!("\n    {}", folder.name))
        .collect();
    Err(format!(
        "there's no folder {name:?}; the ones there are:{names}"
    ))
}

/// Where to start reading a folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// The emails already there too.
    All,
    /// The ones that arrived on this day or later.
    Since(NaiveDate),
    /// Only new ones.
    Now,
}

/// The mailbox, logged in.
pub struct Mailbox {
    runtime: Runtime,
    session: Session<TlsStream<TcpStream>>,
}

impl Mailbox {
    /// Connects and logs in.
    pub fn open(config: &ImapConfig) -> Result<Self, Error> {
        Connection::open(config)?.login(&config.username, &config.password)
    }

    /// All folders that can have emails.
    pub fn folders(&mut self) -> Result<Vec<Folder>, Error> {
        let Self { runtime, session } = self;
        let names: Vec<_> = wait(runtime, async {
            Ok(session.list(None, Some("*")).await?.try_collect().await?)
        })?;
        Ok(names
            .iter()
            .filter(|name| !name.attributes().contains(&NameAttribute::NoSelect))
            .map(|name| Folder {
                name: folder_name::decode(name.name()).unwrap_or_else(|| name.name().to_owned()),
                is_archive: name.attributes().contains(&NameAttribute::Archive),
            })
            .collect())
    }

    /// Whether the server can take an email out of a folder without touching
    /// others: by moving it, or by deleting only that one after a copy.
    pub fn can_move(&mut self) -> Result<bool, Error> {
        let Self { runtime, session } = self;
        let can = wait(runtime, async { Ok(session.capabilities().await?) })?;
        Ok(can.has_str("MOVE") || can.has_str("UIDPLUS"))
    }

    /// The position in `folder` from where only the emails of `start` are
    /// new.
    pub fn position(&mut self, folder: &str, start: Start) -> Result<Position, Error> {
        let Self { runtime, session } = self;
        wait(runtime, async {
            let status = session.examine(folder_name::encode(folder)).await?;
            let Status {
                uid_validity: Some(validity),
                uid_next,
                ..
            } = status
            else {
                return Err(Error::BadAnswer(format!("{folder:?} has no UIDVALIDITY")));
            };
            let end = match uid_next {
                Some(next) => next.saturating_sub(1),
                None => {
                    let all = session.uid_search("ALL").await?;
                    all.into_iter().max().unwrap_or(0)
                }
            };
            let last = match start {
                Start::All => 0,
                Start::Now => end,
                Start::Since(day) => {
                    let found = session
                        .uid_search(format!("SINCE {}", day.format("%-d-%b-%Y")))
                        .await?;
                    found.into_iter().min().map_or(end, |first| first - 1)
                }
            };
            Ok(Position { validity, last })
        })
    }

    /// The headers of the emails in `folder`, from the oldest: all of them, or
    /// only the `latest`.
    pub fn headers(&mut self, folder: &str, latest: Option<usize>) -> Result<Vec<Email>, Error> {
        let Self { runtime, session } = self;
        let mut uids: Vec<_> = wait(runtime, async {
            session.examine(folder_name::encode(folder)).await?;
            Ok(session.uid_search("ALL").await?.into_iter().collect())
        })?;
        uids.sort_unstable();
        let skipped = latest.map_or(0, |latest| uids.len().saturating_sub(latest));

        let mut emails = Vec::new();
        // In parts, each with its own time to answer.
        for uids in uids[skipped..].chunks(HEADERS_AT_ONCE) {
            let set: Vec<_> = uids.iter().map(u32::to_string).collect();
            let fetched: Vec<_> = wait(runtime, async {
                let fetched = session.uid_fetch(set.join(","), "BODY.PEEK[HEADER]");
                Ok(fetched.await?.try_collect().await?)
            })?;
            // An email deleted in the meantime has none.
            emails.extend(
                fetched
                    .iter()
                    .filter_map(|email| email.header())
                    .map(Email::read),
            );
        }
        Ok(emails)
    }

    /// Says goodbye to the server. That it fails doesn't matter.
    pub fn close(mut self) {
        if let Err(error) = wait(&self.runtime, async { Ok(self.session.logout().await?) }) {
            tracing::debug!(%error, "Failed to log out");
        }
    }
}

/// Runs something until it's done, or for as long as the server may take.
fn wait<T>(runtime: &Runtime, work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    runtime.block_on(async {
        match timeout(TIMEOUT, work).await {
            Ok(result) => result,
            Err(_) => Err(Error::Unreachable(io::Error::new(
                io::ErrorKind::TimedOut,
                "it didn't answer in time",
            ))),
        }
    })
}

/// Connects to the server and starts the encryption, until where it waits
/// for a login.
async fn connect(config: &ImapConfig) -> Result<Client<TlsStream<TcpStream>>, Error> {
    let name = ServerName::try_from(config.server.clone())
        .map_err(|_| Error::BadServer(config.server.clone()))?;
    let mut tcp = TcpStream::connect((config.server.as_str(), config.port)).await?;
    if config.encryption == Encryption::StartTls {
        read_greeting(&mut tcp).await?;
        start_tls(&mut tcp).await?;
    }
    let (connector, verifier) = tls::connector(config.certificate);
    let mut tls = match connector.connect(name, tcp).await {
        Ok(tls) => tls,
        Err(error) => {
            return Err(match verifier.rejected() {
                Some(rejected) => Error::Untrusted(rejected),
                None => Error::Unreachable(error),
            });
        }
    };
    if config.encryption == Encryption::Tls {
        read_greeting(&mut tls).await?;
    }
    Ok(Client::new(tls))
}

/// Reads the server's first line, which says whether it takes connections.
async fn read_greeting(stream: &mut (impl AsyncRead + Unpin)) -> Result<(), Error> {
    let line = read_line(stream).await?;
    if line.starts_with("* OK") {
        Ok(())
    } else {
        Err(Error::Refused(line))
    }
}

/// Asks the server to start the encryption. Without it, nothing else is
/// sent.
async fn start_tls(tcp: &mut TcpStream) -> Result<(), Error> {
    tcp.write_all(b"tls STARTTLS\r\n").await?;
    loop {
        let line = read_line(tcp).await?;
        if line.starts_with("tls OK") {
            return Ok(());
        }
        if line.starts_with("tls ") {
            return Err(Error::Refused(line));
        }
    }
}

/// Reads a line, byte by byte: what comes after it belongs to whoever uses
/// the connection next.
async fn read_line(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, Error> {
    let mut line = Vec::new();
    while !line.ends_with(b"\n") {
        if line.len() == MAX_LINE {
            return Err(Error::BadAnswer("a line is too long".to_owned()));
        }
        line.push(stream.read_u8().await?);
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_servers_words() {
        assert_eq!(
            message(r#"code: None, info: Some("No such user")"#),
            "No such user"
        );
        assert_eq!(message("code: None, info: None"), "code: None, info: None");
    }
}
