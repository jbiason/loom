//! Command line options.

use std::net::SocketAddr;

use clap::Parser;

use crate::db;

/// Loom, a personal journal.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// Address the web interface listens on.
    #[arg(long, env = "LOOM_SERVER_ADDR", default_value = "127.0.0.1:8080")]
    pub server_addr: SocketAddr,

    /// Address the API (used by spinners) listens on.
    #[arg(long, env = "LOOM_API_ADDR", default_value = "127.0.0.1:8081")]
    pub api_addr: SocketAddr,

    /// Database URL, e.g. `sqlite:///path/to/loom.db?mode=rwc` or
    /// `postgres://user:password@host/loom`.
    #[arg(
        long,
        env = "LOOM_DATABASE_URL",
        hide_env_values = true,
        default_value_t = db::default_url()
    )]
    pub database_url: String,
}
