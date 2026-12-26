//! A spinner for ListenBrainz: brings the songs a user played and loved into
//! Loom, as one entry per day.
//!
//! Each user has a name ("listenbrainz"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`).
//!
//! It doesn't bring anything yet: for now, it only makes the configuration.

mod config;
mod listenbrainz;
mod setup;
mod state;
mod timezone;

use std::{
    io::{self, IsTerminal},
    process,
};

use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    state::{Lock, State},
};

/// Brings the songs played and loved on ListenBrainz into Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// A name for the account, such as "listenbrainz". The first run with a
    /// new name asks for its settings.
    #[arg(value_parser = config::parse_name)]
    name: String,

    /// Loom's API address, instead of the configured one; `http://` is added
    /// if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR")]
    api: Option<String>,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

    // Held until the end: two processes would send the same days, and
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
    let state = match State::load(&cli.name) {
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

    // Check Loom's login, and get its timezone, which may have changed.
    let health = loom
        .health()
        .unwrap_or_else(|error| fail(&error.to_string()));
    let timezone = config
        .timezone
        .current(&health.timezone)
        .unwrap_or_else(|error| fail(&error));
    tracing::info!(
        user = config.listenbrainz.user,
        source = health.source.unwrap_or_default(),
        thread = config.thread,
        plays = config.plays,
        loved = config.loved,
        timezone = timezone.name(),
        start = state.start.map(tracing::field::display),
        "Ready, but bringing songs isn't implemented yet"
    );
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
