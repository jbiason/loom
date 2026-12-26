//! Sending days to Loom, keeping track of how far it got.

use std::io;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use loom_client::Loom;

use crate::{
    config::Config,
    day::{self, Play},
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
    /// Sends the plays of `day`, given from the oldest, and saves in the state
    /// that it was handled. A day without plays has no entry. `end` is when
    /// the next day starts.
    ///
    /// Loom refusing it isn't an error, since other days may work; Loom not
    /// working is.
    pub fn send(
        &self,
        day: NaiveDate,
        plays: &[Play],
        end: DateTime<Utc>,
        state: &mut State,
    ) -> Result<(), Error> {
        if let Some(newest) = plays.last() {
            let site = &self.config.listenbrainz.site;
            let entry = loom_client::Entry {
                occurred_at: &newest.at.to_rfc3339_opts(SecondsFormat::Secs, true),
                thread: &self.config.thread,
                content: &day::text(plays),
                attachments: &[],
                location: None,
                source_url: Some(&listenbrainz::plays_page(site, self.user, end)),
            };
            let plays = plays.len();
            match self.loom.put(self.source, &format!("plays-{day}"), &entry) {
                Ok(true) => tracing::info!(%day, plays, "Sent a day"),
                Ok(false) => {
                    tracing::info!(%day, plays, "Sent a day again, replacing the one in Loom");
                }
                Err(error @ loom_client::Error::Refused { status, .. })
                    if !status.is_server_error() =>
                {
                    tracing::warn!(%day, plays, %error, "Loom refused a day");
                    state.refused.insert(day);
                }
                Err(error) => return Err(error.into()),
            }
        } else {
            tracing::info!(%day, "No songs played");
        }
        state.handled(day, plays.len());
        state.save(self.name)?;
        Ok(())
    }
}
