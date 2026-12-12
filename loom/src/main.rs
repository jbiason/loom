mod cli;
mod db;
mod ui;

use std::{path::PathBuf, process};

use clap::Parser;
use etcetera::base_strategy::{BaseStrategy, Xdg};
use tokio::net::TcpListener;

use crate::cli::Cli;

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

    let Ok(db) = db::connect(&cli.database_url).await else {
        eprintln!("Failed to set up the database");
        process::exit(1);
    };

    let Ok(listener) = TcpListener::bind(cli.server_addr).await else {
        eprintln!("Failed to listen on {}", cli.server_addr);
        process::exit(1);
    };
    println!("Loom listening on http://{}", cli.server_addr);

    topcoat::serve(listener, ui::router(db)).await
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
