//! The mailbox, through IMAP. Its functions block, like the rest of the
//! spinner: the async ones they use stay in here.
//!
//! Only `move_emails` changes the mailbox. Anything else opens folders with
//! `EXAMINE`, which only reads.

use std::{io, time::Duration};

use async_imap::{Client, Session, types::NameAttribute};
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

/// How long it may take to send a whole email, which may have large files.
const WHOLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How many emails to ask for the headers of, or to move, in one request.
const EMAILS_AT_ONCE: usize = 200;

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
/// `code: None, info: Some("...")` or, from other commands, as
/// `outcome: Outcome { code: None, information: Some("...") }`.
fn message(answer: &str) -> &str {
    ["info: Some(\"", "information: Some(\""]
        .iter()
        .find_map(|start| answer.split_once(start))
        .and_then(|(_, info)| info.rsplit_once("\")"))
        .map_or(answer, |(info, _)| info)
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
                    // It can't check logins for now (RFC 5530).
                    Error::Refused(answer) if answer.contains("[UNAVAILABLE]") => {
                        Error::Refused(answer)
                    }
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
            let (validity, uid_next) = examine(session, folder).await?;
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
            Ok(Position::new(validity, last))
        })
    }

    /// Opens `folder`, and returns its `UIDVALIDITY` (see `Position`) and the
    /// numbers of its emails after `last`, from the oldest. The functions
    /// below are about the folder opened last.
    pub fn open_folder(&mut self, folder: &str, last: u32) -> Result<(u32, Vec<u32>), Error> {
        let Self { runtime, session } = self;
        wait(runtime, async {
            let validity = examine(session, folder).await?.0;
            let found = session.uid_search(format!("UID {}:*", last.saturating_add(1)));
            // The range is never empty: without new ones, it's the last email.
            let mut uids: Vec<_> = found.await?.into_iter().filter(|uid| *uid > last).collect();
            uids.sort_unstable();
            Ok((validity, uids))
        })
    }

    /// The headers of the emails with these numbers, from the oldest. One
    /// that isn't there anymore is left out.
    pub fn headers(&mut self, uids: &[u32]) -> Result<Vec<Email>, Error> {
        let Self { runtime, session } = self;
        let mut emails = Vec::new();
        // In parts, each with its own time to answer.
        for uids in uids.chunks(EMAILS_AT_ONCE) {
            let fetched: Vec<_> = wait(runtime, async {
                let fetched = session.uid_fetch(set(uids), "(INTERNALDATE BODY.PEEK[HEADER])");
                Ok(fetched.await?.try_collect().await?)
            })?;
            emails.extend(fetched.iter().filter_map(|fetched| {
                let mut email = Email::read(fetched.uid?, fetched.header()?);
                // When it arrived is close enough.
                email.date = email.date.or_else(|| fetched.internal_date());
                Some(email)
            }));
        }
        emails.sort_by_key(|email| email.uid);
        Ok(emails)
    }

    /// All of an email, as it was sent, or `None` if it isn't there anymore.
    pub fn whole(&mut self, uid: u32) -> Result<Option<Vec<u8>>, Error> {
        let Self { runtime, session } = self;
        let fetched: Vec<_> = wait_up_to(WHOLE_TIMEOUT, runtime, async {
            let fetched = session.uid_fetch(uid.to_string(), "BODY.PEEK[]");
            Ok(fetched.await?.try_collect().await?)
        })?;
        Ok(fetched
            .iter()
            .find(|fetched| fetched.uid == Some(uid))
            .and_then(|fetched| fetched.body())
            .map(<[u8]>::to_vec))
    }

    /// Moves the emails with these numbers from `folder` to the folder `to`,
    /// unless the server numbered them again since `validity`. The ones that
    /// aren't there anymore are left out.
    ///
    /// It has to be a server for which `can_move` is true. No other email is
    /// ever deleted, even if it's marked for that.
    pub fn move_emails(
        &mut self,
        folder: &str,
        validity: u32,
        uids: &[u32],
        to: &str,
    ) -> Result<(), Error> {
        let Self { runtime, session } = self;
        let to = folder_name::encode(to);
        let has_move = wait(runtime, async {
            let can = session.capabilities().await?;
            if !can.has_str("MOVE") && !can.has_str("UIDPLUS") {
                return Err(Error::Refused("it can't move emails".to_owned()));
            }
            // Unlike `EXAMINE`, this lets it be changed.
            let status = session.select(folder_name::encode(folder)).await?;
            if status.uid_validity != Some(validity) {
                return Err(Error::Refused("it numbered the emails again".to_owned()));
            }
            Ok(can.has_str("MOVE"))
        })?;
        for uids in uids.chunks(EMAILS_AT_ONCE) {
            let set = set(uids);
            wait(runtime, async {
                if has_move {
                    return Ok(session.uid_mv(&set, &to).await?);
                }
                session.uid_copy(&set, &to).await?;
                let marked = session.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
                marked.try_collect::<Vec<_>>().await?;
                let deleted = session.uid_expunge(&set).await?;
                deleted.try_collect::<Vec<_>>().await?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Says goodbye to the server. That it fails doesn't matter.
    pub fn close(mut self) {
        if let Err(error) = wait(&self.runtime, async { Ok(self.session.logout().await?) }) {
            tracing::debug!(%error, "Failed to log out");
        }
    }
}

/// Emails' numbers, as commands take them.
fn set(uids: &[u32]) -> String {
    let uids: Vec<_> = uids.iter().map(u32::to_string).collect();
    uids.join(",")
}

/// Opens a folder, only for reading, and returns its `UIDVALIDITY`, and the
/// number its next email will have, if the server says it.
async fn examine(
    session: &mut Session<TlsStream<TcpStream>>,
    folder: &str,
) -> Result<(u32, Option<u32>), Error> {
    let status = session.examine(folder_name::encode(folder)).await?;
    let validity = status
        .uid_validity
        .ok_or_else(|| Error::BadAnswer(format!("{folder:?} has no UIDVALIDITY")))?;
    Ok((validity, status.uid_next))
}

/// Runs something until it's done, or for as long as the server may take.
fn wait<T>(runtime: &Runtime, work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    wait_up_to(TIMEOUT, runtime, work)
}

/// Runs something until it's done, or for as long as `limit`.
fn wait_up_to<T>(
    limit: Duration,
    runtime: &Runtime,
    work: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    runtime.block_on(async {
        match timeout(limit, work).await {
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
        assert_eq!(
            message(r#"outcome: Outcome { code: None, information: Some("No such folder") }"#),
            "No such folder"
        );
        assert_eq!(message("code: None, info: None"), "code: None, info: None");
    }
}
