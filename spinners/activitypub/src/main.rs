//! A spinner for the fediverse: brings the posts of an account on a
//! Mastodon or Pixelfed server into Loom.
//!
//! Each account has a name ("mastodon"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away.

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
    process,
};

use clap::Parser;
use loom_client::{Login, Loom};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    media::Downloader,
    server::Server,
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
    #[arg(long, env = "LOOM_API_URL")]
    api: Option<String>,

    /// Log in to the server again, when its login expired or was revoked.
    #[arg(long)]
    login: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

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

    // Check both logins before starting.
    let api = cli.api.as_deref().unwrap_or(&config.loom.url);
    let loom = Loom::new(api, Login::Token(config.loom.token.clone()));
    let source = match loom.health() {
        Ok(health) => health.source.unwrap_or_default(),
        Err(error) => fail(&loom_message(&error, &cli.name)),
    };
    let server = Server::new(&config.server.url).with_token(&config.server.token);
    let account = match server.account() {
        Ok(account) => account,
        Err(error) => fail(&server_message(&error, &cli.name)),
    };
    tracing::info!(
        server = config.server.url,
        account = account.username,
        source,
        thread = config.thread,
        "Logged in"
    );

    // Get the new posts, from the oldest.
    let posts = match server.new_posts(&account, state.last.as_deref()) {
        Ok(posts) => posts,
        Err(error) => fail(&server_message(&error, &cli.name)),
    };
    tracing::info!(
        new = posts.len(),
        pending = state.pending.len(),
        "Got the posts"
    );

    // Send them to Loom with their files, after the ones left from before.
    let sync = Sync {
        name: &cli.name,
        config: &config,
        loom: &loom,
        source: &source,
        server: &server,
        downloader: &Downloader::new(&config.server.url),
        account: &account,
    };
    let mut counts = Counts::default();
    let sent = sync
        .send_pending(&mut state, &mut counts)
        .and_then(|()| sync.send_new(&posts, &mut state, &mut counts));
    tracing::info!(
        created = counts.created,
        replaced = counts.replaced,
        skipped = counts.skipped,
        failed = counts.failed,
        "Sent to Loom"
    );
    match sent {
        Ok(()) => {}
        Err(sync::Error::Loom(error)) => fail(&loom_message(&error, &cli.name)),
        Err(sync::Error::Server(error)) => fail(&server_message(&error, &cli.name)),
        Err(error) => fail(&error.to_string()),
    }

    // Sleeping, and going back to getting the new posts, go here.
}

/// What to tell the user about an error from Loom: what to do, for a login
/// that stopped working.
fn loom_message(error: &loom_client::Error, name: &str) -> String {
    match error {
        loom_client::Error::WrongToken => format!(
            "Loom doesn't take the token of {name:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            config::path(name).display()
        ),
        error => error.to_string(),
    }
}

/// The same, for an error from the server.
fn server_message(error: &server::Error, name: &str) -> String {
    match error {
        server::Error::Unauthorized => {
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
