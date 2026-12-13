//! Database: one module per table (its model and the operations on it), plus
//! the migrations that create and change the tables.

pub mod entry;
pub mod migrations;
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
    Insert(#[source] DbErr),
    #[error("failed to load the entries")]
    Select(#[source] DbErr),
    #[error("the entry is empty")]
    EmptyEntry,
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
