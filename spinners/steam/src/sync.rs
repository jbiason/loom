//! Sending the days that are over to Loom, keeping the state up to date.

use std::{collections::BTreeMap, io};

use chrono::{DateTime, NaiveDate, SecondsFormat, TimeDelta, Utc};
use chrono_tz::Tz;
use loom_client::{Entry, Loom, days, reqwest::StatusCode};

use crate::{
    config::Config,
    knot::{self, Game},
    playtime::Part,
    state::State,
    steam::{self, Achievement, Steam},
};

/// How long to wait for achievements that Steam fails to tell, before sending
/// a day without them.
const PATIENCE: TimeDelta = TimeDelta::days(1);

/// Why a check stopped. What was sent before is in the state, so the next one
/// goes on from there.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Loom(#[from] loom_client::Error),
    #[error(transparent)]
    Steam(#[from] steam::Error),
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
            Self::Steam(error) => matches!(error, steam::Error::WrongKey),
            Self::State(_) => true,
        }
    }
}

/// Both sides, for bringing days from one to the other.
pub struct Sync<'a> {
    /// The account's name in the command line.
    pub name: &'a str,
    pub config: &'a Config,
    pub loom: &'a Loom,

    /// What Loom knows the account's entries by.
    pub source: &'a str,
    pub steam: &'a Steam,

    /// Where days start and end.
    pub timezone: Tz,
}

impl Sync<'_> {
    /// Sends the days that aren't in Loom yet and can be sent at `now`, from
    /// the oldest, saving the state after each one. One that Loom refuses, or
    /// whose achievements Steam fails to tell, waits without stopping the
    /// others. The ones Loom takes are added to `knots`.
    pub fn send_days(
        &self,
        state: &mut State,
        now: DateTime<Utc>,
        knots: &mut usize,
    ) -> Result<(), Error> {
        let last = days::last_ready(now, self.timezone);
        let ready: Vec<_> = state.unsent.range(..=last).copied().collect();
        for day in ready {
            let known = state.days.entry(day).or_default();
            let mut played = known.games.clone();
            played.retain(|id, _| !self.config.ignore.contains(id));
            let patient = known.failing.is_none_or(|since| now - since < PATIENCE);

            let sent = if played.is_empty() {
                tracing::debug!(%day, "Only had games to leave out");
                true
            } else {
                match self.games(day, &played, state.start, patient) {
                    Ok(games) => {
                        let sent = self.send(day, &played, &knot::text(games))?;
                        *knots += usize::from(sent);
                        sent
                    }
                    Err(error) if stops(&error) => return Err(error.into()),
                    Err(error) => {
                        tracing::warn!(%day, %error, "Not sent; trying again later");
                        known.failing.get_or_insert(now);
                        false
                    }
                }
            };
            if sent {
                known.failing = None;
                state.unsent.remove(&day);
            }
            state.save(self.name)?;
        }
        Ok(())
    }

    /// The games `played` in a day, with their names and the achievements
    /// unlocked in it since `start`. If it isn't `patient`, a game whose
    /// achievements Steam fails to tell goes without them.
    fn games(
        &self,
        day: NaiveDate,
        played: &BTreeMap<u32, Part>,
        start: Option<DateTime<Utc>>,
        patient: bool,
    ) -> Result<Vec<Game>, steam::Error> {
        let mut names = self.names(played)?;
        let mut games = Vec::new();
        for (&id, part) in played {
            let mut achievements = match self.steam.achievements(self.config.steam.id, id) {
                Ok(achievements) => achievements,
                Err(error) if patient || stops(&error) => return Err(error),
                Err(error) => {
                    tracing::warn!(game = id, %day, %error, "Sending it without achievements");
                    Vec::new()
                }
            };
            keep_day(&mut achievements, day, start, self.timezone);
            games.push(Game {
                name: names.remove(&id).unwrap_or_else(|| format!("Game {id}")),
                minutes: part.minutes,
                achievements,
            });
        }
        Ok(games)
    }

    /// The names of the games `played`, by their numbers, as far as Steam tells
    /// them. The ones played recently have all kinds of games, so the ones the
    /// user has are only asked for if some are missing.
    fn names(&self, played: &BTreeMap<u32, Part>) -> Result<BTreeMap<u32, String>, steam::Error> {
        let id = self.config.steam.id;
        let mut names = by_number(self.steam.recent(id)?);
        if played.keys().any(|game| !names.contains_key(game)) {
            names.extend(by_number(self.steam.owned(id)?));
        }
        Ok(names)
    }

    /// Sends the entry of a day. Returns whether Loom took it: refusing it isn't
    /// an error, since others may work; Loom not working is.
    fn send(
        &self,
        day: NaiveDate,
        played: &BTreeMap<u32, Part>,
        content: &str,
    ) -> Result<bool, Error> {
        let id = knot::id(day);
        let at = moment(day, played, self.timezone);
        let entry = Entry {
            occurred_at: &at.to_rfc3339_opts(SecondsFormat::Secs, true),
            thread: &self.config.thread,
            content,
            attachments: &[],
            location: None,
            source_url: Some(&knot::link(self.config.steam.id)),
        };
        match self.loom.put(self.source, &id, &entry) {
            Ok(_) => tracing::debug!(id, games = played.len(), "Sent to Loom"),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id, %error, "Loom refused it; trying again later");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}

/// Whether an error means that Steam wouldn't answer about other games either.
fn stops(error: &steam::Error) -> bool {
    match error {
        steam::Error::Unreachable(_) | steam::Error::WrongKey => true,
        steam::Error::Refused(status) => *status == StatusCode::TOO_MANY_REQUESTS,
        steam::Error::NoProfile | steam::Error::NoPlaytimes | steam::Error::Unreadable(_) => false,
    }
}

/// The names of games, by their numbers.
fn by_number(games: Vec<steam::Game>) -> BTreeMap<u32, String> {
    let names = games
        .into_iter()
        .filter_map(|game| Some((game.id, game.name?)));
    names.collect()
}

/// Leaves only the achievements unlocked in `day`, and not before `start`.
fn keep_day(
    achievements: &mut Vec<Achievement>,
    day: NaiveDate,
    start: Option<DateTime<Utc>>,
    timezone: Tz,
) {
    let from = start.unwrap_or_default().max(days::start(day, timezone));
    let until = days::end(day, timezone);
    achievements.retain(|one| (from..until).contains(&one.at));
}

/// When the last game `played` in a day was closed. If that was after midnight,
/// it's the last second of the day, so that Loom shows it there.
fn moment(day: NaiveDate, played: &BTreeMap<u32, Part>, timezone: Tz) -> DateTime<Utc> {
    let last = days::end(day, timezone) - TimeDelta::seconds(1);
    let closed = played.values().map(|part| part.until).max();
    closed.unwrap_or(last).min(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time, from RFC 3339.
    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// The 23rd of December.
    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 23).unwrap()
    }

    #[test]
    fn keeps_the_achievements_of_the_day() {
        let kept = |start: Option<&str>| {
            let times = [
                "2026-12-23T02:59:59Z",
                "2026-12-23T03:00:00Z",
                "2026-12-24T02:59:59Z",
                "2026-12-24T03:00:00Z",
            ];
            let mut achievements = times
                .map(|at| Achievement {
                    name: at.to_owned(),
                    description: None,
                    at: time(at),
                })
                .to_vec();
            let timezone = Tz::America__Sao_Paulo;
            keep_day(&mut achievements, day(), start.map(time), timezone);
            achievements
                .into_iter()
                .map(|one| one.name)
                .collect::<Vec<_>>()
        };
        let both = ["2026-12-23T03:00:00Z", "2026-12-24T02:59:59Z"];
        assert_eq!(kept(None), both);
        assert_eq!(kept(Some("2026-12-01T00:00:00Z")), both);
        assert_eq!(kept(Some("2026-12-23T12:00:00Z")), both[1..]);
    }

    #[test]
    fn stays_in_the_day() {
        let at = |times: &[&str]| {
            let parts = times.iter().map(|until| Part {
                minutes: 1,
                until: time(until),
            });
            moment(day(), &(1..).zip(parts).collect(), Tz::UTC)
        };
        assert_eq!(
            at(&["2026-12-23T21:00:00Z", "2026-12-23T12:00:00Z"]),
            time("2026-12-23T21:00:00Z")
        );
        assert_eq!(
            at(&["2026-12-23T21:00:00Z", "2026-12-24T00:00:00Z"]),
            time("2026-12-23T23:59:59Z")
        );
    }
}
