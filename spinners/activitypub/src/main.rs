//! A spinner for the fediverse: brings the posts of an account on a
//! Mastodon or Pixelfed server into Loom.
//!
//! Each account has a name ("mastodon"), given in the command line, with a
//! configuration and a state of its own, so one process runs for each. The
//! first run with a new name asks for what it needs in the terminal
//! (`setup`); the next ones start right away.

mod config;
mod server;
mod setup;
mod state;

use std::{
    io::{self, IsTerminal},
    process,
};

use clap::Parser;
use loom_client::{Login, Loom};
use tracing::error;
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    server::Server,
    state::{Lock, State},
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
    let state = match State::load(&cli.name) {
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
        Err(loom_client::Error::WrongToken) => fail(&format!(
            "Loom doesn't take the token of {:?} anymore; make a new one in Loom, in \
             Settings > Spinners, and put it in {}",
            cli.name,
            config::path(&cli.name).display()
        )),
        Err(error) => fail(&error.to_string()),
    };
    let server = Server::new(&config.server.url).with_token(&config.server.token);
    let account = match server.account() {
        Ok(account) => account,
        Err(server::Error::Unauthorized) => fail(&format!(
            "{} doesn't take the login anymore; run `spinner-activitypub {} --login`",
            config.server.url, cli.name
        )),
        Err(error) => fail(&error.to_string()),
    };
    println!(
        "Logged in to {} as @{}, sending to Loom as {source:?}, on the thread {:?}.",
        config.server.url, account.username, config.thread
    );
    match &state.last {
        Some(id) if state.pending.contains(id) => println!("Starting from the post {id}."),
        Some(id) => println!("Starting after the post {id}."),
        None => println!("Starting from the account's first post."),
    }

    // Getting the new posts, sending them to Loom, and sleeping until the
    // next time go here, in a loop.
    println!("Importing the posts isn't there yet.");
}

/// Tells why the spinner can't go on, and exits.
fn fail(message: &str) -> ! {
    error!("{message}");
    process::exit(1);
}

/// Exits if there's no terminal to ask in (as when run as a service), with
/// `why` one is needed.
fn need_terminal(why: &str) {
    if !io::stdin().is_terminal() {
        fail(&format!("{why}; run it in a terminal"));
    }
}
