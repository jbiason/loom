//! A spinner for email: brings the emails the user sends to themselves into
//! Loom, each to the thread that its address, subject or folder tells.
//!
//! Each mailbox has a name ("personal"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away. It keeps running, and looks for
//! new emails every few minutes. The commands (`commands`) change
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
    num::NonZeroU32,
    process, thread,
    time::Duration,
};

use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    cli::{Cli, Command, FilterCommand, SenderCommand},
    config::Config,
    mailbox::Mailbox,
    state::{Lock, State},
    sync::{Counts, Sync},
};

/// Brings the emails to Loom; or, with a command, does only that.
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
        None => start_listening(&cli),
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

/// Brings the emails, now and every few minutes, after asking for the
/// configuration if there's none.
fn start_listening(cli: &Cli) -> Result<(), String> {
    let name = &cli.name;

    // Held until the end: two processes would send the same emails, and
    // overwrite each other's state.
    let _lock = match state::lock(name) {
        Ok(Lock::Held(file)) => file,
        Ok(Lock::Taken) => return Err(format!("{name:?} is already running")),
        Err(error) => return Err(format!("failed to lock {name:?}: {error}")),
    };

    // Without a configuration, this is the first run: ask for it.
    let mut config = match config::load(name)? {
        Some(config) => config,
        None => {
            need_terminal(&format!("{name:?} has no configuration yet"))?;
            setup::first_run(name, cli.api.as_deref())?
        }
    };
    let mut state = State::load(name)
        .map_err(|error| format!("failed to load {}: {error}", state::path(name).display()))?;

    // Send the emails since a day again, if asked to.
    if let Some(day) = cli.from {
        need_terminal("--from asks before going on")?;
        state = match setup::start_again(name, day, &config, state)? {
            Some(state) => state,
            None => return Ok(()),
        };
    }

    let mut started = false;
    loop {
        // Read the configuration again, since the commands may have changed it.
        // The command line and the environment win over it.
        config = reload(name, config);
        let interval = cli.interval.unwrap_or(config.interval);

        // Check both logins.
        let api = cli.api.as_deref().unwrap_or(&config.loom.url);
        let loom = Loom::new(api, Login::Token(config.loom.token.clone()));
        let Some(health) = or_wait(loom.health(), cli, interval)? else {
            continue;
        };
        let Some(mut mailbox) = or_wait(Mailbox::open(&config.imap), cli, interval)? else {
            continue;
        };
        let source = health.source.unwrap_or_default();
        if !started {
            started = true;
            tracing::info!(
                loom = api,
                server = config.imap.server,
                username = config.imap.username,
                source,
                interval,
                "Started"
            );
        }

        // Send the emails with keywords, which are in the inbox, and then the
        // ones in the filters' folders.
        let sync = Sync {
            name,
            config: &config,
            loom: &loom,
            source: &source,
        };
        let mut counts = Counts::default();
        tracing::info!("Checking for new emails");
        let sent = sync
            .send_keywords(&mut mailbox, &mut state, &mut counts)
            .and_then(|()| sync.send_folders(&mut mailbox, &mut state, &mut counts));
        tracing::debug!(
            found = counts.found(),
            ignored = counts.ignored(),
            refused = counts.refused,
            "Checked the mailbox"
        );
        // Said even if it failed halfway, since some may have been sent.
        tracing::info!(knots = counts.sent, "Finished checking");
        if or_wait(sent, cli, interval)?.is_none() {
            continue;
        }
        mailbox.close();

        // Wait for the next check.
        if cli.once {
            return Ok(());
        }
        wait(interval);
    }
}

/// The configuration as it is now, or the last one that worked if the file has
/// a mistake.
fn reload(name: &str, last: Config) -> Config {
    match config::load(name) {
        Ok(Some(config)) => {
            if config != last {
                tracing::info!("The configuration changed");
            }
            config
        }
        Ok(None) => {
            tracing::warn!("The configuration is gone; going on with the last one");
            last
        }
        Err(error) => {
            tracing::warn!(error, "Going on with the last configuration that worked");
            last
        }
    }
}

/// The value of a step that worked. If it didn't, waits for the next check
/// and returns `None`, to start over: Loom or the mail server may be back by
/// then. It's an error instead if the user has to do something, or with
/// `--once`.
fn or_wait<T, E: Into<sync::Error>>(
    result: Result<T, E>,
    cli: &Cli,
    interval: NonZeroU32,
) -> Result<Option<T>, String> {
    let error = match result {
        Ok(value) => return Ok(Some(value)),
        Err(error) => error.into(),
    };
    if cli.once || error.needs_user() {
        return Err(message(&error, &cli.name));
    }
    tracing::warn!(%error, minutes = interval, "Failed; trying again later");
    wait(interval);
    Ok(None)
}

/// Sleeps until the next check.
fn wait(interval: NonZeroU32) {
    thread::sleep(Duration::from_secs(u64::from(interval.get()) * 60));
}

/// What to tell the user about an error: what to do, for one that needs them.
fn message(error: &sync::Error, name: &str) -> String {
    let path = config::path(name);
    let path = path.display();
    match error {
        sync::Error::Loom(loom_client::Error::WrongToken) => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {path}"
        ),
        sync::Error::Mailbox(mailbox::Error::WrongLogin(_)) => {
            format!("{error}; the username and password are in {path}")
        }
        sync::Error::Mailbox(mailbox::Error::Untrusted(_)) => {
            format!("{error}; if you trust it, put that as `certificate`, under [imap], in {path}")
        }
        error => error.to_string(),
    }
}

/// An error if there's no terminal to ask in (as when run as a service), with
/// `why` one is needed.
fn need_terminal(why: &str) -> Result<(), String> {
    if io::stdin().is_terminal() {
        Ok(())
    } else {
        Err(format!("{why}; run it in a terminal"))
    }
}
