//! Command line options.

use std::{net::SocketAddr, path::PathBuf};

use clap::{Parser, Subcommand};

use crate::{db, upload};

/// Loom, a personal journal.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// What to do instead of serving Loom.
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Address the web interface listens on.
    #[arg(long, env = "LOOM_SERVER_ADDR", default_value = "127.0.0.1:8080")]
    pub server_addr: SocketAddr,

    /// Address the API (used by spinners) listens on.
    #[arg(long, env = "LOOM_API_ADDR", default_value = "127.0.0.1:8081")]
    pub api_addr: SocketAddr,

    /// The largest bead (attached file) to take, in megabytes. `None` if it
    /// isn't given: then it comes from the configuration file, which clap
    /// doesn't know, so the help has to say it.
    #[arg(
        long,
        env = "LOOM_BEAD_LIMIT",
        value_name = "MB",
        help = format!(
            "The largest bead (attached file) to take, in megabytes \
             [default: `beads.limit` in the configuration file, or {}]",
            upload::Limit::default().megabytes(),
        )
    )]
    pub bead_limit: Option<upload::Limit>,

    /// Database URL, e.g. `sqlite:///path/to/loom.db?mode=rwc` or
    /// `postgres://user:password@host/loom`.
    #[arg(
        long,
        env = "LOOM_DATABASE_URL",
        global = true,
        hide_env_values = true,
        default_value_t = db::default_url()
    )]
    pub database_url: String,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Save everything to a ZIP file: knots, threads, beads, and the
    /// configuration of Loom and of the spinners on this computer. Loom may
    /// be running.
    Export {
        /// The file to create. `.zip` is added to its name if it's missing.
        file: PathBuf,
    },

    /// Load a file made by `loom export` into a new Loom, one without a
    /// configuration or any knots. Nothing is ever replaced.
    Import {
        /// The file to load.
        file: PathBuf,
    },
}
