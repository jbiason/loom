//! When days start and end, and writing a day's songs as an
//! entry.
//!
//! Nothing here uses the network, the disk or the clock, or is specific to
//! ListenBrainz.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
};

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
use loom_client::markdown;

/// How long after a day is over it's sent, so that its last plays have time
/// to arrive.
const DELAY: TimeDelta = TimeDelta::hours(3);

/// How far apart two plays of the same song can be and still be the same play,
/// sent twice. That happens when the player and Last.fm both send it, some
/// seconds apart, or when Last.fm's history is imported again. Last.fm doesn't
/// count songs shorter than this, so two real plays are further apart.
const REPEAT: TimeDelta = TimeDelta::seconds(30);

/// A song played.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
    pub at: DateTime<Utc>,
    pub artist: String,
    pub title: String,
}

/// A song loved.
#[derive(Clone, Debug, PartialEq)]
pub struct Love {
    pub at: DateTime<Utc>,
    pub artist: String,
    pub title: String,
    /// The song's page, if it has one.
    pub url: Option<String>,
}

/// Something that happened at some time.
pub trait Timed {
    fn at(&self) -> DateTime<Utc>;
}

impl Timed for Play {
    fn at(&self) -> DateTime<Utc> {
        self.at
    }
}

impl Timed for Love {
    fn at(&self) -> DateTime<Utc> {
        self.at
    }
}

/// The newest day that can be sent at `now`.
pub fn last_ready(now: DateTime<Utc>, timezone: Tz) -> NaiveDate {
    let today = (now - DELAY).with_timezone(&timezone).date_naive();
    today - Days::new(1)
}

/// The first moment of `day`. Usually midnight, but where the clocks move
/// forward at midnight that hour is skipped, and the day starts later.
pub fn start(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    let midnight = day.and_time(NaiveTime::MIN);
    // More than a day, for the places that skipped a whole one by moving
    // across the date line.
    (0..48)
        .find_map(|hours| {
            let time = midnight + TimeDelta::hours(hours);
            timezone.from_local_datetime(&time).earliest()
        })
        .expect("no timezone ever skipped two days")
        .with_timezone(&Utc)
}

/// The end of `day`, which is when the next one starts.
pub fn end(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    start(day + Days::new(1), timezone)
}

/// The plays, given from the oldest, without the ones that were sent twice
/// (see `REPEAT`). The first of each stays.
pub fn without_repeats(mut plays: Vec<Play>) -> Vec<Play> {
    let mut last = HashMap::new();
    plays.retain(|play| {
        let song = (key(&play.artist), key(&play.title));
        let repeat = last.get(&song).is_some_and(|at| play.at - *at <= REPEAT);
        if !repeat {
            last.insert(song, play.at);
        }
        !repeat
    });
    plays
}

/// The songs of each day that has any, keeping their order.
pub fn split<T: Timed>(songs: Vec<T>, timezone: Tz) -> BTreeMap<NaiveDate, Vec<T>> {
    let mut days: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for song in songs {
        let day = song.at().with_timezone(&timezone).date_naive();
        days.entry(day).or_default().push(song);
    }
    days
}

/// The songs played on a day as Markdown: the totals, then a line per artist, from
/// the most played, with their songs in the same order.
pub fn plays_text(plays: &[Play]) -> String {
    let mut artists: Names<Names<()>> = Names::default();
    for play in plays {
        artists.add(&play.artist).add(&play.title);
    }
    let artists = artists.most_played();
    let mut text = format!(
        "{}, {}\n",
        count(plays.len(), "song"),
        count(artists.len(), "artist")
    );
    for artist in artists {
        let songs: Vec<_> = artist
            .inner
            .most_played()
            .into_iter()
            .map(|song| {
                let title = markdown::escape(&song.name, Some(' '));
                match song.plays {
                    1 => title,
                    plays => format!("{title} ×{plays}"),
                }
            })
            .collect();
        text.push_str(&format!(
            "\n{} ({}): {}",
            markdown::line(&artist.name),
            artist.plays,
            songs.join(", ")
        ));
    }
    text
}

/// The songs loved on a day as Markdown, with a line for each, in the order
/// given.
pub fn loved_text(loved: &[Love]) -> String {
    let mut text = format!("Loved {}\n", count(loved.len(), "song"));
    for love in loved {
        let title = match &love.url {
            Some(url) => markdown::link(&love.title, url),
            None => markdown::line(&love.title),
        };
        let artist = markdown::collapse(love.artist.trim());
        let artist = markdown::escape(&artist, Some(' '));
        text.push_str(&format!("\n{title}, by {artist}"));
    }
    text
}

/// `1 song`, `2 songs`.
fn count(number: usize, name: &str) -> String {
    match number {
        1 => format!("1 {name}"),
        _ => format!("{number} {name}s"),
    }
}

/// What tells whether two names are the same: they may differ in case or
/// spaces.
fn key(name: &str) -> String {
    markdown::collapse(name.trim()).to_lowercase()
}

/// Names and how many plays each has, with something else about each. They're
/// the same one if their `key` is.
#[derive(Default)]
struct Names<T>(BTreeMap<String, Name<T>>);

#[derive(Default)]
struct Name<T> {
    /// As it was first written.
    name: String,
    plays: usize,
    inner: T,
}

impl<T: Default> Names<T> {
    /// Counts a play for `name`.
    fn add(&mut self, name: &str) -> &mut T {
        let known = self.0.entry(key(name)).or_insert_with(|| Name {
            name: markdown::collapse(name.trim()),
            ..Name::default()
        });
        known.plays += 1;
        &mut known.inner
    }

    /// From the most played; the ones with as many plays, alphabetically.
    fn most_played(self) -> Vec<Name<T>> {
        let mut names: Vec<_> = self.0.into_values().collect();
        // Keeps the map's order, which is alphabetical, between equals.
        names.sort_by_key(|name| Reverse(name.plays));
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn play(at: &str, artist: &str, title: &str) -> Play {
        Play {
            at: time(at),
            artist: artist.to_owned(),
            title: title.to_owned(),
        }
    }

    #[test]
    fn waits_for_the_last_plays() {
        let ready = |now| last_ready(time(now), Tz::America__Sao_Paulo).to_string();
        // 02:59 and 03:00 there.
        assert_eq!(ready("2026-12-26T05:59:59Z"), "2026-12-24");
        assert_eq!(ready("2026-12-26T06:00:00Z"), "2026-12-25");
        assert_eq!(ready("2026-12-27T05:59:59Z"), "2026-12-25");
    }

    #[test]
    fn finds_where_days_start() {
        for (day, timezone, at) in [
            ("2026-12-26", Tz::UTC, "2026-12-26T00:00:00Z"),
            ("2026-12-26", Tz::America__Sao_Paulo, "2026-12-26T03:00:00Z"),
            // The clocks moved from 00:00 to 01:00.
            ("2018-11-04", Tz::America__Sao_Paulo, "2018-11-04T03:00:00Z"),
            // They moved from 00:00 back to 23:00 of the day before.
            ("2018-02-18", Tz::America__Sao_Paulo, "2018-02-18T03:00:00Z"),
            // They moved from 01:00 back to 00:00: the first one counts.
            ("2026-11-01", Tz::America__Havana, "2026-11-01T04:00:00Z"),
            // A day that didn't exist starts with the next one.
            ("2011-12-30", Tz::Pacific__Apia, "2011-12-30T10:00:00Z"),
            ("2011-12-31", Tz::Pacific__Apia, "2011-12-30T10:00:00Z"),
        ] {
            assert_eq!(start(date(day), timezone), time(at), "{day} {timezone}");
        }
    }

    #[test]
    fn writes_a_day() {
        let at = "2026-12-25T12:00:00Z";
        let plays = [
            play(at, "Sia", "Solsbury Hill"),
            play(at, "Röyksopp", "Tell Him"),
            play(at, "Röyksopp", "Some Resolve"),
            play(at, "RÖYKSOPP", "Some  resolve"),
            play(at, "Abba", "SOS"),
        ];
        assert_eq!(
            plays_text(&plays),
            "5 songs, 3 artists\n\n\
             Röyksopp (3): Some Resolve ×2, Tell Him\n\
             Abba (1): SOS\n\
             Sia (1): Solsbury Hill"
        );
        assert_eq!(
            plays_text(&plays[..1]),
            "1 song, 1 artist\n\nSia (1): Solsbury Hill"
        );
    }

    #[test]
    fn drops_repeated_plays() {
        let plays = vec![
            play("2026-12-25T12:00:00Z", "Sia", "Alive"),
            play("2026-12-25T12:00:00Z", "SIA", "Alive "),
            // Another song in between.
            play("2026-12-25T12:00:04Z", "Abba", "Alive"),
            play("2026-12-25T12:00:30Z", "Sia", "Alive"),
            // Counted from the one that stayed, not from the last repeat.
            play("2026-12-25T12:00:31Z", "Sia", "Alive"),
        ];
        let expected = [&plays[0], &plays[2], &plays[4]].map(Clone::clone);
        assert_eq!(without_repeats(plays), expected);
    }

    #[test]
    fn escapes_names() {
        let at = "2026-12-25T12:00:00Z";
        let plays = [play(at, "#", "*Asterisk*"), play(at, "1. FC", "_[x](y)_")];
        assert_eq!(
            plays_text(&plays),
            "2 songs, 2 artists\n\n\\# (1): \\*Asterisk\\*\n1\\. FC (1): \\_\\[x\\](y)\\_"
        );
    }

    fn love(at: &str, title: &str, url: Option<&str>) -> Love {
        Love {
            at: time(at),
            artist: "A*B".to_owned(),
            title: title.to_owned(),
            url: url.map(str::to_owned),
        }
    }

    #[test]
    fn splits_days_where_they_start() {
        let loved = vec![
            love("2026-12-25T02:59:59Z", "1", None),
            love("2026-12-25T03:00:00Z", "2", None),
            love("2026-12-26T02:59:59Z", "3", None),
        ];
        let days: Vec<_> = split(loved, Tz::America__Sao_Paulo)
            .into_iter()
            .map(|(day, loved)| (day, loved.len()))
            .collect();
        assert_eq!(days, [(date("2026-12-24"), 1), (date("2026-12-25"), 2)]);
    }

    #[test]
    fn writes_the_loved_songs() {
        let at = "2026-12-25T12:00:00Z";
        let loved = [
            love(at, "[One]", Some("https://a.example/1/")),
            love(at, "2. Two", None),
        ];
        assert_eq!(
            loved_text(&loved),
            "Loved 2 songs\n\n\
             [\\[One\\]](https://a.example/1/), by A\\*B\n\
             2\\. Two, by A\\*B"
        );
        assert!(loved_text(&loved[..1]).starts_with("Loved 1 song\n"));
    }
}
