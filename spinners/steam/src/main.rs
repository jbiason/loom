//! A spinner for Steam: brings the games a user played, for how long, and the
//! achievements unlocked into Loom, as one entry per day.
//!
//! Each account has a name ("steam"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal (`setup`);
//! the next ones start right away. It keeps running, and checks what was played
//! from time to time.

mod config;
mod knot;
mod playtime;
mod setup;
mod state;
mod steam;
mod sync;

use std::{
    io::{self, IsTerminal},
    num::NonZeroU32,
    process, thread,
    time::Duration,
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

    /// How many minutes to wait between checks, instead of the configured
    /// ones.
    #[arg(long, value_name = "MINUTES")]
    interval: Option<NonZeroU32>,

    /// Check once and exit, instead of keeping running.
    #[arg(long)]
    once: bool,
}

/// Sets up the spinner if it's the first run, and brings what was played to
/// Loom.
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

    let interval = cli.interval.unwrap_or(config.interval);
    let mut started = false;

    loop {
        // Check both logins, and get which game is open now. Loom's timezone
        // may have changed.
        let Some(health) = or_wait(loom.health(), &cli, interval) else {
            continue;
        };
        let timezone = config
            .timezone
            .current(&health.timezone)
            .unwrap_or_else(|error| fail(&error));
        let Some(user) = or_wait(steam.user(config.steam.id), &cli, interval) else {
            continue;
        };
        let source = health.source.unwrap_or_default();
        if !started {
            started = true;
            tracing::info!(
                user = user.name,
                source,
                thread = config.thread,
                timezone = timezone.name(),
                ignored = config.ignore.len(),
                interval,
                "Started"
            );
        }

        // Find what was played since the last check, and in which days. It's
        // saved before sending anything, so that stopping halfway loses
        // nothing.
        tracing::info!("Checking for played games");
        let Some(playtimes) = or_wait(steam.playtimes(), &cli, interval) else {
            continue;
        };
        let first = state.start.is_none();
        state.note(&Check {
            at: Utc::now(),
            playing: user.playing,
            playtimes: &playtimes,
            interval,
            timezone,
        });
        if or_wait(state.save(&cli.name), &cli, interval).is_none() {
            continue;
        }
        if first {
            tracing::info!(
                games = playtimes.len(),
                "Noted how long each game was played; what you play from now on counts"
            );
        }

        // Send the days that are over, and the ones that changed since.
        let sync = Sync {
            name: &cli.name,
            config: &config,
            loom: &loom,
            source: &source,
            steam: &steam,
            timezone,
        };
        let mut knots = 0;
        let sent = sync.send_days(&mut state, Utc::now(), &mut knots);
        // Said even if it failed halfway, since some may have been sent.
        tracing::info!(knots, "Finished checking");
        if or_wait(sent, &cli, interval).is_none() {
            continue;
        }

        // Wait for the next check.
        if cli.once {
            break;
        }
        wait(interval);
    }
}

/// The value of a step that worked. If it didn't, waits for the next check
/// and returns `None`, to start over: what failed may be back by then. Exits
/// instead if the user has to do something, or with `--once`.
fn or_wait<T, E: Into<sync::Error>>(
    result: Result<T, E>,
    cli: &Cli,
    interval: NonZeroU32,
) -> Option<T> {
    let error = match result {
        Ok(value) => return Some(value),
        Err(error) => error.into(),
    };
    if cli.once || error.needs_user() {
        fail(&message(&error, &cli.name));
    }
    tracing::warn!(%error, minutes = interval, "Failed; trying again later");
    wait(interval);
    None
}

/// Sleeps until the next check.
fn wait(interval: NonZeroU32) {
    thread::sleep(Duration::from_secs(u64::from(interval.get()) * 60));
}

/// What to tell the user about an error: what to do, for a login that stopped
/// working.
fn message(error: &sync::Error, name: &str) -> String {
    let path = config::path(name);
    match error {
        sync::Error::Loom(loom_client::Error::WrongToken) => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            path.display()
        ),
        sync::Error::Steam(steam::Error::WrongKey) => format!(
            "Steam doesn't take the key of {name:?} anymore; make a new one at {}, and put it in {}",
            setup::KEY_PAGE,
            path.display()
        ),
        error => error.to_string(),
    }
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
