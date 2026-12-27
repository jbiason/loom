//! The conversations in the terminal: the first run with a new name, and
//! logging in to Stremio again.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use std::{
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};

use loom_client::terminal::{ask_default, ask_loom, ask_optional};

use crate::{
    config::{self, Config, StremioConfig},
    state::{self, State},
    stremio::{Error, Link, Stremio},
};

/// Loom's API address when none is given.
const DEFAULT_LOOM: &str = "http://127.0.0.1:8081";

/// The time between asking whether the user approved a link.
const ASK_EVERY: Duration = Duration::from_secs(3);

/// How long to wait for a link to be approved. Stremio doesn't tell when one
/// expired, so another one is made after this.
const LINK_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Asks for everything `name` needs, and saves it: how to log in to Loom and
/// to Stremio, the thread, and whether to bring what was watched already and
/// what's marked by hand.
pub fn first_run(name: &str, api: Option<&str>, stremio: &Stremio) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let (loom, _) = ask_loom(api.unwrap_or(DEFAULT_LOOM));
    let key = log_in(stremio);
    let thread = ask_default("Thread", "Watched");
    let state = State {
        past: ask_past(),
        ..State::default()
    };
    let marked = ask_yes("Bring what you mark as watched by hand too?", "n");

    let config = Config {
        thread,
        interval: config::default_interval(),
        marked,
        loom,
        stremio: StremioConfig { key },
    };
    // The configuration goes last: once it's there, the first run is over.
    state
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    save(name, &config)?;
    Ok(config)
}

/// Asks whether to bring what was watched before the first run too.
fn ask_past() -> bool {
    println!("Stremio only knows when you last watched each series, so all the episodes you");
    println!("already watched of one would get that date.");
    ask_yes("Bring what you already watched?", "y")
}

/// Asks a yes or no question, offering `default` ("y" or "n"). Anything but a
/// yes is a no.
fn ask_yes(question: &str, default: &str) -> bool {
    let answer = ask_default(&format!("{question} (y/n)"), default);
    matches!(answer.as_str(), "y" | "Y" | "yes")
}

/// Gets a new key from Stremio, and saves it in the configuration of `name`.
pub fn log_in_again(name: &str, config: &mut Config, stremio: &Stremio) -> Result<(), String> {
    println!("Logging in to Stremio again, for {name:?}. For another account, use another name.");
    config.stremio.key = log_in(stremio);
    save(name, config)
}

/// Saves the configuration of `name`, and tells where it is.
fn save(name: &str, config: &Config) -> Result<(), String> {
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    Ok(())
}

/// Shows links to log in to Stremio with, until the user approves one, and
/// returns the account's key.
fn log_in(stremio: &Stremio) -> String {
    loop {
        match try_link(stremio) {
            Ok(Some(key)) => return key,
            Ok(None) => println!("  It wasn't approved in time; here is another one."),
            Err(error) => {
                println!("  Error: {error}.");
                ask_optional("Press Enter to try again: ");
            }
        }
    }
}

/// Shows a new link and waits for the user to approve it. Returns `None` if
/// it takes too long.
fn try_link(stremio: &Stremio) -> Result<Option<String>, Error> {
    let Link { link, code } = stremio.link()?;
    println!("Open this address in a browser, and log in to Stremio:");
    println!("  {link}");
    print!("Waiting...");
    let _ = io::stdout().flush();

    let key = wait_for_key(stremio, &code);
    // Ends the line of "Waiting...".
    println!();
    let Some(key) = key? else {
        return Ok(None);
    };

    // Try the key, as it's not certain what the link gave.
    let titles = stremio.changes(&key)?.len();
    println!("  Connected; Stremio knows {titles} titles you opened or added.");
    Ok(Some(key))
}

/// Asks for the key of `code` until the user approves it, or it takes too
/// long.
fn wait_for_key(stremio: &Stremio, code: &str) -> Result<Option<String>, Error> {
    let start = Instant::now();
    while start.elapsed() < LINK_TIMEOUT {
        thread::sleep(ASK_EVERY);
        match stremio.key(code) {
            Ok(None) => {}
            // The link still works after a failure of the network.
            Err(error @ Error::Unreachable(_)) => tracing::debug!(%error, "Asking again"),
            answer => return answer,
        }
    }
    Ok(None)
}
