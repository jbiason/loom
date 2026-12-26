//! Database: one module per table (its model and the operations on it), plus
//! the migrations that create and change the tables, and `restore`, which
//! fills all of them from an export.

pub mod attachment;
pub mod entry;
pub mod file;
pub mod migrations;
pub mod restore;
pub mod spinner;
pub mod thread;

use sea_orm::{Database, DatabaseConnection, DbErr};
use sea_orm_migration::MigratorTrait;

use self::migrations::Migrator;
use crate::data_dir;

/// Errors from the database.
///
/// The messages don't include the database's own error, so they can be shown
/// to users; it is available through `source()` for logging.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to connect to the database")]
    Connect(#[source] DbErr),
    #[error("failed to apply the database migrations")]
    Migrate(#[source] DbErr),
    #[error("failed to save the entry")]
    SaveEntry(#[source] DbErr),
    #[error("failed to load the entries")]
    LoadEntries(#[source] DbErr),
    #[error("can't tie an empty knot (add some text or a bead)")]
    EmptyEntry,
    #[error(
        "the location isn't on the map (the latitude goes from -90 to 90, the longitude from -180 to 180)"
    )]
    InvalidLocation,
    #[error("failed to delete the entry")]
    DeleteEntry(#[source] DbErr),
    #[error("the entry doesn't exist")]
    EntryNotFound,
    #[error("failed to save the thread")]
    SaveThread(#[source] DbErr),
    #[error("failed to load the threads")]
    LoadThreads(#[source] DbErr),
    #[error("failed to delete the thread")]
    DeleteThread(#[source] DbErr),
    #[error("the thread doesn't exist")]
    ThreadNotFound,
    #[error("the thread name is empty")]
    EmptyThreadName,
    #[error("there is already a thread named {0:?}")]
    DuplicateThreadName(String),
    #[error("{0:?} is not a color like #1e88e5")]
    InvalidColor(String),
    #[error("the last thread can't be deleted")]
    LastThread,
    #[error("knots can't be moved to the thread being deleted")]
    MoveToSameThread,
    #[error("failed to save the attachment")]
    SaveAttachment(#[source] DbErr),
    #[error("failed to load the attachments")]
    LoadAttachments(#[source] DbErr),
    #[error("one of the beads doesn't exist")]
    AttachmentNotFound,
    #[error("failed to delete unused attachments")]
    DeleteAttachments(#[source] DbErr),
    #[error("failed to load the spinners")]
    LoadSpinners(#[source] DbErr),
    #[error("failed to save the spinner")]
    SaveSpinner(#[source] DbErr),
    #[error("failed to save the imported journal")]
    Restore(#[source] DbErr),
    #[error("failed to make a token")]
    MakeToken(#[source] getrandom::Error),
    #[error("the spinner doesn't exist")]
    SpinnerNotFound,
    #[error("the spinner name is empty")]
    EmptySpinnerName,
    #[error("the spinner name needs a letter from A to Z, or a digit")]
    InvalidSpinnerName,
    #[error("{0:?} is already used by another spinner, or by imported knots")]
    SourceTaken(String),
}

/// URL of the default database: a SQLite file in Loom's data directory.
pub fn default_url() -> String {
    let path = data_dir().join("loom.db");
    format!("sqlite://{}?mode=rwc", path.display())
}

/// Connects to the database and applies any pending migrations.
pub async fn connect(url: &str) -> Result<DatabaseConnection, Error> {
    let db = Database::connect(url).await.map_err(Error::Connect)?;
    Migrator::up(&db, None).await.map_err(Error::Migrate)?;
    Ok(db)
}
