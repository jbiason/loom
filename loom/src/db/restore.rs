//! Filling a new database with the rows of another one, for `loom import`.

use sea_orm::{DatabaseTransaction, DbBackend, IntoActiveModel, entity::prelude::*};

use super::{Error, attachment, entry, file, spinner, thread};

/// How many rows go in each query: a database only takes so many values in
/// one.
const ROWS: usize = 1000;

/// The rows of all tables.
pub struct Rows {
    pub threads: Vec<thread::Model>,
    pub entries: Vec<entry::Model>,
    pub files: Vec<file::Model>,
    pub attachments: Vec<attachment::Model>,
    pub spinners: Vec<spinner::Model>,
}

/// Whether nothing was added to the database yet: it only has the thread it
/// starts with.
pub async fn is_new(db: &impl ConnectionTrait) -> Result<bool, Error> {
    let threads = thread::Entity::find().count(db).await;
    let entries = entry::Entity::find().count(db).await;
    let attachments = attachment::Entity::find().count(db).await;
    let spinners = spinner::Entity::find().count(db).await;
    Ok(threads.map_err(Error::LoadThreads)? <= 1
        && entries.map_err(Error::LoadEntries)? == 0
        && attachments.map_err(Error::LoadAttachments)? == 0
        && spinners.map_err(Error::LoadSpinners)? == 0)
}

/// Saves the rows as they are, ids included, in a database where `is_new`,
/// inside the transaction `txn`. They replace the thread it starts with.
pub async fn all(txn: &DatabaseTransaction, rows: Rows) -> Result<(), Error> {
    thread::Entity::delete_many()
        .exec(txn)
        .await
        .map_err(Error::Restore)?;
    // Each table after the ones it refers to.
    insert::<thread::Entity>(txn, rows.threads).await?;
    insert::<entry::Entity>(txn, rows.entries).await?;
    insert::<file::Entity>(txn, rows.files).await?;
    insert::<attachment::Entity>(txn, rows.attachments).await?;
    insert::<spinner::Entity>(txn, rows.spinners).await?;

    // SQLite goes on from the highest id by itself. PostgreSQL has to be
    // told, or it would give the next rows the ids from 1 again.
    if txn.get_database_backend() == DbBackend::Postgres {
        for table in ["threads", "entries", "attachments", "spinners"] {
            txn.execute_unprepared(&format!(
                "SELECT setval(pg_get_serial_sequence('{table}', 'id'), MAX(id)) FROM {table}"
            ))
            .await
            .map_err(Error::Restore)?;
        }
    }
    Ok(())
}

/// Saves the rows of a table as they are, `ROWS` at a time.
async fn insert<E>(txn: &DatabaseTransaction, rows: Vec<E::Model>) -> Result<(), Error>
where
    E: EntityTrait,
    E::Model: IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: Send,
{
    // `reset_all` marks every column as one to write.
    let mut rows = rows
        .into_iter()
        .map(|row| row.into_active_model().reset_all())
        .peekable();
    while rows.peek().is_some() {
        E::insert_many(rows.by_ref().take(ROWS).collect::<Vec<_>>())
            .exec_without_returning(txn)
            .await
            .map_err(Error::Restore)?;
    }
    Ok(())
}
