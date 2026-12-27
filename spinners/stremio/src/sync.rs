//! Finding what was watched and sending it to Loom, keeping track of what is
//! left to send.

use std::io;

use chrono::{SecondsFormat, Utc};
use loom_client::{Entry, Loom};

use crate::{
    cinemeta::{self, Cinemeta},
    compare, knot,
    state::{State, Watch},
    stremio::{self, Kind, Playback, Title},
};

/// Why a check stopped. What was found is in the state, so the next one goes
/// on from there.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Loom(#[from] loom_client::Error),
    #[error(transparent)]
    Stremio(#[from] stremio::Error),
    #[error(transparent)]
    Cinemeta(#[from] cinemeta::Error),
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
            Self::Stremio(error) => matches!(error, stremio::Error::WrongKey),
            Self::Cinemeta(_) => false,
            Self::State(_) => true,
        }
    }
}

/// What was watched of `title` since it was noted in `state`, which isn't
/// changed. Fails if Cinemeta can't be asked for the episodes of a series.
pub fn find(
    title: &Title,
    state: &State,
    cinemeta: &Cinemeta,
) -> Result<Vec<Watch>, cinemeta::Error> {
    let now = &title.state;
    tracing::debug!(id = title.id, name = title.name, ?now, "A title changed");
    let seen = state.titles.get(&title.id);
    // One that Stremio didn't have at the last check may still be old, such
    // as from another account.
    if seen.is_none() && now.last_watched <= state.start {
        return Ok(Vec::new());
    }
    let nothing = Playback::default();
    let before = seen.map_or(&nothing, |seen| &seen.playback);

    let videos = match title.kind {
        Kind::Movie => {
            let again_at = seen.and_then(|seen| seen.again_at);
            if compare::movie(before, again_at, now) {
                vec![title.id.clone()]
            } else {
                Vec::new()
            }
        }
        Kind::Series => {
            let played = compare::played(before, now);
            if played == 0 {
                return Ok(Vec::new());
            }
            let list = cinemeta
                .info(title.kind, &title.id)?
                .map(|info| info.videos)
                .unwrap_or_default();
            let videos = compare::series(before, now, &list);
            if videos.len() < played {
                tracing::warn!(
                    id = title.id,
                    name = title.name,
                    played,
                    found = videos.len(),
                    "Can't tell all the episodes that were watched"
                );
            }
            videos
        }
        Kind::Other => Vec::new(),
    };

    let at = now.last_watched.unwrap_or_else(Utc::now);
    Ok(videos
        .into_iter()
        .map(|video| Watch {
            kind: title.kind,
            title: title.id.clone(),
            name: title.name.clone(),
            video,
            at,
        })
        .collect())
}

/// Where what was watched goes.
pub struct Destination<'a> {
    pub loom: &'a Loom,

    /// The spinner's, from `Loom::health`.
    pub source: &'a str,
    pub thread: &'a str,
}

impl Destination<'_> {
    /// Sends what is pending in the state of `name`, from the oldest, saving
    /// the state after each one. What Loom refuses, or Cinemeta can't answer
    /// about, stays pending without stopping the others.
    pub fn send_pending(
        &self,
        name: &str,
        state: &mut State,
        cinemeta: &Cinemeta,
    ) -> Result<(), Error> {
        for watch in state.pending.clone() {
            let info = match cinemeta.info(watch.kind, &watch.title) {
                Ok(info) => info,
                Err(error @ cinemeta::Error::Unreachable(_)) => return Err(error.into()),
                Err(error) => {
                    tracing::warn!(name = watch.name, %error, "Not sent; trying again later");
                    continue;
                }
            };
            let done = match knot::text(&watch, info.as_ref()) {
                Some(text) => self.send(&watch, &text)?,
                None => {
                    tracing::warn!(video = watch.video, "Left out, as it has no title");
                    true
                }
            };
            if done {
                state.pending.retain(|pending| *pending != watch);
                state.save(name)?;
            }
        }
        Ok(())
    }

    /// Sends an entry. Returns whether Loom took it: refusing it isn't an
    /// error, since others may work; Loom not working is.
    fn send(&self, watch: &Watch, content: &str) -> Result<bool, Error> {
        let id = knot::id(watch);
        let link = knot::link(watch);
        let entry = Entry {
            occurred_at: &watch.at.to_rfc3339_opts(SecondsFormat::Secs, true),
            thread: self.thread,
            content,
            attachments: &[],
            location: None,
            source_url: link.as_deref(),
        };
        match self.loom.put(self.source, &id, &entry) {
            Ok(_) => tracing::info!(id, name = watch.name, "Sent to Loom"),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id, name = watch.name, %error, "Loom refused it; trying again later");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}
