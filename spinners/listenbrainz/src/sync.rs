//! Sending days to Loom, keeping track of how far it got.

use std::io;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use loom_client::Loom;

use crate::{
    config::Config,
    day::{self, Love, Play},
    listenbrainz,
    state::State,
};

/// Why bringing days stopped. The ones before are in the state, so the next
/// run goes on from there.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Loom(#[from] loom_client::Error),
    #[error(transparent)]
    ListenBrainz(#[from] listenbrainz::Error),
    #[error("failed to save the state: {0}")]
    State(#[from] io::Error),
}

/// What sending needs to know.
pub struct Sync<'a> {
    /// The user's name in the command line.
    pub name: &'a str,
    pub config: &'a Config,
    pub loom: &'a Loom,
    /// What Loom knows the user's entries by.
    pub source: &'a str,
    /// The username on ListenBrainz.
    pub user: &'a str,
}

impl Sync<'_> {
    /// Sends the songs played on `day`, given from the oldest, and saves in
    /// the state that it was handled. A day without any has no entry. `end` is
    /// when the next day starts.
    pub fn send_plays(
        &self,
        day: NaiveDate,
        plays: &[Play],
        end: DateTime<Utc>,
        state: &mut State,
    ) -> Result<(), Error> {
        if let Some(newest) = plays.last() {
            let site = &self.config.listenbrainz.site;
            let sent = self.send(
                &format!("plays-{day}"),
                newest.at,
                &day::plays_text(plays),
                &listenbrainz::plays_page(site, self.user, end),
            )?;
            if !sent {
                state.refused.insert(day);
            }
        } else {
            tracing::info!(%day, "No songs played");
        }
        state.handled(day, plays.len());
        state.save(self.name)?;
        Ok(())
    }

    /// Sends the songs loved on `day`, given from the oldest, if there are
    /// more than were sent before, and saves in the state how many there are.
    pub fn send_loved(
        &self,
        day: NaiveDate,
        loved: &[Love],
        state: &mut State,
    ) -> Result<(), Error> {
        let known = state.loved.get(&day).copied().unwrap_or_default();
        let Some(newest) = loved.last().filter(|_| loved.len() > known) else {
            return Ok(());
        };
        let site = &self.config.listenbrainz.site;
        let sent = self.send(
            &format!("loved-{day}"),
            newest.at,
            &day::loved_text(loved),
            &listenbrainz::loved_page(site, self.user),
        )?;
        // One that was refused still has more than what's in the state, so it
        // goes again next time.
        if sent {
            state.loved.insert(day, loved.len());
            state.save(self.name)?;
        }
        Ok(())
    }

    /// Sends an entry, known by `id`. Returns whether Loom took it: refusing
    /// it isn't an error, since others may work; Loom not working is.
    fn send(
        &self,
        id: &str,
        at: DateTime<Utc>,
        content: &str,
        source_url: &str,
    ) -> Result<bool, Error> {
        let entry = loom_client::Entry {
            occurred_at: &at.to_rfc3339_opts(SecondsFormat::Secs, true),
            thread: &self.config.thread,
            content,
            attachments: &[],
            location: None,
            source_url: Some(source_url),
        };
        match self.loom.put(self.source, id, &entry) {
            Ok(true) => tracing::info!(id, "Sent a day"),
            Ok(false) => tracing::info!(id, "Sent a day again, replacing the one in Loom"),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id, %error, "Loom refused a day");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}
