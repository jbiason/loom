//! A spinner for ListenBrainz: brings the songs a user played and loved into
//! Loom, as one entry per day.
//!
//! Each user has a name ("listenbrainz"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away. It keeps running, and brings
//! each day some hours after it's over.

mod config;
mod setup;
mod state;
mod sync;

use std::{
    io::{self, IsTerminal},
    num::NonZeroU32,
    process, thread,
    time::Duration,
};

use chrono::{NaiveDate, Utc};
use clap::Parser;
use loom_client::{Login, Loom, days};
use spinner_listenbrainz::listenbrainz::{self, ListenBrainz};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    state::{Lock, State},
    sync::Sync,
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

    /// Start again from this day, such as 2026-12-01, instead of where it
    /// stopped.
    #[arg(long, value_name = "DAY")]
    from: Option<NaiveDate>,

    /// How many minutes to wait between checks, instead of the configured
    /// ones.
    #[arg(long, value_name = "MINUTES")]
    interval: Option<NonZeroU32>,

    /// Check once and exit, instead of keeping running.
    #[arg(long)]
    once: bool,
}

/// Sets up the spinner if it's the first run, and brings the songs to Loom, a
/// day at a time.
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
    let mut state = match State::load(&cli.name) {
        Ok(state) => state,
        Err(error) => fail(&format!(
            "failed to load {}: {error}",
            state::path(&cli.name).display()
        )),
    };

    // Start from another day, if asked to.
    if let Some(day) = cli.from {
        if state.reached(day) {
            need_terminal("--from asks before going back");
        }
        match setup::start_again(&cli.name, day, &mut state) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => fail(&error),
        }
    }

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
    let listenbrainz = ListenBrainz::new(&config.listenbrainz.api, &config.listenbrainz.token);

    let interval = cli.interval.unwrap_or(config.interval);
    let mut started = false;
    // The last day of the last check that worked.
    let mut checked = None;

    loop {
        // Check Loom's login, every time, since Loom shows when it last heard
        // from the spinner. Its timezone may have changed.
        let Some(health) = or_wait(loom.health(), &cli, interval) else {
            continue;
        };
        let timezone = config
            .timezone
            .current(&health.timezone)
            .unwrap_or_else(|error| fail(&error));

        // Check ListenBrainz's login, and get the username, which may have
        // changed too.
        let Some(user) = or_wait(listenbrainz.user(), &cli, interval) else {
            continue;
        };
        let source = health.source.unwrap_or_default();
        if !started {
            started = true;
            tracing::info!(
                user,
                source,
                thread = config.thread,
                timezone = timezone.name(),
                interval,
                "Started"
            );
        }

        // The first time, start from the last day that is over.
        tracing::info!("Checking for new songs");
        let last = days::last_ready(Utc::now(), timezone);
        let start = *state.start.get_or_insert(last);
        let sync = Sync {
            name: &cli.name,
            config: &config,
            loom: &loom,
            source: &source,
            listenbrainz: &listenbrainz,
            user: &user,
            timezone,
            start,
            last,
        };

        // If there's a new day, or the last check failed, send the days left
        // from before and the ones that gained plays, then the new ones, and
        // then the ones that gained loved songs.
        if checked != Some(last) {
            if or_wait(state.save(&cli.name), &cli, interval).is_none() {
                continue;
            }
            let mut sent = Ok(());
            if config.plays {
                sent = sync
                    .send_refused(&mut state)
                    .and_then(|()| sync.send_late(&mut state))
                    .and_then(|()| sync.send_new(&mut state));
            }
            if config.loved {
                sent = sent.and_then(|()| sync.send_loved(&mut state));
            }
            if or_wait(sent, &cli, interval).is_none() {
                continue;
            }
            checked = Some(last);
        }

        // Tell what is waiting for its day to be over.
        let Some(waiting) = or_wait(sync.waiting(), &cli, interval) else {
            continue;
        };
        tracing::info!(
            songs = waiting.songs,
            loved = waiting.loved,
            "Finished checking"
        );

        // Wait for the next check.
        if cli.once {
            break;
        }
        wait(interval);
    }
}

/// The value of a step that worked. If it didn't, waits for the next check
/// and returns `None`, to start over: Loom or ListenBrainz may be back by
/// then. Exits instead if the user has to do something, or with `--once`.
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

/// What to tell the user about an error: what to do, for a token that
/// stopped working.
fn message(error: &sync::Error, name: &str) -> String {
    match error {
        sync::Error::Loom(loom_client::Error::WrongToken) => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            config::path(name).display()
        ),
        sync::Error::ListenBrainz(listenbrainz::Error::WrongToken) => format!(
            "ListenBrainz doesn't take the token of {name:?} anymore; copy the new one from its \
             settings page to {}",
            config::path(name).display()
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
