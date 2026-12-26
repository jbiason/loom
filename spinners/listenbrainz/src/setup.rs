//! The conversations in the terminal: the first run with a new name, and
//! starting again from another day.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use chrono::{NaiveDate, Utc};
use loom_client::terminal::{ask, ask_default, ask_loom};
use spinner_listenbrainz::{
    listenbrainz::{self, DEFAULT_API, DEFAULT_SITE, ListenBrainz},
    timezone::{self, Timezone},
};

use crate::{
    config::{self, Config, ListenBrainzConfig},
    state::{self, State},
};

/// Loom's API address when none is given.
const DEFAULT_LOOM: &str = "http://127.0.0.1:8081";

/// Asks for everything `name` needs, and saves it: how to log in to Loom and
/// to ListenBrainz, the timezone, what to bring, and the thread.
pub fn first_run(name: &str, api: Option<&str>) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let (loom, health) = ask_loom(api.unwrap_or(DEFAULT_LOOM));
    let listenbrainz = ask_listenbrainz();
    let timezone = ask_timezone(&health.timezone);
    let (plays, loved) = ask_what();
    let thread = ask_default("Thread", "Music");

    let config = Config {
        thread,
        plays,
        loved,
        timezone,
        loom,
        listenbrainz,
    };
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    Ok(config)
}

/// Makes `day` the next one to bring, and saves that in the state of `name`.
/// If days from there on were handled already, asks whether to go on first,
/// and returns `false` if not.
pub fn start_again(name: &str, day: NaiveDate, state: &mut State) -> Result<bool, String> {
    let today = Utc::now().with_timezone(&timezone::system()).date_naive();
    if day > today {
        return Err(format!("{day} is in the future"));
    }
    if state.reached(day) {
        println!("The days from {day} on that are already in Loom are sent again: changes");
        println!("made to them in Loom are lost, and the ones deleted there come back.");
        if !matches!(ask_default("Go on? (y/n)", "n").as_str(), "y" | "Y" | "yes") {
            return Ok(false);
        }
    }
    state.go_to(day);
    state
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    Ok(true)
}

/// Asks which ListenBrainz it is and for the user's token, until they work.
/// Only for the user's own instance, asks for the API's and the site's
/// addresses.
fn ask_listenbrainz() -> ListenBrainzConfig {
    loop {
        println!("Which ListenBrainz do you use?");
        println!("  (1) the default one, {DEFAULT_SITE}");
        println!("  (2) your own instance");
        let api = match ask_choice("ListenBrainz", 2, 1) {
            1 => DEFAULT_API.to_owned(),
            _ => ask_url("Its API's address", None),
        };
        if api.starts_with("http://") {
            println!("  Note: with http://, the token isn't encrypted on its way there.");
        }
        let settings = if api == DEFAULT_API {
            format!("{DEFAULT_SITE}/settings/")
        } else {
            "its settings page".to_owned()
        };
        loop {
            let token = ask(&format!("ListenBrainz token (from {settings}): "));
            match ListenBrainz::new(&api, &token).user() {
                Ok(user) => {
                    println!("  Connected, as {user:?}.");
                    let site = if api == DEFAULT_API {
                        DEFAULT_SITE.to_owned()
                    } else {
                        ask_url("Its site, for links", Some(&api))
                    };
                    return ListenBrainzConfig { token, api, site };
                }
                // The address is right, so only the token is asked again.
                Err(error @ listenbrainz::Error::WrongToken) => println!("  Error: {error}."),
                Err(error) => {
                    println!("  Error: {error}.");
                    break;
                }
            }
        }
    }
}

/// Asks for a web address, offering `default` if there's one, until it's
/// valid.
fn ask_url(question: &str, default: Option<&str>) -> String {
    loop {
        let answer = match default {
            Some(default) => ask_default(question, default),
            None => ask(&format!("{question}: ")),
        };
        match listenbrainz::parse_url(&answer) {
            Ok(url) => return url,
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks for the timezone, showing what Loom's (`loom`) and the system's are,
/// so that a wrong one is noticed.
fn ask_timezone(loom: &str) -> Timezone {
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
            Ok(_) => return timezone,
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
