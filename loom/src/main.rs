mod api;
mod cleanup;
mod cli;
mod config;
mod db;
mod kmz;
mod photo;
mod storage;
mod thumbnail;
mod ui;
mod updates;
mod upload;

use std::{
    io::{self, Write},
    path::PathBuf,
    process,
    time::Duration,
};

use chrono_tz::Tz;
use clap::Parser;
use etcetera::base_strategy::{BaseStrategy, Xdg};
use tokio::net::TcpListener;
use topcoat::router::RouterService;
use tracing_subscriber::EnvFilter;

use crate::{
    cli::Cli,
    config::{AccountConfig, BeadsConfig, Config, DisplayConfig},
    storage::Storage,
    ui::dates::DateFormatter,
    updates::Updates,
};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    // Logs go to stderr, at "info" and above unless RUST_LOG says otherwise
    // (e.g. "debug", or "loom=debug"). sqlx logs every query at "info" (SeaORM's
    // choice), so by default only its warnings (slow queries) show; RUST_LOG
    // with "sqlx=info" brings the queries back.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();

    let data_dir = data_dir();
    match tokio::fs::create_dir_all(&data_dir).await {
        Ok(()) => {}
        Err(error) => {
            tracing::error!(%error, path = %data_dir.display(), "Failed to create the data directory");
            process::exit(1);
        }
    }

    let config = match Config::load().await {
        Ok(Some(config)) => config,
        Ok(None) => first_run().await,
        Err(error) => {
            tracing::error!(%error, path = %config::path().display(), "Failed to load the configuration");
            process::exit(1);
        }
    };
    let theme = config.display.theme;
    let dates = match DateFormatter::try_from(config.display) {
        Ok(dates) => dates,
        Err(error) => {
            tracing::error!(%error, path = %config::path().display(), "Failed to load the configuration");
            process::exit(1);
        }
    };

    let bead_limit = cli.bead_limit.unwrap_or(config.beads.limit);

    let db = match db::connect(&cli.database_url).await {
        Ok(db) => db,
        Err(error) => {
            tracing::error!(?error, "Failed to set up the database");
            process::exit(1);
        }
    };

    let storage = Storage::new(data_dir.join("attachments"), data_dir.join("thumbnails"));
    cleanup::sweep(&db, &storage).await;

    tracing::info!("Loom takes beads of up to {bead_limit}");
    let listener = match TcpListener::bind(cli.server_addr).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(%error, addr = %cli.server_addr, "Failed to listen");
            process::exit(1);
        }
    };
    tracing::info!("Loom listening on http://{}", cli.server_addr);
    let api_listener = match TcpListener::bind(cli.api_addr).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(%error, addr = %cli.api_addr, "Failed to listen");
            process::exit(1);
        }
    };
    tracing::info!("Loom API listening on http://{}", cli.api_addr);

    // On Ctrl+C, open requests get 2 seconds to finish (instead of TopCoat's
    // 30). Event streams never finish on their own, so they are cut then;
    // browsers reconnect them when Loom is back.
    // Changes made through the API show in the web interface's open tabs.
    let updates = Updates::new();
    let api = RouterService::new(api::router(
        config.account.clone(),
        db.clone(),
        storage.clone(),
        updates.clone(),
        bead_limit,
        dates.timezone(),
    ))
    .shutdown_timeout(Duration::from_secs(2));
    let service = RouterService::new(ui::router(
        db,
        config.account,
        dates,
        storage,
        updates,
        bead_limit,
        theme,
    ))
    .shutdown_timeout(Duration::from_secs(2));
    // Both stop together: if one fails, Loom stops.
    tokio::try_join!(
        topcoat::serve(listener, service),
        topcoat::serve(api_listener, api)
    )?;
    Ok(())
}

/// Asks for the account and the timezone in the terminal and creates the
/// configuration file.
async fn first_run() -> Config {
    println!(
        "No configuration found; creating {}.",
        config::path().display()
    );
    let username = ask("Username: ");
    let password = ask("Password: ");
    let timezone = ask_timezone();

    let config = match AccountConfig::new(&username, &password) {
        Ok(account) => Config {
            account,
            display: DisplayConfig {
                timezone,
                ..DisplayConfig::default()
            },
            beads: BeadsConfig::default(),
        },
        Err(error) => {
            tracing::error!(%error, "Failed to create the account");
            process::exit(1);
        }
    };
    if let Err(error) = config.save().await {
        tracing::error!(%error, path = %config::path().display(), "Failed to save the configuration");
        process::exit(1);
    }
    config
}

/// Asks a question in the terminal until the answer isn't blank, and returns
/// it without the line ending.
///
/// Exits if the terminal can't be read or is closed.
fn ask(question: &str) -> String {
    loop {
        let answer = read_answer(question);
        if !answer.trim().is_empty() {
            return answer;
        }
    }
}

/// Asks for the timezone until the answer is a known one, offering the
/// system's (Enter accepts it).
fn ask_timezone() -> String {
    let default = config::system_timezone().name();
    loop {
        let answer = read_answer(&format!("Timezone [{default}]: "));
        let answer = answer.trim();
        let name = if answer.is_empty() { default } else { answer };
        match name.parse::<Tz>() {
            Ok(timezone) => return timezone.name().to_owned(),
            Err(_) => println!("Unknown timezone {name:?}; use a name like \"Europe/Berlin\"."),
        }
    }
}

/// Asks a question in the terminal once, and returns the answer without the
/// line ending.
///
/// Exits if the terminal can't be read or is closed.
fn read_answer(question: &str) -> String {
    print!("{question}");
    let _ = io::stdout().flush();

    let mut answer = String::new();
    match io::stdin().read_line(&mut answer) {
        Ok(0) => {
            eprintln!("\nNo answer; stopping.");
            process::exit(1);
        }
        Ok(_) => {}
        Err(error) => {
            eprintln!("\nFailed to read the answer: {error}");
            process::exit(1);
        }
    }
    answer.trim_end_matches(['\r', '\n']).to_owned()
}

/// Loom's configuration directory, `$XDG_CONFIG_HOME/loom` (default
/// `~/.config/loom`).
///
/// # Panics
///
/// If the home directory can't be found.
fn config_dir() -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .config_dir()
        .join("loom")
}

/// Loom's data directory, `$XDG_DATA_HOME/loom` (default `~/.local/share/loom`).
///
/// # Panics
///
/// If the home directory can't be found.
fn data_dir() -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .data_dir()
        .join("loom")
}
