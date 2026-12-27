//! A spinner for Steam: brings the games a user played, for how long, and the
//! achievements unlocked into Loom, as one entry per day.
//!
//! Each account has a name ("steam"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal (`setup`);
//! the next ones start right away.

mod config;
mod knot;
mod playtime;
mod setup;
mod state;
mod steam;
mod sync;

use std::{
    io::{self, IsTerminal},
    process,
};

use chrono::Utc;
use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    state::{Check, Lock, State},
    steam::Steam,
    sync::Sync,
};

/// Brings the games played on Steam into Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// A name for the account, such as "steam". The first run with a new name
    /// asks for its settings.
    #[arg(value_parser = config::parse_name)]
    name: String,

    /// Loom's API address, instead of the configured one; `http://` is added
    /// if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR")]
    api: Option<String>,
}

/// Sets up the spinner if it's the first run, notes what was played since the
/// last check, and sends the days that are over.
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

    // Held until the end: two processes would send the same things, and
    // overwrite each other's state.
    let _lock = match state::lock(&cli.name) {
        Ok(Lock::Held(file)) => file,
        Ok(Lock::Taken) => fail(&format!("{:?} is already running", cli.name)),
        Err(error) => fail(&format!("failed to lock {:?}: {error}", cli.name)),
    };

    // Without a configuration, this is the first run: ask for it.
    let config = match Config::load(&cli.name) {
        Ok(Some(config)) => config,
        Ok(None) => {
            need_terminal(&format!("{:?} has no configuration yet", cli.name));
            setup::first_run(&cli.name, cli.api.as_deref()).unwrap_or_else(|error| fail(&error))
        }
        Err(error) => fail(&format!(
            "failed to load {}: {error}",
            config::path(&cli.name).display()
        )),
    };

    let mut state = match State::load(&cli.name) {
        Ok(state) => state,
        Err(error) => fail(&format!(
            "failed to load {}: {error}",
            state::path(&cli.name).display()
        )),
    };

    // The command line and the environment win over the configuration. Said
    // in the log, since the configuration shows another address.
    let api = cli.api.as_deref().unwrap_or(&config.loom.url);
    if api != config.loom.url {
        tracing::info!(
            api,
            configured = config.loom.url,
            "Using another address for Loom than the configured one"
        );
    }
    let loom = Loom::new(api, Login::Token(config.loom.token.clone()));
    let steam = Steam::new(&config.steam.key);

    // Check both logins, and get which game is open now.
    let health = loom
        .health()
        .unwrap_or_else(|error| fail(&error.to_string()));
    let timezone = config
        .timezone
        .current(&health.timezone)
        .unwrap_or_else(|error| fail(&error));
    let user = match steam.user(config.steam.id) {
        Ok(Some(user)) => user,
        Ok(None) => fail(&format!(
            "Steam doesn't know the profile {}",
            config.steam.id
        )),
        Err(error) => fail(&error.to_string()),
    };
    let source = health.source.unwrap_or_default();
    tracing::info!(
        user = user.name,
        source,
        thread = config.thread,
        timezone = timezone.name(),
        ignored = config.ignore.len(),
        "Connected"
    );

    // Find what was played since the last check, and in which days. It's saved
    // before sending anything, so that stopping halfway loses nothing.
    let playtimes = steam
        .playtimes()
        .unwrap_or_else(|error| fail(&error.to_string()));
    let first = state.start.is_none();
    state.note(&Check {
        at: Utc::now(),
        playing: user.playing,
        playtimes: &playtimes,
        interval: config.interval,
        timezone,
    });
    state
        .save(&cli.name)
        .unwrap_or_else(|error| fail(&format!("failed to save the state: {error}")));
    if first {
        tracing::info!(
            games = playtimes.len(),
            "Noted how long each game was played; what you play from now on counts"
        );
    }

    // Send the days that are over.
    let sync = Sync {
        name: &cli.name,
        config: &config,
        loom: &loom,
        source: &source,
        steam: &steam,
        timezone,
    };
    sync.send_days(&mut state, Utc::now())
        .unwrap_or_else(|error| fail(&error.to_string()));
    tracing::info!(unsent = state.unsent.len(), "Up to date");

    // TODO: keep running, and check again from time to time.
}

/// Tells why the spinner can't go on, and exits.
fn fail(message: &str) -> ! {
    tracing::error!("{message}");
    process::exit(1);
}

/// Exits if there's no terminal to ask in (as when run as a service), with
/// `why` one is needed.
fn need_terminal(why: &str) {
    if !io::stdin().is_terminal() {
        fail(&format!("{why}; run it in a terminal"));
    }
}
