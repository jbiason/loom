//! A spinner for Stremio: brings the movies and episodes a user watches into
//! Loom.
//!
//! Each account has a name ("stremio"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away.
//!
//! For now, it only logs in to both sides.

mod config;
mod setup;
mod stremio;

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

use crate::{config::Config, stremio::Stremio};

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
