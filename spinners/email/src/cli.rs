//! The command line.

use std::num::NonZeroU32;

use chrono::NaiveDate;
use clap::{ArgGroup, Args, Parser, Subcommand};

use crate::config::{self, Since};

/// Brings emails from a mailbox into Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// A name for the mailbox, such as "personal". The first run with a new
    /// name asks for its settings.
    #[arg(value_parser = config::parse_name)]
    pub name: String,

    /// Loom's API address, instead of the configured one; `http://` is added
    /// if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR")]
    pub api: Option<String>,

    /// Bring the emails since a day, such as 2026-12-01, also the ones brought
    /// before, and then go on as usual.
    #[arg(long, value_name = "DAY", value_parser = config::parse_day)]
    pub from: Option<NaiveDate>,

    /// How many minutes to wait between checks, instead of the configured
    /// ones.
    #[arg(long, value_name = "MINUTES")]
    pub interval: Option<NonZeroU32>,

    /// Check once and exit, instead of every few minutes.
    #[arg(long)]
    pub once: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show or change which emails go to which thread.
    #[command(subcommand)]
    Filter(FilterCommand),

    /// Show or change whose emails are accepted.
    #[command(subcommand)]
    Sender(SenderCommand),
}

// The usage of the commands below is written by hand, since `clap` leaves
// `<NAME>` out of it.

#[derive(Debug, Subcommand)]
pub enum FilterCommand {
    /// Show the filters.
    #[command(override_usage = "spinner-email <NAME> filter list")]
    List,

    /// Add a filter, with a keyword, a folder, or both.
    #[command(
        override_usage = "spinner-email <NAME> filter add --thread <THREAD> <--keyword <KEYWORD>|--folder <FOLDER>> [OPTIONS]"
    )]
    Add(NewFilter),

    /// Remove a filter.
    #[command(override_usage = "spinner-email <NAME> filter remove <FILTER>")]
    Remove {
        /// The filter's keyword or folder.
        filter: String,
    },

    /// Show where the latest emails would go. Nothing is sent to Loom.
    #[command(override_usage = "spinner-email <NAME> filter test")]
    Test,
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("what").args(["keyword", "folder"]).required(true).multiple(true)))]
pub struct NewFilter {
    /// The thread's name; Loom creates it if it doesn't exist.
    #[arg(long)]
    pub thread: String,

    /// A word to use in emails: `mtae` works as @mtae in the subject, and as
    /// you+mtae@example.com in the address.
    #[arg(long, value_parser = config::parse_keyword)]
    pub keyword: Option<String>,

    /// A folder of the mailbox, with the ones it's in, such as Loom/Travels.
    #[arg(long)]
    pub folder: Option<String>,

    /// Leave out the folder's emails from before a day, such as 2026-12-01,
    /// or all the ones already there, with `now`.
    #[arg(long, value_name = "DAY|now", requires = "folder")]
    pub since: Option<Since>,
}

#[derive(Debug, Subcommand)]
pub enum SenderCommand {
    /// Show the accepted senders.
    #[command(override_usage = "spinner-email <NAME> sender list")]
    List,

    /// Accept another sender.
    #[command(override_usage = "spinner-email <NAME> sender add <ADDRESS>")]
    Add {
        #[arg(value_parser = config::parse_address)]
        address: String,
    },

    /// Stop accepting a sender.
    #[command(override_usage = "spinner-email <NAME> sender remove <ADDRESS>")]
    Remove {
        #[arg(value_parser = config::parse_address)]
        address: String,
    },
}
