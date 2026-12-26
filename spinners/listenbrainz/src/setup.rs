//! The conversation in the terminal of the first run with a new name.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;
use loom_client::terminal::{ask, ask_default, ask_loom};

use crate::{
    config::{self, Config, ListenBrainzConfig},
    listenbrainz::{self, DEFAULT_API, DEFAULT_SITE, ListenBrainz},
    state::{self, State},
    timezone::{self, Timezone},
};

/// Loom's API address when none is given.
const DEFAULT_LOOM: &str = "http://127.0.0.1:8081";

/// Asks for everything `name` needs, and saves it: how to log in to Loom,
/// the ListenBrainz user, the timezone, what to bring, the thread, and where
/// to start.
pub fn first_run(name: &str, api: Option<&str>) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let (loom, health) = ask_loom(api.unwrap_or(DEFAULT_LOOM));
    let listenbrainz = ask_listenbrainz();
    let (timezone, current) = ask_timezone(&health.timezone);
    let (plays, loved) = ask_what();
    let thread = ask_default("Thread", "Music");
    let start = ask_start(Utc::now().with_timezone(&current).date_naive());

    let config = Config {
        thread,
        plays,
        loved,
        timezone,
        loom,
        listenbrainz,
    };
    // The configuration goes last: once it's there, the first run is over.
    State { start }
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    Ok(config)
}

/// Asks for ListenBrainz's address and the username, until they work. With
/// another address than the official one, asks for the site's too.
fn ask_listenbrainz() -> ListenBrainzConfig {
    loop {
        let api = ask_url("ListenBrainz's API", DEFAULT_API);
        loop {
            let user = ask("ListenBrainz username: ");
            match ListenBrainz::new(&api, &user).play_count() {
                Ok(count) => {
                    println!("  Found {user}, with {count} plays.");
                    let site = if api == DEFAULT_API {
                        DEFAULT_SITE.to_owned()
                    } else {
                        ask_url("Its site, for links", &api)
                    };
                    return ListenBrainzConfig { user, api, site };
                }
                // The address is right, so only the username is asked again.
                Err(error @ listenbrainz::Error::UnknownUser(_)) => println!("  Error: {error}."),
                Err(error) => {
                    println!("  Error: {error}.");
                    break;
                }
            }
        }
    }
}

/// Asks for a web address, offering `default`, until it's one.
fn ask_url(question: &str, default: &str) -> String {
    loop {
        match listenbrainz::parse_url(&ask_default(question, default)) {
            Ok(url) => return url,
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks for the timezone, showing what Loom's (`loom`) and the system's are,
/// so that a wrong one is noticed. Returns it with what it stands for now.
fn ask_timezone(loom: &str) -> (Timezone, Tz) {
    println!("Where days start and end, by the timezone of:");
    println!("  (1) Loom, now {loom}");
    println!("  (2) this system, now {}", timezone::system().name());
    println!("  (3) another one");
    loop {
        let timezone = match ask_choice("Timezone", 3, 1) {
            1 => Timezone::Loom,
            2 => Timezone::System,
            _ => ask_named_timezone(),
        };
        match timezone.current(loom) {
            Ok(current) => return (timezone, current),
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks for a timezone's name until it's a known one.
fn ask_named_timezone() -> Timezone {
    loop {
        match timezone::parse(&ask("Its name (such as Europe/Berlin): ")) {
            Ok(timezone) => return Timezone::Named(timezone),
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks whether to bring the songs played, and the ones loved.
fn ask_what() -> (bool, bool) {
    match ask_choice("Bring: (1) songs played, (2) loved songs, (3) both", 3, 3) {
        1 => (true, false),
        2 => (false, true),
        _ => (true, true),
    }
}

/// Asks for the first day to bring; `None` for the whole history.
fn ask_start(today: NaiveDate) -> Option<NaiveDate> {
    match ask_choice(
        "Start from: (1) the whole history, (2) a date, (3) today",
        3,
        1,
    ) {
        1 => None,
        2 => loop {
            match parse_date(&ask("The date (such as 2026-12-01): "), today) {
                Ok(date) => return Some(date),
                Err(error) => println!("  Error: {error}."),
            }
        },
        _ => Some(today),
    }
}

/// A day to start from: a real one, and not after `today`.
fn parse_date(answer: &str, today: NaiveDate) -> Result<NaiveDate, String> {
    let date: NaiveDate = answer
        .parse()
        .map_err(|_| format!("{answer:?} isn't a date like {today}"))?;
    if date > today {
        return Err(format!("{date} is in the future"));
    }
    Ok(date)
}

/// Asks to choose between 1 and `last`, offering `default`, until it's one
/// of them.
fn ask_choice(question: &str, last: u8, default: u8) -> u8 {
    loop {
        match ask_default(question, &default.to_string()).parse() {
            Ok(choice) if (1..=last).contains(&choice) => return choice,
            _ => println!("  Error: answer a number from 1 to {last}."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        for answer in ["2026-12-26", "2005-01-31"] {
            assert_eq!(parse_date(answer, today).unwrap().to_string(), answer);
        }
        for answer in ["2026-12-27", "2026-02-30", "26/12/2026", "today", ""] {
            assert!(parse_date(answer, today).is_err(), "{answer}");
        }
    }
}
