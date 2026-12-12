//! Database: one module per table (its model and the operations on it), plus
//! the migrations that create and change the tables.

pub mod entry;
pub mod migrations;

use sea_orm::{Database, DatabaseConnection, DbErr};
use sea_orm_migration::MigratorTrait;

use self::migrations::Migrator;
use crate::data_dir;

/// Errors from the database.
#[derive(Debug)]
pub enum Error {
    /// Couldn't connect to the database.
    Connect(DbErr),
    /// Couldn't apply the pending migrations.
    Migrate(DbErr),
    /// Couldn't save a new entry.
    Insert(DbErr),
    /// Couldn't load entries.
    Select(DbErr),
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
