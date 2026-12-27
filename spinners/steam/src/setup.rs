//! The conversation in the terminal in the first run with a new name.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use std::collections::BTreeSet;

use loom_client::terminal::{ask, ask_default, ask_loom, ask_optional, ask_timezone};

use crate::{
    config::{self, Config, SteamConfig},
    steam::{Error, Game, Steam, parse_profile},
};

/// Loom's API address when none is given.
const DEFAULT_LOOM: &str = "http://127.0.0.1:8081";

/// Where users get their API key.
const KEY_PAGE: &str = "https://steamcommunity.com/dev/apikey";

/// Asks for everything `name` needs, and saves it: how to log in to Loom and
/// to Steam, the timezone, the games to leave out, and the thread.
pub fn first_run(name: &str, api: Option<&str>) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let (loom, health) = ask_loom(api.unwrap_or(DEFAULT_LOOM));
    let (steam, games) = ask_steam();
    let timezone = ask_timezone(&health.timezone);
    let ignore = ask_ignored(&games);
    let thread = ask_default("Thread", "Games");

    let config = Config {
        thread,
        interval: config::default_interval(),
        timezone,
        ignore,
        loom,
        steam,
    };
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    Ok(config)
}

/// Asks for the user's key and profile, until they work. Returns them with
/// the games played in the last two weeks.
fn ask_steam() -> (SteamConfig, Vec<Game>) {
    println!("Steam needs an API key of your own, which you can make at");
    println!("  {KEY_PAGE}");
    println!("It asks for a domain, which can be \"localhost\", and for the Steam mobile app.");
    loop {
        let key = ask("Steam API key: ");
        let steam = Steam::new(&key);
        loop {
            match ask_profile(&steam) {
                Ok(Some((id, games))) => return (SteamConfig { key, id }, games),
                Ok(None) => println!("  Error: Steam doesn't know that profile."),
                // Only this one is about the key.
                Err(error @ Error::WrongKey) => {
                    println!("  Error: {error}.");
                    break;
                }
                Err(error) => println!("  Error: {error}."),
            }
        }
    }
}

/// Asks for the user's profile once, and shows its name, so that a wrong one
/// is noticed. Returns its number and the games played in the last two weeks,
/// or `None` if there's no such profile.
fn ask_profile(steam: &Steam) -> Result<Option<(u64, Vec<Game>)>, Error> {
    let profile = loop {
        match parse_profile(&ask("Your Steam profile (its address, or its number): ")) {
            Ok(profile) => break profile,
            Err(error) => println!("  Error: {error}."),
        }
    };
    let Some(id) = steam.id(&profile)? else {
        return Ok(None);
    };
    let Some(user) = steam.user(id)? else {
        return Ok(None);
    };
    let games = steam.recent(id)?;
    println!("  Connected, as {:?}.", user.name);
    Ok(Some((id, games)))
}

/// Shows the games played in the last two weeks, and asks which ones to leave
/// out, until the answer makes sense.
fn ask_ignored(games: &[Game]) -> BTreeSet<u32> {
    if games.is_empty() {
        println!("Steam shows no games played in the last two weeks. To leave any out later,");
        println!("put their numbers in `ignore`, in the configuration.");
        return BTreeSet::new();
    }
    println!("Played in the last two weeks:");
    for (number, game) in (1..).zip(games) {
        match &game.name {
            Some(name) => println!("  ({number}) {name}"),
            None => println!("  ({number}) Game {}", game.id),
        }
    }
    loop {
        let question = "Leave any out? (numbers, separated by commas) [none]: ";
        let answer = ask_optional(question).unwrap_or_default();
        match chosen(&answer, games) {
            Ok(ignored) => return ignored,
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// The games that `answer` chooses, by their places in the list, counting
/// from 1.
fn chosen(answer: &str, games: &[Game]) -> Result<BTreeSet<u32>, String> {
    answer
        .split([',', ' '])
        .filter(|place| !place.is_empty())
        .map(|place| {
            let index = place
                .parse()
                .ok()
                .and_then(|place: usize| place.checked_sub(1));
            index
                .and_then(|index| games.get(index))
                .map(|game| game.id)
                .ok_or_else(|| format!("answer numbers from 1 to {}", games.len()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_games_by_their_places() {
        let games = [10, 20, 30].map(|id| Game { id, name: None });
        let chosen = |answer| chosen(answer, &games);
        assert_eq!(chosen(""), Ok([].into()));
        assert_eq!(chosen("2"), Ok([20].into()));
        assert_eq!(chosen("3, 1,3"), Ok([10, 30].into()));
        assert_eq!(chosen("1 2"), Ok([10, 20].into()));
        for answer in ["0", "4", "1,4", "none", "-1"] {
            assert!(chosen(answer).is_err(), "{answer}");
        }
    }
}
