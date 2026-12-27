//! A spinner for email: brings the emails the user sends to themselves into
//! Loom, each to the thread that its address, subject or folder tells.
//!
//! Each mailbox has a name ("personal"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away. The commands (`commands`) change
//! the configuration, also while the spinner is running.

mod cli;
mod commands;
mod config;
mod email;
mod filter;
mod folder_name;
mod mailbox;
mod setup;
mod state;
mod sync;
mod tls;

use std::{
    io::{self, IsTerminal},
    process,
};

use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    cli::{Cli, Command, FilterCommand, SenderCommand},
    mailbox::Mailbox,
    state::{Lock, State},
    sync::{Counts, Sync},
};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

    let name = &cli.name;
    let done = match &cli.command {
        None => start_listening(name, cli.api.as_deref(), cli.once),
        Some(Command::Filter(action)) => match action {
            FilterCommand::List => commands::filter_list(name),
            FilterCommand::Add(filter) => commands::filter_add(name, filter),
            FilterCommand::Remove { filter } => commands::filter_remove(name, filter),
            FilterCommand::Test => commands::filter_test(name),
        },
        Some(Command::Sender(action)) => match action {
            SenderCommand::List => commands::sender_list(name),
            SenderCommand::Add { address } => commands::sender_add(name, address),
            SenderCommand::Remove { address } => commands::sender_remove(name, address),
        },
    };
    if let Err(error) = done {
        tracing::error!("{error}");
        process::exit(1);
    }
}

/// Brings the emails, after asking for the configuration if `name` has none.
fn start_listening(name: &str, api: Option<&str>, once: bool) -> Result<(), String> {
    // Held until the end: two processes would send the same emails, and
    // overwrite each other's state.
    let _lock = match state::lock(name) {
        Ok(Lock::Held(file)) => file,
        Ok(Lock::Taken) => return Err(format!("{name:?} is already running")),
        Err(error) => return Err(format!("failed to lock {name:?}: {error}")),
    };

    // Without a configuration, this is the first run: ask for it.
    let config = match config::load(name)? {
        Some(config) => config,
        None if io::stdin().is_terminal() => setup::first_run(name, api)?,
        None => {
            return Err(format!(
                "{name:?} has no configuration yet; run it in a terminal"
            ));
        }
    };

    let mut state = State::load(name)
        .map_err(|error| format!("failed to load {}: {error}", state::path(name).display()))?;

    // The command line and the environment win over the configuration. Said
    // in the log, since the configuration shows another address.
    let api = api.unwrap_or(&config.loom.url);
    if api != config.loom.url {
        tracing::info!(
            api,
            configured = config.loom.url,
            "Using another address for Loom than the configured one"
        );
    }

    // Check both logins.
    let loom = Loom::new(api, Login::Token(config.loom.token.clone()));
    let health = loom.health().map_err(|error| error.to_string())?;
    let mut mailbox = Mailbox::open(&config.imap).map_err(|error| error.to_string())?;
    let source = health.source.unwrap_or_default();
    tracing::info!(
        server = config.imap.server,
        username = config.imap.username,
        source,
        "Started"
    );

    // Send the emails with keywords, which are in the inbox, and then the ones
    // in the filters' folders.
    let sync = Sync {
        name,
        config: &config,
        loom: &loom,
        source: &source,
    };
    let mut counts = Counts::default();
    let sent = sync
        .send_keywords(&mut mailbox, &mut state, &mut counts)
        .and_then(|()| sync.send_folders(&mut mailbox, &mut state, &mut counts));
    tracing::info!(
        sent = counts.sent,
        ignored = counts.ignored,
        refused = counts.refused,
        "Checked the mailbox"
    );
    sent.map_err(|error| error.to_string())?;
    mailbox.close();

    if !once {
        tracing::warn!("Checking every few minutes isn't done yet; stopping, as with --once");
    }
    Ok(())
}
