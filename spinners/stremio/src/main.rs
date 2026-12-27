//! A spinner for Stremio: brings the movies and episodes a user watches into
//! Loom.
//!
//! Each account has a name ("stremio"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away.
//!
//! For now, it only reads what was watched, and shows it in the log with
//! `RUST_LOG=spinner_stremio=debug`.

mod cinemeta;
mod config;
mod setup;
mod stremio;
mod watched;

use std::{
    io::{self, IsTerminal},
    process,
};

use clap::Parser;
use loom_client::{
    Login, Loom,
    spinner::state::{self, Lock},
};
use tracing_subscriber::EnvFilter;

use crate::{
    cinemeta::Cinemeta,
    config::Config,
    stremio::{Kind, Stremio},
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
    let changes = stremio
        .changes(&config.stremio.key)
        .unwrap_or_else(|error| fail(&error.to_string()));
    tracing::info!(
        source = health.source.unwrap_or_default(),
        thread = config.thread,
        interval = config.interval,
        titles = changes.len(),
        "Connected"
    );

    // Get the titles, and what Cinemeta knows about the watched ones.
    let ids: Vec<&str> = changes.keys().map(String::as_str).collect();
    let titles = stremio
        .titles(&config.stremio.key, &ids)
        .unwrap_or_else(|error| fail(&error.to_string()));
    let cinemeta = Cinemeta::new();
    for title in &titles {
        if title.kind == Kind::Other || title.state.times_watched == 0 {
            continue;
        }
        let state = &title.state;
        tracing::debug!(
            id = title.id,
            name = title.name,
            last_watched = ?state.last_watched,
            times_watched = state.times_watched,
            flagged_watched = state.flagged_watched,
            time_watched = state.time_watched,
            overall_time_watched = state.overall_time_watched,
            time_offset = state.time_offset,
            duration = state.duration,
            video_id = state.video_id,
            watched = state.watched,
            "Read a title"
        );
        let info = match cinemeta.info(title.kind, &title.id) {
            Ok(Some(info)) => info,
            Ok(None) => {
                tracing::debug!(id = title.id, "Cinemeta doesn't know it");
                continue;
            }
            Err(error) => fail(&error.to_string()),
        };
        tracing::debug!(
            name = info.name,
            year = info.year,
            summary = info.description,
            episodes = info.videos.len(),
            "Got its information"
        );
        if title.kind == Kind::Series
            && let Some(watched) = &state.watched
        {
            match watched::episodes(watched, &info.videos) {
                Ok(episodes) => {
                    for episode in episodes {
                        tracing::debug!(?episode, "Watched");
                    }
                }
                Err(error) => tracing::warn!(id = title.id, %error, "Can't tell its episodes"),
            }
        }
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
