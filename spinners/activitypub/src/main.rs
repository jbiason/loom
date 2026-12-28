//! A spinner for the fediverse: brings the posts of an account on a
//! Mastodon or Pixelfed server into Loom.
//!
//! Each account has a name ("mastodon"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away. It keeps running, and looks
//! for new posts every few minutes.

mod config;
mod markdown;
mod media;
mod post;
mod server;
mod setup;
mod state;
mod sync;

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
    config::Config,
    media::Downloader,
    server::Server,
    setup::Start,
    state::{Lock, State},
    sync::{Counts, Sync},
};

/// Brings the posts of a Mastodon or Pixelfed account into Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// A name for the account, such as "mastodon". The first run with a new
    /// name asks for its settings.
    #[arg(value_parser = config::parse_name)]
    name: String,

    /// Loom's API address, instead of the configured one; `http://` is added
    /// if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR")]
    api: Option<String>,

    /// Log in to the server again, when its login expired or was revoked.
    #[arg(long)]
    login: bool,

    /// Start from another place than where it stopped: `all` (the whole
    /// account), `now` (only new posts), or the address of a post.
    #[arg(long, value_name = "START")]
    from: Option<Start>,

    /// How many minutes to wait between checks, instead of the configured
    /// ones.
    #[arg(long, value_name = "MINUTES")]
    interval: Option<NonZeroU32>,

    /// Check once and exit, instead of every few minutes.
    #[arg(long)]
    once: bool,
}

/// Sets up the spinner if it's the first run, and brings the posts to Loom.
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let mut cli = Cli::parse();

    // Held until the end: two processes would send the same posts, and
    // overwrite each other's state.
    let _lock = match state::lock(&cli.name) {
        Ok(Lock::Held(file)) => file,
        Ok(Lock::Taken) => fail(&format!("{:?} is already running", cli.name)),
        Err(error) => fail(&format!("failed to lock {:?}: {error}", cli.name)),
    };

    // Without a configuration, this is the first run: ask for it.
    let config = match Config::load(&cli.name) {
        Ok(Some(config)) if cli.login => {
            need_terminal("--login asks for a code");
            setup::login_again(&cli.name, config).unwrap_or_else(|error| fail(&error))
        }
        Ok(Some(config)) => config,
        Ok(None) if cli.login => fail(&format!(
            "{:?} has no configuration yet; run it without --login first",
            cli.name
        )),
        Ok(None) => {
            need_terminal(&format!("{:?} has no configuration yet", cli.name));
            let config = setup::first_run(&cli.name, cli.api.as_deref(), cli.from.as_ref())
                .unwrap_or_else(|error| fail(&error));
            cli.from = None;
            config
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

    // Start from another post, if asked to.
    if let Some(from) = &cli.from {
        if *from != Start::Now {
            need_terminal("--from asks before going on");
        }
        state = match setup::start_again(&cli.name, from, &config, state) {
            Ok(Some(state)) => state,
            Ok(None) => return,
            Err(error) => fail(&error),
        };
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
    let server = Server::new(&config.server.url).with_token(&config.server.token);
    let downloader = Downloader::new(&config.server.url);
    let interval = cli.interval.unwrap_or(config.interval);
    let mut started = false;

    loop {
        // Check both logins, every time: Loom shows when it last heard from
        // the spinner, and Mastodon may answer a login that's gone with only
        // the public posts, instead of an error.
        let Some(health) = or_wait(loom.health(), &cli, interval) else {
            continue;
        };
        let Some(account) = or_wait(server.account(), &cli, interval) else {
            continue;
        };
        let source = health.source.unwrap_or_default();
        if !started {
            started = true;
            tracing::info!(
                server = config.server.url,
                account = account.username,
                source,
                thread = config.thread,
                interval,
                "Started"
            );
        }

        // Get the new posts, from the oldest, and the newest ones, which may
        // have been edited.
        tracing::info!("Checking for new posts");
        let new = server.new_posts(&account, state.last.as_deref());
        let Some(new) = or_wait(new, &cli, interval) else {
            continue;
        };
        let Some(recent) = or_wait(server.recent_posts(&account), &cli, interval) else {
            continue;
        };
        if !new.is_empty() {
            tracing::info!(posts = new.len(), "Got new posts");
        }

        // Send them to Loom with their files, after the ones left from
        // before.
        let sync = Sync {
            name: &cli.name,
            config: &config,
            loom: &loom,
            source: &source,
            server: &server,
            downloader: &downloader,
            account: &account,
            recent: &recent,
        };
        let mut counts = Counts::default();
        let sent = sync
            .send_pending(&mut state, &mut counts)
            .and_then(|()| sync.send_new(&new, &mut state, &mut counts))
            .and_then(|()| sync.send_edited(&mut state, &mut counts));
        if counts.any() {
            tracing::info!(
                created = counts.created,
                replaced = counts.replaced,
                skipped = counts.skipped,
                failed = counts.failed,
                "Sent to Loom"
            );
        }
        if or_wait(sent, &cli, interval).is_none() {
            continue;
        }
        tracing::info!(pending = state.pending.len(), "Up to date");

        // Wait for the next check.
        if cli.once {
            break;
        }
        wait(interval);
    }
}

/// The value of a step that worked. If it didn't, waits for the next check
/// and returns `None`, to start over: Loom or the server may be back by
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

/// What to tell the user about an error: what to do, for a login that
/// stopped working.
fn message(error: &sync::Error, name: &str) -> String {
    match error {
        sync::Error::Loom(loom_client::Error::WrongToken) => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            config::path(name).display()
        ),
        sync::Error::Server(server::Error::Unauthorized) => {
            format!("{error} anymore; run `spinner-activitypub {name} --login`")
        }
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
