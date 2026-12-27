//! When days start and end, and writing a day's songs as an
//! entry.
//!
//! Nothing here uses the network, the disk or the clock, or is specific to
//! ListenBrainz.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
use loom_client::markdown;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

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
    /// When it happened.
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
        let song = song_key(play);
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

/// A song as an entry shows it.
struct Song<'a> {
    artist: &'a str,
    title: &'a str,
    url: Option<&'a str>,
}

/// The songs played on a day as Markdown: how many there are, then a list with
/// each one once (see `by_artist`).
pub fn plays_text(plays: &[Play]) -> String {
    let mut known = HashSet::new();
    let songs: Vec<_> = plays
        .iter()
        .filter(|play| known.insert(song_key(play)))
        .map(|play| Song {
            artist: &play.artist,
            title: &play.title,
            url: None,
        })
        .collect();
    let number = count(songs.len(), "song");
    let artists = by_artist(songs);
    let number_of_artists = count(artists.len(), "artist");
    format!(
        "Listened {number} of {number_of_artists}:{}",
        artists.concat()
    )
}

/// The songs loved on a day as Markdown: how many, then a list with them (see
/// `by_artist`).
pub fn loved_text(loved: &[Love]) -> String {
    let songs = loved.iter().map(|love| Song {
        artist: &love.artist,
        title: &love.title,
        url: love.url.as_deref(),
    });
    let artists = by_artist(songs.collect());
    format!("Loved {}:{}", count(loved.len(), "song"), artists.concat())
}

/// A line per artist with their songs, both in alphabetical order.
fn by_artist(songs: Vec<Song>) -> Vec<String> {
    let mut artists: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for song in songs {
        artists.entry(sort_key(song.artist)).or_default().push(song);
    }
    artists.into_values().map(artist_line).collect()
}

/// An artist's songs as an item of a Markdown list, on a line of its own. The
/// titles are links if the songs have pages. The artist's name is written as in
/// the first song given.
fn artist_line(mut songs: Vec<Song>) -> String {
    let name = |name: &str| markdown::escape(&markdown::collapse(name.trim()), Some('*'));
    let artist = name(songs[0].artist);
    songs.sort_by_cached_key(|song| sort_key(song.title));
    let titles: Vec<_> = songs
        .iter()
        .map(|song| match song.url {
            Some(url) => markdown::link(song.title.trim(), url),
            None => name(song.title),
        })
        .map(|title| format!("\"**{title}**\""))
        .collect();
    format!("\n- **{artist}**: {}", titles.join(", "))
}

/// `**1** song`, `**2** songs`.
fn count(number: usize, name: &str) -> String {
    match number {
        1 => format!("**1** {name}"),
        _ => format!("**{number}** {name}s"),
    }
}

/// What tells whether two names are the same: they may differ in case or
/// spaces.
fn key(name: &str) -> String {
    markdown::collapse(name.trim()).to_lowercase()
}

/// What a name is sorted by: accents don't count, unless they're the only
/// difference. Letters such as `ø` aren't accented ones for Unicode, so they
/// still come after `z`.
fn sort_key(name: &str) -> (String, String) {
    let key = key(name);
    let plain = key.nfd().filter(|c| !is_combining_mark(*c)).collect();
    (plain, key)
}

/// What tells whether two plays are of the same song.
fn song_key(play: &Play) -> (String, String) {
    (key(&play.artist), key(&play.title))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time, from RFC 3339.
    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// A day, from `YYYY-MM-DD`.
    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// A song played at `at`.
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
            play(at, "abba", "SOS"),
        ];
        assert_eq!(
            plays_text(&plays),
            "Listened **4** songs of **3** artists:\n\
             - **abba**: \"**SOS**\"\n\
             - **Röyksopp**: \"**Some Resolve**\", \"**Tell Him**\"\n\
             - **Sia**: \"**Solsbury Hill**\""
        );
        assert_eq!(
            plays_text(&plays[..1]),
            "Listened **1** song of **1** artist:\n- **Sia**: \"**Solsbury Hill**\""
        );
    }

    #[test]
    fn sorts_accented_names() {
        let at = "2026-12-25T12:00:00Z";
        let plays = [
            play(at, "ZZ Top", "Legs"),
            play(at, "Sé", "Zebra"),
            play(at, "Sé", "Água"),
            play(at, "Édith Piaf", "Milord"),
            // Not the same artist as the one with an accent.
            play(at, "Se", "Bis"),
            play(at, "Eels", "Fresh Feeling"),
        ];
        assert_eq!(
            plays_text(&plays),
            "Listened **6** songs of **5** artists:\n\
             - **Édith Piaf**: \"**Milord**\"\n\
             - **Eels**: \"**Fresh Feeling**\"\n\
             - **Se**: \"**Bis**\"\n\
             - **Sé**: \"**Água**\", \"**Zebra**\"\n\
             - **ZZ Top**: \"**Legs**\""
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
            "Listened **2** songs of **2** artists:\n\
             - **#**: \"**\\*Asterisk\\***\"\n\
             - **1. FC**: \"**\\_\\[x\\](y)\\_**\""
        );
    }

    /// A song loved at `at`, with its page if it has one.
    fn love(at: &str, artist: &str, title: &str, url: Option<&str>) -> Love {
        Love {
            at: time(at),
            artist: artist.to_owned(),
            title: title.to_owned(),
            url: url.map(str::to_owned),
        }
    }

    #[test]
    fn splits_days_where_they_start() {
        let loved = vec![
            love("2026-12-25T02:59:59Z", "Sia", "1", None),
            love("2026-12-25T03:00:00Z", "Sia", "2", None),
            love("2026-12-26T02:59:59Z", "Sia", "3", None),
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
            love(at, "A*B", "[One]", Some("https://a.example/1/")),
            love(at, "Sia", "Alive", None),
            love(at, "a*b", "2. Two", None),
        ];
        assert_eq!(
            loved_text(&loved),
            "Loved **3** songs:\n\
             - **A\\*B**: \"**2. Two**\", \"**[\\[One\\]](https://a.example/1/)**\"\n\
             - **Sia**: \"**Alive**\""
        );
        assert!(loved_text(&loved[..1]).starts_with("Loved **1** song:\n"));
    }
}
