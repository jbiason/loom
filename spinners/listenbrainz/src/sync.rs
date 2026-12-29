//! Bringing days from ListenBrainz to Loom, keeping track of how far it got.

use std::io;

use chrono::{DateTime, Days, NaiveDate, SecondsFormat, Utc};
use chrono_tz::Tz;
use loom_client::{Loom, days};
use spinner_listenbrainz::{
    day::{self, Play},
    listenbrainz::{self, ListenBrainz},
};

use crate::{config::Config, state::State};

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

/// Both sides, for bringing days from one to the other.
pub struct Sync<'a> {
    /// The user's name in the command line.
    pub name: &'a str,
    pub config: &'a Config,
    pub loom: &'a Loom,

    /// What Loom knows the user's entries by.
    pub source: &'a str,
    pub listenbrainz: &'a ListenBrainz,

    /// The username on ListenBrainz.
    pub user: &'a str,
    pub timezone: Tz,

    /// The first and the last day to bring.
    pub start: NaiveDate,
    pub last: NaiveDate,
}

/// How many songs are in the days that can't be sent yet. What the
/// configuration leaves out is `None`.
pub struct Waiting {
    pub songs: Option<usize>,
    pub loved: Option<usize>,
}

impl Error {
    /// Whether it needs the user: trying again later wouldn't help.
    pub fn needs_user(&self) -> bool {
        match self {
            Self::Loom(error) => matches!(
                error,
                loom_client::Error::WrongToken | loom_client::Error::WrongAccount
            ),
            Self::ListenBrainz(error) => matches!(error, listenbrainz::Error::WrongToken),
            Self::State(_) => true,
        }
    }
}

impl Sync<'_> {
    /// Sends again the days whose plays Loom refused.
    pub fn send_refused(&self, state: &mut State) -> Result<(), Error> {
        for day in state.refused.clone() {
            self.send_plays(day, &self.plays(day, day)?, state)?;
        }
        Ok(())
    }

    /// Sends again the last days handled that have more plays than then.
    pub fn send_late(&self, state: &mut State) -> Result<(), Error> {
        let days = (state.plays.first_key_value()).zip(state.plays.last_key_value());
        let Some(((first, _), (last, _))) = days else {
            return Ok(());
        };
        let plays = self.plays(*first, *last)?;
        for (day, plays) in day::split(plays, self.timezone) {
            let late = (state.plays.get(&day)).is_some_and(|known| plays.len() > *known);
            if late {
                self.send_plays(day, &plays, state)?;
            }
        }
        Ok(())
    }

    /// Sends the days not handled yet, one by one from the oldest: whenever it
    /// stops, the next time goes on from there.
    pub fn send_new(&self, state: &mut State) -> Result<(), Error> {
        let first = state.last.map_or(self.start, |last| last + Days::new(1));
        for day in first.iter_days().take_while(|day| *day <= self.last) {
            self.send_plays(day, &self.plays(day, day)?, state)?;
        }
        Ok(())
    }

    /// Sends the days with more loved songs than the last time. That's any
    /// day, since they can arrive much later.
    pub fn send_loved(&self, state: &mut State) -> Result<(), Error> {
        let site = &self.config.listenbrainz.site;
        let from = days::start(self.start, self.timezone);
        let loved = self.listenbrainz.loved(self.user, from, site)?;
        for (day, loved) in day::split(loved, self.timezone).range(..=self.last) {
            let known = state.loved.get(day).copied().unwrap_or_default();
            let Some(newest) = loved.last().filter(|_| loved.len() > known) else {
                continue;
            };
            let sent = self.send(
                &format!("loved-{day}"),
                newest.at,
                &day::loved_text(loved),
                &listenbrainz::loved_page(site, self.user),
            )?;
            // One that was refused still has more than what's in the state, so
            // it goes again next time.
            if sent {
                state.loved.insert(*day, loved.len());
                state.save(self.name)?;
            }
        }
        Ok(())
    }

    /// Counts the songs played and loved after the last day to bring, which
    /// wait for their day to be over.
    pub fn waiting(&self) -> Result<Waiting, Error> {
        let from = days::start(self.last + Days::new(1), self.timezone);
        let mut waiting = Waiting {
            songs: None,
            loved: None,
        };
        if self.config.plays {
            let plays = self.listenbrainz.plays(self.user, from, Utc::now())?;
            waiting.songs = Some(day::without_repeats(plays).len());
        }
        if self.config.loved {
            let site = &self.config.listenbrainz.site;
            waiting.loved = Some(self.listenbrainz.loved(self.user, from, site)?.len());
        }
        Ok(waiting)
    }

    /// The songs played from the start of `first` to the end of `last`, each
    /// play once.
    fn plays(&self, first: NaiveDate, last: NaiveDate) -> Result<Vec<Play>, Error> {
        let from = days::start(first, self.timezone);
        let until = days::end(last, self.timezone);
        let plays = self.listenbrainz.plays(self.user, from, until)?;
        Ok(day::without_repeats(plays))
    }

    /// Sends the songs played on `day`, given from the oldest, and saves in
    /// the state that it was handled. A day without any has no entry.
    fn send_plays(&self, day: NaiveDate, plays: &[Play], state: &mut State) -> Result<(), Error> {
        let sent = if let Some(newest) = plays.last() {
            let site = &self.config.listenbrainz.site;
            self.send(
                &format!("plays-{day}"),
                newest.at,
                &day::plays_text(plays),
                &listenbrainz::plays_page(site, self.user, days::end(day, self.timezone)),
            )?
        } else {
            tracing::debug!(%day, "No songs played");
            true
        };
        if sent {
            state.refused.remove(&day);
        } else {
            state.refused.insert(day);
        }
        state.handled(day, plays.len());
        state.save(self.name)?;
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
                tracing::warn!(id, %error, "Loom refused a day; trying again later");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}
