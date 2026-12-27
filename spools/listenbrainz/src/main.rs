//! A spool for ListenBrainz: imports the songs played in a ListenBrainz
//! export into Loom, through Loom's API, once.
//!
//! The export, unzipped, has the username in `user.json`, and the plays in
//! `listens/<year>/<month>.jsonl`, one per line. The spool asks for the
//! password, and for the thread to import into if it isn't given, then sends one entry per day, the
//! same one the spinner would make, with the same id, and the same source if
//! the spinner is named "ListenBrainz" in Loom: a day that both of them send,
//! or that is imported again, is replaced instead of added twice.
//!
//! Loved songs are left out: the export only has their ids, not their names.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process,
};

use chrono::{DateTime, NaiveDate, SecondsFormat};
use chrono_tz::Tz;
use clap::{Parser, builder::NonEmptyStringValueParser};
use loom_client::{
    Login, Loom, days,
    terminal::{ask_default, ask_password},
    timezone,
};
use serde::{Deserialize, de::DeserializeOwned};
use spinner_listenbrainz::{
    day::{self, Play},
    listenbrainz::{self, DEFAULT_SITE},
};
use tracing_subscriber::EnvFilter;

/// The `source` the entries are sent with: the one of a spinner named
/// "ListenBrainz" in Loom, so that both know a day by the same source and id.
const SOURCE: &str = "listenbrainz";

/// Imports the songs played in a ListenBrainz export into Loom, as one knot
/// per day.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Loom's API address; `http://` is added if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR", default_value = "http://127.0.0.1:8081")]
    api: String,

    /// The Loom account's username.
    #[arg(long)]
    user: String,

    /// The thread to import into, created if it doesn't exist. If it isn't
    /// given, the spool asks for it.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    thread: Option<String>,

    /// The first day to import, such as 2013-09-01.
    #[arg(long, value_name = "DAY")]
    from: Option<NaiveDate>,

    /// The last day to import. The last one in the export is never imported,
    /// since it may be incomplete.
    #[arg(long, value_name = "DAY")]
    until: Option<NaiveDate>,

    /// The folder with the unzipped export, which has `user.json` in it.
    export: PathBuf,
}

/// The export's `user.json`.
#[derive(Deserialize)]
struct User {
    username: String,
}

/// A play in the export: only what the spool uses.
#[derive(Deserialize)]
struct Listen {
    /// In seconds since 1970, written with decimals (`1147265736.0`).
    listened_at: f64,
    recording_msid: String,
    track_metadata: Track,
}

/// The names as the player sent them.
#[derive(Deserialize)]
struct Track {
    artist_name: String,
    track_name: String,
}

/// Imports the songs played, from an export of ListenBrainz.
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();
    let cli = Cli::parse();

    // Read the export, before asking anything.
    let (user, plays) = read_export(&cli.export).unwrap_or_else(|error| {
        tracing::error!(%error, "Failed to read the export");
        process::exit(1);
    });

    // Log in to Loom.
    let login = Login::Account {
        user: cli.user,
        password: ask_password("Password: "),
    };
    let thread = (cli.thread).unwrap_or_else(|| ask_default("Thread", "Music"));
    let loom = Loom::new(&cli.api, login);
    let health = loom.health().unwrap_or_else(|error| {
        tracing::error!(%error, "Failed to log in to Loom");
        process::exit(1);
    });

    // Make the days, by Loom's timezone.
    let timezone = timezone::parse(&health.timezone).unwrap_or_else(|error| {
        tracing::error!(%error, "Failed to use Loom's timezone");
        process::exit(1);
    });
    let records = plays.len();
    let plays = day::without_repeats(plays);
    tracing::info!(
        user,
        plays = plays.len(),
        repeated = records - plays.len(),
        "Read the export"
    );
    let days = complete_days(plays, timezone, cli.from, cli.until);
    let (Some((first, _)), Some((last, _))) = (days.first_key_value(), days.last_key_value())
    else {
        tracing::error!("There are no complete days to import");
        process::exit(1);
    };

    // Send them.
    tracing::info!(
        days = days.len(),
        %first,
        %last,
        plays = days.values().map(Vec::len).sum::<usize>(),
        thread,
        timezone = timezone.name(),
        "Importing"
    );
    let (mut created, mut replaced) = (0, 0);
    let mut failed = Vec::new();
    for (day, plays) in &days {
        match send(&loom, &user, &thread, timezone, *day, plays) {
            Ok(true) => {
                tracing::info!(%day, "Sent a day");
                created += 1;
            }
            Ok(false) => {
                tracing::info!(%day, "Sent a day again, replacing the one in Loom");
                replaced += 1;
            }
            Err(error) => {
                tracing::warn!(%day, %error, "Failed to import a day");
                failed.push((day, error));
            }
        }
    }

    // Tell how it went.
    tracing::info!(created, replaced, failed = failed.len(), "Done");
    for (day, error) in &failed {
        println!("failed: {day}: {error}");
    }
    if !failed.is_empty() {
        process::exit(2);
    }
}

/// The username and all the plays in the export at `folder`, from the oldest.
/// A line that can't be read is an error, not left out: it's a file cut short,
/// or a format the spool doesn't know.
fn read_export(folder: &Path) -> Result<(String, Vec<Play>), String> {
    if folder.is_file() {
        return Err(format!(
            "{} is a file; unzip the export, and give its folder",
            folder.display()
        ));
    }
    let path = folder.join("user.json");
    let User { username } = parse(&read(&path)?).map_err(|error| in_file(&path, &error))?;

    let mut listens: Vec<Listen> = Vec::new();
    for year in list(&folder.join("listens"))? {
        for path in list(&year)? {
            for (number, line) in read(&path)?.lines().enumerate() {
                let listen = parse(line)
                    .map_err(|error| format!("{}, line {}: {error}", path.display(), number + 1))?;
                listens.push(listen);
            }
        }
    }
    Ok((username, in_order(listens)))
}

/// The plays from the oldest; the ones of the same second in the spinner's
/// order, by id.
fn in_order(mut listens: Vec<Listen>) -> Vec<Play> {
    listens.sort_by(|a, b| {
        (a.listened_at.total_cmp(&b.listened_at))
            .then_with(|| a.recording_msid.cmp(&b.recording_msid))
    });
    let plays = listens.into_iter().filter_map(|listen| {
        Some(Play {
            at: DateTime::from_timestamp(listen.listened_at as i64, 0)?,
            artist: listen.track_metadata.artist_name,
            title: listen.track_metadata.track_name,
        })
    });
    plays.collect()
}

/// The plays of each day between `from` and `until`, without the last day of
/// the export, which wasn't over when it was made.
fn complete_days(
    plays: Vec<Play>,
    timezone: Tz,
    from: Option<NaiveDate>,
    until: Option<NaiveDate>,
) -> BTreeMap<NaiveDate, Vec<Play>> {
    let mut days = day::split(plays, timezone);
    days.pop_last();
    days.retain(|day, _| {
        from.is_none_or(|from| *day >= from) && until.is_none_or(|until| *day <= until)
    });
    days
}

/// Sends the songs played on `day`, as the spinner does. Returns whether the
/// entry is new.
fn send(
    loom: &Loom,
    user: &str,
    thread: &str,
    timezone: Tz,
    day: NaiveDate,
    plays: &[Play],
) -> Result<bool, loom_client::Error> {
    let newest = plays.last().expect("only days with plays are sent");
    let entry = loom_client::Entry {
        occurred_at: &newest.at.to_rfc3339_opts(SecondsFormat::Secs, true),
        thread,
        content: &day::plays_text(plays),
        attachments: &[],
        location: None,
        source_url: Some(&listenbrainz::plays_page(
            DEFAULT_SITE,
            user,
            days::end(day, timezone),
        )),
    };
    loom.put(SOURCE, &format!("plays-{day}"), &entry)
}

/// What's in a folder.
fn list(folder: &Path) -> Result<Vec<PathBuf>, String> {
    fs::read_dir(folder)
        .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
        .map_err(|error| in_file(folder, &error.to_string()))
}

/// Reads a file. If it can't, the error tells which one it is.
fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| in_file(path, &error.to_string()))
}

/// Reads JSON.
fn parse<T: DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|error| error.to_string())
}

/// An error's message, with the file it's about.
fn in_file(path: &Path, error: &str) -> String {
    format!("{}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A song by Sia, as it's in the export.
    fn listen(at: &str, id: &str, title: &str) -> Listen {
        parse(&format!(
            r#"{{"inserted_at": 1, "listened_at": {at}, "recording_msid": "{id}",
                "track_metadata": {{"track_name": "{title}", "artist_name": "Sia",
                "additional_info": {{}}, "mbid_mapping": null}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn reads_plays_in_order() {
        let plays = in_order(vec![
            listen("1147265973.0", "b", "3"),
            listen("1147265973.0", "a", "2"),
            listen("1147265736.0", "c", "1"),
        ]);
        let titles: Vec<_> = plays.iter().map(|play| play.title.as_str()).collect();
        assert_eq!(titles, ["1", "2", "3"]);
        assert_eq!(plays[0].at.to_rfc3339(), "2006-05-10T12:55:36+00:00");
    }

    #[test]
    fn leaves_out_the_last_day() {
        let date = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let play = |day: u32| Play {
            at: format!("2026-12-{day}T12:00:00Z").parse().unwrap(),
            artist: "Sia".to_owned(),
            title: "Alive".to_owned(),
        };
        let days = |from, until| -> Vec<_> {
            let plays = (10..=14).map(play).collect();
            complete_days(plays, Tz::UTC, from, until)
                .into_keys()
                .collect()
        };
        assert_eq!(days(None, None), [10, 11, 12, 13].map(date));
        assert_eq!(days(Some(date(11)), Some(date(12))), [11, 12].map(date));
        assert_eq!(days(Some(date(13)), Some(date(20))), [13].map(date));
        assert!(days(Some(date(14)), None).is_empty());
    }
}
