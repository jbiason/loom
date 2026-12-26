//! A spinner for ListenBrainz: brings the songs a user played and loved into
//! Loom, as one entry per day.
//!
//! Each user has a name ("listenbrainz"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`).
//!
//! For now, it only works with `--once`.

mod config;
mod day;
mod listenbrainz;
mod setup;
mod state;
mod sync;
mod timezone;

use std::{
    io::{self, IsTerminal},
    process,
};

use chrono::{Days, Utc};
use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    listenbrainz::ListenBrainz,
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

    /// Check once and exit. Required, since it can't keep running yet.
    #[arg(long, required = true)]
    once: bool,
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

    let listenbrainz = ListenBrainz::new(&config.listenbrainz.api, &config.listenbrainz.token);

    // Check both logins, and get Loom's timezone and the username, which may
    // have changed.
    let health = loom
        .health()
        .unwrap_or_else(|error| fail(&message(&error.into(), &cli.name)));
    let user = listenbrainz
        .user()
        .unwrap_or_else(|error| fail(&message(&error.into(), &cli.name)));
    let source = health.source.unwrap_or_default();
    let timezone = config
        .timezone
        .current(&health.timezone)
        .unwrap_or_else(|error| fail(&error));
    tracing::info!(
        user,
        source,
        thread = config.thread,
        timezone = timezone.name(),
        "Started"
    );

    // Find the days to bring: from the last one that is over, the first time,
    // or from where it started then.
    let last = day::last_ready(Utc::now(), timezone);
    let start = *state.start.get_or_insert(last);
    if let Err(error) = state.save(&cli.name) {
        fail(&message(&error.into(), &cli.name));
    }
    let sync = Sync {
        name: &cli.name,
        config: &config,
        loom: &loom,
        source: &source,
        user: &user,
    };

    // Send the songs played on the days not handled yet, one by one from the
    // oldest: whenever this stops, the next run goes on from there.
    if config.plays {
        let first = state.last.map_or(start, |last| last + Days::new(1));
        if first > last {
            tracing::info!(%last, "No new day yet");
        }
        for day in first.iter_days().take_while(|day| *day <= last) {
            let from = day::start(day, timezone);
            let until = day::start(day + Days::new(1), timezone);
            let sent = listenbrainz
                .plays(&user, from, until)
                .map_err(sync::Error::from)
                .and_then(|plays| sync.send_plays(day, &plays, until, &mut state));
            if let Err(error) = sent {
                fail(&message(&error, &cli.name));
            }
        }
    }

    // Send the days with songs loved since the last time. That's any day,
    // since they can arrive much later.
    if config.loved {
        let from = day::start(start, timezone);
        let loved = listenbrainz
            .loved(&user, from, &config.listenbrainz.site)
            .unwrap_or_else(|error| fail(&message(&error.into(), &cli.name)));
        for (day, loved) in day::split(loved, timezone).range(..=last) {
            if let Err(error) = sync.send_loved(*day, loved, &mut state) {
                fail(&message(&error, &cli.name));
            }
        }
    }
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
