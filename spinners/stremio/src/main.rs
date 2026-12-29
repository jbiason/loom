//! A spinner for Stremio: brings the movies and episodes a user watches into
//! Loom.
//!
//! Each account has a name ("stremio"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away. It keeps running, and checks for
//! something new from time to time.

mod cinemeta;
mod compare;
mod config;
mod knot;
mod setup;
mod state;
mod stremio;
mod sync;
mod watched;
mod youtube;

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
    cinemeta::Cinemeta,
    config::Config,
    state::{Lock, State},
    stremio::Stremio,
    sync::Destination,
    youtube::YouTube,
};

/// Brings the movies and episodes watched in Stremio into Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// A name for the account, such as "stremio". The first run with a new
    /// name asks for its settings.
    #[arg(value_parser = config::parse_name)]
    name: String,

    /// Loom's API address, instead of the configured one; `http://` is added
    /// if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR")]
    api: Option<String>,

    /// Log in to Stremio again, such as when it doesn't take the last login
    /// anymore.
    #[arg(long)]
    login: bool,

    /// How many minutes to wait between checks, instead of the configured
    /// ones.
    #[arg(long, value_name = "MINUTES")]
    interval: Option<NonZeroU32>,

    /// Check once and exit, instead of keeping running.
    #[arg(long)]
    once: bool,
}

/// Sets up the spinner if it's the first run, and brings what was watched to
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
    let stremio = Stremio::new();
    let config = match Config::load(&cli.name) {
        Ok(Some(mut config)) => {
            if cli.login {
                need_terminal("--login asks to open a link");
                setup::log_in_again(&cli.name, &mut config, &stremio)
                    .unwrap_or_else(|error| fail(&error));
            }
            config
        }
        Ok(None) => {
            need_terminal(&format!("{:?} has no configuration yet", cli.name));
            setup::first_run(&cli.name, cli.api.as_deref(), &stremio)
                .unwrap_or_else(|error| fail(&error))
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

    let cinemeta = Cinemeta::new();
    let youtube = YouTube::new();

    let interval = cli.interval.unwrap_or(config.interval);
    let mut started = false;

    loop {
        // Check both logins, and get when each title last changed.
        let Some(health) = or_wait(loom.health(), &cli, interval) else {
            continue;
        };
        let Some(changes) = or_wait(stremio.changes(&config.stremio.key), &cli, interval) else {
            continue;
        };
        let source = health.source.unwrap_or_default();
        if !started {
            started = true;
            tracing::info!(
                source,
                thread = config.thread,
                titles = changes.len(),
                interval,
                "Started"
            );
        }

        // Get the titles that changed since the last check.
        tracing::info!("Checking for watched titles");
        let changed = state.changed(&changes);
        let titles = if changed.is_empty() {
            Vec::new()
        } else {
            let titles = stremio.titles(&config.stremio.key, &changed);
            let Some(titles) = or_wait(titles, &cli, interval) else {
                continue;
            };
            titles
        };

        // Compare them with how they were, to find what was watched. The first
        // time, that's all of it, or nothing, as chosen in the first run.
        let first = state.start.is_none();
        if first {
            state.start = Some(Utc::now());
        }
        for title in titles {
            let Some(&changed) = changes.get(&title.id) else {
                continue;
            };
            let found = match sync::find(&title, &state, config.marked, &cinemeta) {
                Ok(found) => found,
                // Not noted, so the next check finds the same.
                Err(error) => {
                    tracing::warn!(name = title.name, %error, "Failed; trying again later");
                    continue;
                }
            };
            for watch in &found {
                tracing::debug!(name = watch.name, video = watch.video, at = %watch.at, "Watched");
            }
            state.note(title, changed, found);
        }

        // Save it before sending anything, so that stopping halfway loses
        // nothing and sends nothing twice.
        if or_wait(state.save(&cli.name), &cli, interval).is_none() {
            continue;
        }
        if first && !state.past {
            tracing::info!("Noted what was watched until now; what comes next will be brought");
        }

        // Send what was found, and what was left from before.
        let destination = Destination {
            loom: &loom,
            source: &source,
            thread: &config.thread,
        };
        let mut knots = 0;
        let sent = destination.send_pending(&cli.name, &mut state, &cinemeta, &youtube, &mut knots);
        if or_wait(sent, &cli, interval).is_none() {
            continue;
        }
        tracing::info!(knots, pending = state.pending.len(), "Up to date");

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
    match error {
        sync::Error::Loom(loom_client::Error::WrongToken) => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            config::path(name).display()
        ),
        sync::Error::Stremio(stremio::Error::WrongKey) => format!(
            "Stremio doesn't take the login of {name:?} anymore; run it in a terminal with \
             --login to log in again"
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
