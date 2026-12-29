mod api;
mod archive;
mod cleanup;
mod cli;
mod config;
mod db;
mod export;
mod import;
mod kmz;
mod photo;
mod storage;
mod thumbnail;
mod ui;
mod updates;
mod upload;

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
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
    archive::{Journal, Places, Settings},
    cli::{Cli, Command},
    config::{AccountConfig, BeadsConfig, Config, DisplayConfig},
    import::{Import, Why},
    storage::Storage,
    ui::dates::DateFormatter,
    updates::Updates,
};

/// Serves Loom, its web interface and its API, until it's stopped; or, with a
/// command, does only that.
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
    let version = env!("CARGO_PKG_VERSION");
    tracing::info!(?version, "Starting Loom");

    // The other commands do their work and end; the rest is serving Loom.
    match &cli.command {
        Some(Command::Export { file }) => {
            export(file, &cli.database_url).await;
            return Ok(());
        }
        Some(Command::Import { file }) => {
            import(file, &cli.database_url).await;
            return Ok(());
        }
        None => {}
    }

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

    let storage = storage();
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

/// Saves everything to the ZIP file `file`, for `loom export`. If its name
/// doesn't end with `.zip`, that's added to it.
///
/// Exits with 1 if it can't, and with 2 if only some attached files couldn't
/// be saved, like the spools do.
async fn export(file: &Path, database_url: &str) {
    let file = export::with_zip_extension(file);

    // Checked first, not to find out after all the work.
    if file.symlink_metadata().is_ok() {
        tracing::error!(path = %file.display(), "The file to export to already exists");
        process::exit(1);
    }

    // Before the database (see `export`).
    let settings = match Settings::read(&places()) {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!(%error, "Failed to read the configuration");
            process::exit(1);
        }
    };

    let db = match db::connect(database_url).await {
        Ok(db) => db,
        Err(error) => {
            tracing::error!(?error, "Failed to set up the database");
            process::exit(1);
        }
    };
    let journal = match Journal::load(&db).await {
        Ok(journal) => journal,
        Err(error) => {
            tracing::error!(?error, "Failed to load the journal");
            process::exit(1);
        }
    };

    let spinners: Vec<_> = settings.spinners().collect();
    tracing::info!(entries = journal.entries.len(), ?spinners, "Exporting");
    let missing = match export::write(&file, &settings, &journal, &storage()) {
        Ok(missing) => missing,
        Err(error) => {
            tracing::error!(%error, path = %file.display(), "Failed to export");
            process::exit(1);
        }
    };

    println!("Saved to {}.", file.display());
    println!("Keep it private: it has your journal, and the tokens that let the spinners");
    println!("use your accounts.");
    for path in &missing {
        println!("missing: {}", path.display());
    }
    if !missing.is_empty() {
        process::exit(2);
    }
}

/// Loads the ZIP file `file` into a new Loom, for `loom import`.
///
/// Exits with 1 if it can't, and with 2 if only some attached files couldn't
/// be loaded, like `export`.
async fn import(file: &Path, database_url: &str) {
    let mut import = match Import::open(file) {
        Ok(import) => import,
        Err(error) => {
            tracing::error!(%error, path = %file.display(), "Failed to read the export");
            process::exit(1);
        }
    };

    // Everything that could stop it is checked before changing anything.
    let places = places();
    let in_the_way = import.in_the_way(&places);
    if !in_the_way.is_empty() {
        for path in &in_the_way {
            println!("already there: {}", path.display());
        }
        tracing::error!("Loom only imports into a new Loom: move these files away first");
        process::exit(1);
    }
    let data_dir = data_dir();
    if let Err(error) = tokio::fs::create_dir_all(&data_dir).await {
        tracing::error!(%error, path = %data_dir.display(), "Failed to create the data directory");
        process::exit(1);
    }
    let db = match db::connect(database_url).await {
        Ok(db) => db,
        Err(error) => {
            tracing::error!(?error, "Failed to set up the database");
            process::exit(1);
        }
    };
    match db::restore::is_new(&db).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::error!("Loom only imports into a new Loom: this database is already in use");
            process::exit(1);
        }
        Err(error) => {
            tracing::error!(?error, "Failed to check the database");
            process::exit(1);
        }
    }

    let entries = import.entries();
    let spinners: Vec<_> = import.spinners().collect();
    tracing::info!(entries, ?spinners, "Importing");
    let lost = match import.store_files(&storage()).await {
        Ok(lost) => lost,
        Err(error) => {
            tracing::error!(%error, "Failed to import the attached files");
            process::exit(1);
        }
    };
    if let Err(error) = import.save(&db, &places).await {
        tracing::error!(?error, "Failed to import");
        process::exit(1);
    }

    println!("Imported {entries} knots. Start Loom as usual: the login is the same.");
    for bead in &lost {
        let why = match bead.why {
            Why::Missing => "missing",
            Why::Damaged => "damaged",
        };
        println!("{why}: {}, from the knot of {}", bead.name, bead.date);
    }
    if !lost.is_empty() {
        process::exit(2);
    }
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

/// Loom's state directory, `$XDG_STATE_HOME/loom` (default
/// `~/.local/state/loom`). Only the spinners use it.
///
/// # Panics
///
/// If the home directory can't be found.
fn state_dir() -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .state_dir()
        .expect("XDG always has a state directory")
        .join("loom")
}

/// Where the configuration files of Loom and its spinners are.
fn places() -> Places {
    Places {
        loom: config::path(),
        spinners: config_dir().join("spinners"),
        states: state_dir().join("spinners"),
    }
}

/// The attached files and their thumbnails, in the data directory.
fn storage() -> Storage {
    let data_dir = data_dir();
    Storage::new(data_dir.join("attachments"), data_dir.join("thumbnails"))
}
