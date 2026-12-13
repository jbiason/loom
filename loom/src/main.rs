mod cli;
mod config;
mod db;
mod ui;

use std::{
    io::{self, Write},
    path::PathBuf,
    process,
    time::Duration,
};

use clap::Parser;
use etcetera::base_strategy::{BaseStrategy, Xdg};
use tokio::net::TcpListener;
use topcoat::router::RouterService;

use crate::{
    cli::Cli,
    config::{Account, Config},
};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let cli = Cli::parse();

    let data_dir = data_dir();
    match tokio::fs::create_dir_all(&data_dir).await {
        Ok(()) => {}
        Err(error) => {
            eprintln!(
                "Failed to create the data directory {}: {error}",
                data_dir.display()
            );
            process::exit(1);
        }
    }

    let config = match Config::load().await {
        Ok(Some(config)) => config,
        Ok(None) => first_run().await,
        Err(error) => {
            eprintln!("Failed to load {}: {error}", config::path().display());
            process::exit(1);
        }
    };

    let Ok(db) = db::connect(&cli.database_url).await else {
        eprintln!("Failed to set up the database");
        process::exit(1);
    };

    let Ok(listener) = TcpListener::bind(cli.server_addr).await else {
        eprintln!("Failed to listen on {}", cli.server_addr);
        process::exit(1);
    };
    println!("Loom listening on http://{}", cli.server_addr);

    // On Ctrl+C, open requests get 2 seconds to finish (instead of TopCoat's
    // 30). Event streams never finish on their own, so they are cut then;
    // browsers reconnect them when Loom is back.
    let service =
        RouterService::new(ui::router(db, config.account)).shutdown_timeout(Duration::from_secs(2));
    topcoat::serve(listener, service).await
}

/// Asks for the account in the terminal and creates the configuration file.
async fn first_run() -> Config {
    println!(
        "No configuration found; creating {}.",
        config::path().display()
    );
    let username = ask("Username: ");
    let password = ask("Password: ");

    let config = match Account::new(&username, &password) {
        Ok(account) => Config { account },
        Err(error) => {
            eprintln!("Failed to create the account: {error}");
            process::exit(1);
        }
    };
    if let Err(error) = config.save().await {
        eprintln!("Failed to save {}: {error}", config::path().display());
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

        let answer = answer.trim_end_matches(['\r', '\n']);
        if !answer.trim().is_empty() {
            return answer.to_owned();
        }
    }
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
