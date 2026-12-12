//! Database: entities (what the tables look like to Rust) and migrations (how
//! the tables are created and changed).

pub mod entities;
pub mod migrations;

use std::time::SystemTime;

use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, Database, DatabaseConnection, DbErr, prelude::DateTimeUtc,
};
use sea_orm_migration::MigratorTrait;

use self::{entities::entry, migrations::Migrator};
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

/// Saves a new entry, dated now.
pub async fn add_entry(db: &DatabaseConnection, content: &str) -> Result<(), Error> {
    entry::ActiveModel {
        date: Set(DateTimeUtc::from(SystemTime::now())),
        content: Set(content.to_owned()),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::Insert)?;
    Ok(())
}
