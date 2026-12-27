//! A spinner for Stremio: brings the movies and episodes a user watches into
//! Loom.
//!
//! Each account has a name ("stremio"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away.
//!
//! For now, it checks once and exits.

mod cinemeta;
mod compare;
mod config;
mod knot;
mod setup;
mod state;
mod stremio;
mod sync;
mod watched;

use std::{
    io::{self, IsTerminal},
    process,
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
}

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
        Ok(Some(config)) => config,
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

    // Check both logins.
    let health = loom.health().unwrap_or_else(|error| {
        fail(&match error {
            loom_client::Error::WrongToken => format!(
                "Loom doesn't take the token of {:?} anymore; make a new one in Loom, in \
                 Settings > Spinners, and put it in {}",
                cli.name,
                config::path(&cli.name).display()
            ),
            error => error.to_string(),
        })
    });
    let source = health.source.unwrap_or_default();
    let changes = stremio
        .changes(&config.stremio.key)
        .unwrap_or_else(|error| fail(&error.to_string()));
    tracing::info!(
        source,
        thread = config.thread,
        interval = config.interval,
        titles = changes.len(),
        "Connected"
    );

    // Get the titles that changed since the last check.
    let changed = state.changed(&changes);
    let titles = if changed.is_empty() {
        Vec::new()
    } else {
        stremio
            .titles(&config.stremio.key, &changed)
            .unwrap_or_else(|error| fail(&error.to_string()))
    };

    // Compare them with how they were, to find what was watched. The first
    // time, there's nothing to compare with, so only note how they are.
    let first = state.start.is_none();
    if first {
        state.start = Some(Utc::now());
    }
    let cinemeta = Cinemeta::new();
    for title in titles {
        let Some(&changed) = changes.get(&title.id) else {
            continue;
        };
        let found = if first {
            Vec::new()
        } else {
            match sync::find(&title, &state, &cinemeta) {
                Ok(found) => found,
                // Not noted, so the next check finds the same.
                Err(error) => {
                    tracing::warn!(name = title.name, %error, "Failed; trying again later");
                    continue;
                }
            }
        };
        for watch in &found {
            tracing::info!(name = watch.name, video = watch.video, at = %watch.at, "Watched");
        }
        state.note(title, changed, found);
    }

    // Save it before sending anything, so that stopping halfway loses nothing
    // and sends nothing twice.
    if let Err(error) = state.save(&cli.name) {
        fail(&format!(
            "failed to save {}: {error}",
            state::path(&cli.name).display()
        ));
    }
    if first {
        tracing::info!("Noted what was watched until now; what comes next will be brought");
    }

    // Send what was found, and what was left from before.
    let destination = Destination {
        loom: &loom,
        source: &source,
        thread: &config.thread,
    };
    if let Err(error) = destination.send_pending(&cli.name, &mut state, &cinemeta) {
        fail(&error.to_string());
    }
    tracing::info!(pending = state.pending.len(), "Up to date");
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
