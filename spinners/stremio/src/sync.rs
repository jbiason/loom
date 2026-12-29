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
    youtube::YouTube,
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
/// changed; with `marked`, also what was marked as watched by hand. Fails if
/// Cinemeta can't be asked for the episodes of a series.
pub fn find(
    title: &Title,
    state: &State,
    marked: bool,
    cinemeta: &Cinemeta,
) -> Result<Vec<Watch>, cinemeta::Error> {
    let now = &title.state;
    tracing::debug!(id = title.id, name = title.name, ?now, "A title changed");
    let seen = state.titles.get(&title.id);
    // In the first check, every title is from before it. Later, one that
    // Stremio didn't have at the last check may still be, such as from another
    // account.
    let past = seen.is_none() && now.last_watched <= state.start;
    if past && !state.past {
        return Ok(Vec::new());
    }
    let nothing = Playback::default();
    let before = seen.map_or(&nothing, |seen| &seen.playback);

    // With `again`, it's one more time than the last one known. If none is, it
    // was watched at least once.
    let watch = |video: String, at, again: bool| {
        let known = seen.and_then(|seen| seen.times.get(&video));
        Watch {
            kind: title.kind,
            title: title.id.clone(),
            name: title.name.clone(),
            times: if again { known.unwrap_or(&1) + 1 } else { 1 },
            video,
            at,
        }
    };
    let at = now.last_watched.unwrap_or_else(Utc::now);
    match title.kind {
        Kind::Movie => {
            let again_at = seen.and_then(|seen| seen.again_at);
            let id = title.id.clone();
            if compare::movie(before, again_at, now) {
                Ok(vec![watch(id, at, compare::movie_again(before))])
            } else if marked && compare::movie_marked(before, now) {
                Ok(vec![watch(id, at, false)])
            } else {
                Ok(Vec::new())
            }
        }
        Kind::Series => {
            let played = compare::played(before, now);
            let look_for_marked = marked && now.watched != before.watched;
            if played == 0 && !look_for_marked {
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
            let by_hand = if look_for_marked {
                if list.is_empty() {
                    tracing::warn!(
                        id = title.id,
                        name = title.name,
                        "Can't tell which episodes were marked by hand, if any"
                    );
                }
                compare::series_marked(before, now, &list, &videos)
            } else {
                Vec::new()
            };
            // The series' date isn't when they were marked: that was since the
            // last check, unless they're from before the first one.
            let marked_at = if past { at } else { Utc::now() };
            let videos = videos.into_iter().map(|video| {
                let again = compare::series_again(before, now, &list, &video);
                watch(video, at, again)
            });
            let by_hand = by_hand
                .into_iter()
                .map(|video| watch(video, marked_at, false));
            Ok(videos.chain(by_hand).collect())
        }
        Kind::Other => Ok(Vec::new()),
    }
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
    /// about, stays pending without stopping the others. So does a video whose
    /// channel YouTube can't answer about, even when it can't be reached: most
    /// titles don't need it. The ones Loom takes are added to `knots`.
    pub fn send_pending(
        &self,
        name: &str,
        state: &mut State,
        cinemeta: &Cinemeta,
        youtube: &YouTube,
        knots: &mut usize,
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
            let channel = match youtube.channel(&watch.title) {
                Ok(channel) => channel,
                Err(error) => {
                    tracing::warn!(name = watch.name, %error, "Not sent; trying again later");
                    continue;
                }
            };
            let done = match knot::text(&watch, info.as_ref(), channel.as_deref()) {
                Some(text) => {
                    let sent = self.send(&watch, &text)?;
                    *knots += usize::from(sent);
                    sent
                }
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
            Ok(_) => tracing::info!(id, name = watch.name, "Got"),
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

#[cfg(test)]
mod tests {
    use super::*;

    // Movies don't need anything from Cinemeta, so nothing here is sent.

    /// A movie last watched before `state`'s start, with these counters.
    fn movie(times_watched: u64, flagged_watched: u64) -> Title {
        Title {
            id: "tt1160419".to_owned(),
            name: "Dune".to_owned(),
            kind: Kind::Movie,
            state: Playback {
                last_watched: Some("2026-12-20T21:40:00Z".parse().unwrap()),
                times_watched,
                flagged_watched,
                overall_time_watched: 100 * flagged_watched,
                duration: 100,
                ..Playback::default()
            },
        }
    }

    /// The state after a first check that found nothing.
    fn state(past: bool) -> State {
        State {
            start: Some("2026-12-27T12:00:00Z".parse().unwrap()),
            past,
            ..State::default()
        }
    }

    #[test]
    fn brings_the_past_only_if_asked() {
        let cinemeta = Cinemeta::new();
        let found = find(&movie(1, 1), &state(false), false, &cinemeta).unwrap();
        assert_eq!(found, []);

        let mut state = state(true);
        let found = find(&movie(1, 1), &state, false, &cinemeta).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].video, "tt1160419");
        assert_eq!(Some(found[0].at), movie(1, 1).state.last_watched);

        // Once noted, it isn't found again.
        state.note(movie(1, 1), 5, found);
        let found = find(&movie(1, 1), &state, false, &cinemeta).unwrap();
        assert_eq!(found, []);
    }

    #[test]
    fn brings_what_was_marked_only_if_asked() {
        let cinemeta = Cinemeta::new();
        let mut state = state(false);
        state.note(movie(0, 0), 5, Vec::new());
        let found = |marked| find(&movie(1, 0), &state, marked, &cinemeta).unwrap();
        assert_eq!(found(false), []);
        assert_eq!(found(true).len(), 1);

        // Turning it on later doesn't bring what was marked until then.
        state.note(movie(1, 0), 6, Vec::new());
        let found = find(&movie(1, 0), &state, true, &cinemeta).unwrap();
        assert_eq!(found, []);
    }

    #[test]
    fn counts_the_times() {
        let cinemeta = Cinemeta::new();
        let mut state = state(true);
        let mut times = |played| {
            let mut movie = movie(1, 1);
            movie.state.overall_time_watched = played;
            let found = find(&movie, &state, false, &cinemeta).unwrap();
            let times: Vec<u32> = found.iter().map(|watch| watch.times).collect();
            state.note(movie, 5, found);
            times
        };
        assert_eq!(times(100), [1]);
        assert_eq!(times(150), [0; 0]);
        assert_eq!(times(200), [2]);
        assert_eq!(times(300), [3]);
    }
}
