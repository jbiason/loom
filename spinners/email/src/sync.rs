//! Sending emails to Loom, keeping track of how far it got.

use std::{collections::BTreeSet, io, iter};

use chrono::NaiveDate;
use loom_client::{Loom, Uploaded};

use crate::{
    config::{Config, Since},
    email::{self, Body, Email, File},
    filter::{self, By, Reason, Route},
    mailbox::{self, INBOX, Mailbox, Start},
    state::{self, Position, State},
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
}

impl Error {
    /// Whether it needs the user: trying again later wouldn't help.
    pub fn needs_user(&self) -> bool {
        match self {
            Self::Loom(error) => matches!(
                error,
                loom_client::Error::WrongToken | loom_client::Error::WrongAccount
            ),
            Self::Mailbox(error) => matches!(
                error,
                mailbox::Error::BadServer(_)
                    | mailbox::Error::Untrusted(_)
                    | mailbox::Error::WrongLogin(_)
            ),
            Self::State(_) => true,
        }
    }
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

/// What a check found.
#[derive(Debug, Default)]
pub struct Counts {
    /// The emails looked at, by folder and number, since the inbox may be read
    /// twice.
    found: BTreeSet<(String, u32)>,
    pub sent: usize,

    /// Loom refused them. They're kept to try again.
    pub refused: usize,
}

impl Counts {
    /// The new emails, and the ones that were pending.
    pub fn found(&self) -> usize {
        self.found.len()
    }

    /// The ones that no filter is for, or that were sent before.
    pub fn ignored(&self) -> usize {
        self.found().saturating_sub(self.sent + self.refused)
    }
}

/// How many emails `mark_since` found.
pub struct Marked {
    pub emails: usize,

    /// How many of them were sent to Loom already.
    pub sent_before: usize,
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
    /// The name of the folder to read.
    fn folder(&self) -> &str {
        match self {
            Self::Keywords => INBOX,
            Self::Folder(folder) => folder,
        }
    }

    /// Whether an email that matched a filter by `by` is this place's. The inbox
    /// is read twice, each from its own position: for keywords, and for its own
    /// filter, if it has one. Each leaves the other's.
    fn takes(&self, by: By) -> bool {
        (by == By::Folder) == matches!(self, Self::Folder(_))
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
        let known = state.folders.len();
        // One without a filter anymore starts over if it gets another.
        state.folders.retain(|folder, _| {
            let mut folders = filters.iter().filter_map(|filter| filter.folder.as_ref());
            folders.any(|known| known == folder)
        });
        if state.folders.len() != known {
            state.save(self.name)?;
        }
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

    /// Sends the pending emails of a place and the new ones, from the oldest:
    /// whenever it stops, all the ones before the last
    /// handled were too.
    fn send(
        &self,
        place: Place<'_>,
        mailbox: &mut Mailbox,
        state: &mut State,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        let new = open(place, mailbox, state)?;
        let position = position(place, state);
        let before = position.clone();
        let uids: Vec<_> = position.pending.iter().copied().chain(new).collect();
        let emails = mailbox.headers(&uids)?;
        // The ones deleted in the meantime can't be tried again.
        position
            .pending
            .retain(|uid| emails.iter().any(|email| email.uid == *uid));

        for email in &emails {
            counts.found.insert((place.folder().to_owned(), email.uid));
            let outcome = self.handle(place, email, mailbox, state)?;
            let position = self::position(place, state);
            position.last = position.last.max(email.uid);
            if outcome == Outcome::Refused {
                position.pending.insert(email.uid);
            } else {
                position.pending.remove(&email.uid);
            }
            // The other folders are how the user organized their emails.
            if outcome == Outcome::Sent && place.folder() == INBOX && self.config.archive.is_some()
            {
                position.to_archive.insert(email.uid);
            }
            // Going over an ignored one again is harmless, so it's not worth a
            // write.
            if outcome != Outcome::Ignored {
                state.save(self.name)?;
            }
            match outcome {
                Outcome::Sent => counts.sent += 1,
                Outcome::Ignored => {}
                Outcome::Refused => counts.refused += 1,
            }
        }
        let position = self::position(place, state);
        position.checked = state::today();
        if *position != before {
            state.save(self.name)?;
        }
        self.archive(place, mailbox, state)
    }

    /// Archives the emails of a place that Loom has, also the ones left from
    /// before. If the mail server refuses, they stay for the next check.
    fn archive(
        &self,
        place: Place<'_>,
        mailbox: &mut Mailbox,
        state: &mut State,
    ) -> Result<(), Error> {
        let position = position(place, state);
        let uids: Vec<_> = position.to_archive.iter().copied().collect();
        if uids.is_empty() {
            return Ok(());
        }
        let emails = uids.len();
        // Without a folder, the user doesn't want them archived anymore.
        if let Some(archive) = &self.config.archive {
            match mailbox.move_emails(place.folder(), position.validity, &uids, archive) {
                Ok(()) => tracing::debug!(emails, folder = archive, "Archived"),
                Err(error @ mailbox::Error::Refused(_)) => {
                    let folder = archive;
                    tracing::warn!(emails, folder, %error, "Can't archive; trying again next time");
                    return Ok(());
                }
                Err(error) => return Err(error.into()),
            }
        }
        position.to_archive.clear();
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
            Route::Thread(_, by) if !place.takes(by) => return Ok(Outcome::Ignored),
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

        let id = id(email, place, state);
        if state.sent.contains(&id) {
            tracing::debug!(folder, uid, id, "Sent before; left out");
            return Ok(Outcome::Ignored);
        }
        let subject = &email.subject;
        tracing::info!(subject, id, thread = filter.thread, %by, "Found an email");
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
        let content = email::content(&subject, &body.text);
        let mut attachments = Vec::new();
        let mut location = None;
        for file in body.files {
            if let Some(uploaded) = self.upload_file(&id, file)? {
                attachments.push(uploaded.id);
                // The first photo that has one.
                location = location.or(uploaded.location);
            }
        }
        // Loom would refuse it every time.
        if content.is_empty() && attachments.is_empty() {
            tracing::warn!(folder, uid, id, "The email is empty; left out");
            return Ok(Outcome::Ignored);
        }
        let entry = loom_client::Entry {
            occurred_at: &date.to_rfc3339(),
            thread: &filter.thread,
            content: &content,
            attachments: &attachments,
            location,
            source_url: None,
        };
        match self.loom.put(self.source, &id, &entry) {
            Ok(_) => {
                let files = attachments.len();
                tracing::debug!(id, thread = filter.thread, %by, files, "Sent an email");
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

    /// Uploads a file of the email `id`. Loom refusing it isn't an error: the
    /// email goes without it, since it would be refused again (it's over the
    /// limit, which only Loom knows, or empty). Loom not working is. The files
    /// already uploaded are then deleted by Loom after a day, and uploaded again
    /// with the email.
    fn upload_file(&self, id: &str, file: File) -> Result<Option<Uploaded>, Error> {
        match self
            .loom
            .upload(&file.name, &file.content_type, file.content)
        {
            Ok(uploaded) => Ok(Some(uploaded)),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                let name = file.name;
                tracing::error!(id, name, %error, "Loom refused a file; the knot won't have it");
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

/// Marks the emails since `day` that the filters take to be sent, also the ones
/// sent before. Nothing is saved.
///
/// The new ones aren't marked, nor the ones in a folder that wasn't read yet:
/// the next check gets to them.
pub fn mark_since(
    day: NaiveDate,
    config: &Config,
    mailbox: &mut Mailbox,
    state: &mut State,
) -> Result<Marked, Error> {
    if state.inbox.is_none() {
        state.inbox = Some(mailbox.position(INBOX, Start::Now)?);
    }
    let folders: Vec<_> = config
        .filters
        .iter()
        .filter_map(|filter| filter.folder.as_deref())
        .filter(|folder| state.folders.contains_key(*folder))
        .collect();
    let mut found = BTreeSet::new();
    for place in iter::once(Place::Keywords).chain(folders.into_iter().map(Place::Folder)) {
        match mark_place(place, day, config, mailbox, state) {
            Ok(ids) => found.extend(ids),
            Err(Error::Mailbox(error @ mailbox::Error::Refused(_))) => {
                let folder = place.folder();
                tracing::warn!(folder, %error, "Can't read a folder; going on with the others");
            }
            Err(error) => return Err(error),
        }
    }
    // Only now, since the same email may be in several folders.
    let sent_before = found.iter().filter(|id| state.sent.remove(*id)).count();
    Ok(Marked {
        emails: found.len(),
        sent_before,
    })
}

/// Marks the emails of a place for `mark_since`, and returns their ids.
fn mark_place(
    place: Place<'_>,
    day: NaiveDate,
    config: &Config,
    mailbox: &mut Mailbox,
    state: &mut State,
) -> Result<Vec<String>, Error> {
    let folder = place.folder();
    open(place, mailbox, state)?;
    // The server goes by the day they arrived, in its own timezone.
    let start = mailbox.position(folder, Start::Since(day_before(day)))?;
    let (_, mut uids) = mailbox.open_folder(folder, start.last)?;
    let last = position(place, state).last;
    uids.retain(|uid| *uid <= last);

    let mut ids = Vec::new();
    for email in mailbox.headers(&uids)? {
        let Route::Thread(filter, by) = filter::route(config, folder, &email) else {
            continue;
        };
        let is_older = email.date.is_none_or(|date| date.date_naive() < day);
        if is_older || !place.takes(by) {
            continue;
        }
        let id = id(&email, place, state);
        // The user didn't want the ones that were there before the filter.
        if by == By::Folder && filter.since == Some(Since::Now) && !state.sent.contains(&id) {
            continue;
        }
        position(place, state).pending.insert(email.uid);
        ids.push(id);
    }
    Ok(ids)
}

/// Opens a place's folder and returns the numbers of its new emails. If the
/// server numbered them again, these are the ones since the folder was last
/// read, as the ones sent already are left out later.
fn open(place: Place<'_>, mailbox: &mut Mailbox, state: &mut State) -> Result<Vec<u32>, Error> {
    let folder = place.folder();
    let position = position(place, state);
    let (validity, new) = mailbox.open_folder(folder, position.last)?;
    if validity == position.validity {
        return Ok(new);
    }
    let day = day_before(position.checked);
    tracing::warn!(
        folder,
        since = %day,
        pending = position.pending.len(),
        "The mail server numbered the emails in a folder again; looking at the latest ones, \
         without the ones pending"
    );
    *position = mailbox.position(folder, Start::Since(day))?;
    Ok(mailbox.open_folder(folder, position.last)?.1)
}

/// The day before `day`.
fn day_before(day: NaiveDate) -> NaiveDate {
    day.pred_opt().unwrap_or(day)
}

/// What Loom knows an email by.
fn id(email: &Email, place: Place<'_>, state: &mut State) -> String {
    match &email.id {
        Some(id) => id.clone(),
        None => format!(
            "{}-{}-{}",
            place.folder(),
            position(place, state).validity,
            email.uid
        ),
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
