//! Sending emails to Loom, keeping track of how far it got.

use std::io;

use loom_client::Loom;

use crate::{
    config::{Config, Since},
    email::{self, Body, Email},
    filter::{self, By, Reason, Route},
    mailbox::{self, INBOX, Mailbox, Start},
    state::{Position, State},
};

/// Why sending stopped. What was sent until then is in the state, so the
/// next run goes on from there.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Loom(#[from] loom_client::Error),
    #[error(transparent)]
    Mailbox(#[from] mailbox::Error),
    #[error("failed to save the state: {0}")]
    State(#[from] io::Error),
    #[error(
        "the mail server numbered the emails in {0:?} again, and going on from there isn't done yet"
    )]
    Renumbered(String),
}

/// How to send emails.
pub struct Sync<'a> {
    /// The mailbox's name in the command line.
    pub name: &'a str,
    pub config: &'a Config,
    pub loom: &'a Loom,
    /// What Loom knows the emails' entries by.
    pub source: &'a str,
}

/// How many emails were sent, or not.
#[derive(Debug, Default)]
pub struct Counts {
    pub sent: usize,
    /// No filter is for them, or they were sent before.
    pub ignored: usize,
    /// Loom refused them. They're kept to try again.
    pub refused: usize,
}

/// What to read.
#[derive(Clone, Copy)]
enum Place<'a> {
    /// The inbox, for emails with keywords.
    Keywords,
    /// The folder of a filter, which may be the inbox too.
    Folder(&'a str),
}

/// What happened to an email.
#[derive(PartialEq)]
enum Outcome {
    Sent,
    Ignored,
    Refused,
}

impl Place<'_> {
    fn folder(&self) -> &str {
        match self {
            Self::Keywords => INBOX,
            Self::Folder(folder) => folder,
        }
    }
}

impl Sync<'_> {
    /// Sends the new emails in the inbox that have a filter's keyword.
    pub fn send_keywords(
        &self,
        mailbox: &mut Mailbox,
        state: &mut State,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        if state.inbox.is_none() {
            state.inbox = Some(mailbox.position(INBOX, Start::Now)?);
        }
        self.send(Place::Keywords, mailbox, state, counts)
    }

    /// Sends the new emails in the filters' folders. One that can't be read
    /// doesn't stop the others.
    pub fn send_folders(
        &self,
        mailbox: &mut Mailbox,
        state: &mut State,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        let filters = &self.config.filters;
        // One without a filter anymore starts over if it gets another.
        state.folders.retain(|folder, _| {
            let mut folders = filters.iter().filter_map(|filter| filter.folder.as_ref());
            folders.any(|known| known == folder)
        });
        for filter in filters {
            let Some(folder) = filter.folder.as_deref() else {
                continue;
            };
            let sent = self
                .start(folder, filter.since, mailbox, state)
                .and_then(|()| self.send(Place::Folder(folder), mailbox, state, counts));
            match sent {
                Err(Error::Mailbox(error @ mailbox::Error::Refused(_))) => {
                    tracing::warn!(folder, %error, "Can't read a folder; going on with the others");
                }
                sent => sent?,
            }
        }
        Ok(())
    }

    /// Notes where to start reading a folder, if it's a new filter's.
    fn start(
        &self,
        folder: &str,
        since: Option<Since>,
        mailbox: &mut Mailbox,
        state: &mut State,
    ) -> Result<(), Error> {
        if state.folders.contains_key(folder) {
            return Ok(());
        }
        let start = match since {
            Some(Since::Now) => Start::Now,
            Some(Since::Day(_)) | None => Start::All,
        };
        let position = mailbox.position(folder, start)?;
        state.folders.insert(folder.to_owned(), position);
        state.save(self.name)?;
        Ok(())
    }

    /// Sends the new emails of a place, from the oldest, and the ones Loom
    /// refused before: whenever it stops, all the ones before the last handled
    /// were too.
    fn send(
        &self,
        place: Place<'_>,
        mailbox: &mut Mailbox,
        state: &mut State,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        let folder = place.folder();
        let position = position(place, state);
        let (validity, new) = mailbox.open_folder(folder, position.last)?;
        if validity != position.validity {
            return Err(Error::Renumbered(folder.to_owned()));
        }
        let uids: Vec<_> = position.refused.iter().copied().chain(new).collect();
        let emails = mailbox.headers(&uids)?;
        // The ones deleted in the meantime can't be tried again.
        position
            .refused
            .retain(|uid| emails.iter().any(|email| email.uid == *uid));

        for email in &emails {
            let outcome = self.handle(place, email, mailbox, state)?;
            let position = self::position(place, state);
            position.last = position.last.max(email.uid);
            if outcome == Outcome::Refused {
                position.refused.insert(email.uid);
            } else {
                position.refused.remove(&email.uid);
            }
            // Going over an ignored one again is harmless, so it's not worth a
            // write.
            if outcome != Outcome::Ignored {
                state.save(self.name)?;
            }
            *match outcome {
                Outcome::Sent => &mut counts.sent,
                Outcome::Ignored => &mut counts.ignored,
                Outcome::Refused => &mut counts.refused,
            } += 1;
        }
        state.save(self.name)?;
        Ok(())
    }

    /// Sends an email, if a filter is for it. Loom refusing it isn't an error,
    /// since the others may work; Loom not working is.
    fn handle(
        &self,
        place: Place<'_>,
        email: &Email,
        mailbox: &mut Mailbox,
        state: &mut State,
    ) -> Result<Outcome, Error> {
        let folder = place.folder();
        let uid = email.uid;
        let (filter, by) = match filter::route(self.config, folder, email) {
            // The inbox is read twice, each from its own position: for keywords,
            // and for its own filter, if it has one. Each leaves the other's.
            Route::Thread(_, by) if (by == By::Folder) != matches!(place, Place::Folder(_)) => {
                return Ok(Outcome::Ignored);
            }
            Route::Thread(filter, by) => (filter, by),
            Route::Ignored(reason @ Reason::UnknownKeyword(_)) => {
                tracing::warn!(folder, uid, %reason, "Ignored an email; is its keyword a typo?");
                return Ok(Outcome::Ignored);
            }
            Route::Ignored(reason) => {
                tracing::debug!(folder, uid, %reason, "Ignored an email");
                return Ok(Outcome::Ignored);
            }
        };

        let id = match &email.id {
            Some(id) => id.clone(),
            None => format!("{folder}-{}-{uid}", position(place, state).validity),
        };
        if state.sent.contains(&id) {
            tracing::debug!(folder, uid, id, "Sent before; left out");
            return Ok(Outcome::Ignored);
        }
        let (Some(date), Some(whole)) = (email.date, mailbox.whole(uid)?) else {
            tracing::warn!(
                folder,
                uid,
                id,
                "The email is gone, or has no date; left out"
            );
            return Ok(Outcome::Ignored);
        };

        let subject = match (&filter.keyword, by) {
            (Some(keyword), By::Subject) => filter::without_keyword(&email.subject, keyword),
            _ => email.subject.clone(),
        };
        let body = Body::read(&whole);
        if body.files > 0 {
            tracing::warn!(
                id,
                files = body.files,
                "Bringing files isn't done yet; left out"
            );
        }
        let content = email::content(&subject, &body.text);
        // Loom would refuse it every time. One with only files is worth
        // trying again, for when they're brought.
        if content.is_empty() && body.files == 0 {
            tracing::warn!(folder, uid, id, "The email is empty; left out");
            return Ok(Outcome::Ignored);
        }
        let entry = loom_client::Entry {
            occurred_at: &date.to_rfc3339(),
            thread: &filter.thread,
            content: &content,
            attachments: &[],
            location: None,
            source_url: None,
        };
        match self.loom.put(self.source, &id, &entry) {
            Ok(_) => {
                tracing::info!(id, thread = filter.thread, %by, "Sent an email");
                state.sent.insert(id);
                Ok(Outcome::Sent)
            }
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id, %error, "Loom refused an email; trying again next time");
                Ok(Outcome::Refused)
            }
            Err(error) => Err(error.into()),
        }
    }
}

/// How far a place was read. It has to be in the state already.
fn position<'a>(place: Place<'_>, state: &'a mut State) -> &'a mut Position {
    match place {
        Place::Keywords => state.inbox.as_mut(),
        Place::Folder(folder) => state.folders.get_mut(folder),
    }
    .expect("the place was started")
}
