//! Journal entries: the `entries` table and the operations on it.

use std::time::SystemTime;

use sea_orm::{ActiveValue::Set, QueryOrder, entity::prelude::*};

use super::{Error, thread};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "entries")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// When the entry happened, in UTC.
    pub date: DateTimeUtc,
    pub content: String,
    pub thread_id: i32,
    #[sea_orm(belongs_to, from = "thread_id", to = "id")]
    pub thread: BelongsTo<super::thread::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Saves a new entry in the thread `thread_id`, dated now, and returns it as
/// saved, with its thread.
///
/// Content that is empty or only whitespace is rejected with
/// `Error::EmptyEntry`, and a thread that doesn't exist with
/// `Error::ThreadNotFound`. Otherwise the content is stored as given.
pub async fn add(
    db: &DatabaseConnection,
    content: &str,
    thread_id: i32,
) -> Result<(Model, thread::Model), Error> {
    if content.trim().is_empty() {
        return Err(Error::EmptyEntry);
    }
    let Some(thread) = thread::get(db, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };

    let entry = ActiveModel {
        date: Set(DateTimeUtc::from(SystemTime::now())),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::SaveEntry)?;
    Ok((entry, thread))
}

/// Changes an entry's content, thread and date, and returns it as saved, with
/// its thread.
///
/// Checked like in `add`; an entry that doesn't exist is rejected with
/// `Error::EntryNotFound`.
pub async fn update(
    db: &DatabaseConnection,
    id: i32,
    content: &str,
    thread_id: i32,
    date: DateTimeUtc,
) -> Result<(Model, thread::Model), Error> {
    if content.trim().is_empty() {
        return Err(Error::EmptyEntry);
    }
    if get(db, id).await?.is_none() {
        return Err(Error::EntryNotFound);
    }
    let Some(thread) = thread::get(db, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };

    let entry = ActiveModel {
        id: Set(id),
        date: Set(date),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
    }
    .update(db)
    .await
    .map_err(Error::SaveEntry)?;
    Ok((entry, thread))
}

/// Deletes an entry; one that doesn't exist is rejected with
/// `Error::EntryNotFound`.
pub async fn delete(db: &DatabaseConnection, id: i32) -> Result<(), Error> {
    let deleted = Entity::delete_by_id(id)
        .exec(db)
        .await
        .map_err(Error::DeleteEntry)?;
    if deleted.rows_affected == 0 {
        return Err(Error::EntryNotFound);
    }
    Ok(())
}

/// All entries with their threads, newest first.
pub async fn list(db: &DatabaseConnection) -> Result<Vec<(Model, thread::Model)>, Error> {
    Entity::find()
        .find_both_related(thread::Entity)
        .order_by_desc(Column::Date)
        .all(db)
        .await
        .map_err(Error::LoadEntries)
}

/// The entry with this id, if there is one.
pub async fn get(db: &DatabaseConnection, id: i32) -> Result<Option<Model>, Error> {
    Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(Error::LoadEntries)
}

/// Entries saved after the one with this id, with their threads, oldest
/// first.
pub async fn after(db: &DatabaseConnection, id: i32) -> Result<Vec<(Model, thread::Model)>, Error> {
    Entity::find()
        .find_both_related(thread::Entity)
        .filter(Column::Id.gt(id))
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)
}

/// How many entries the thread `thread_id` has.
pub async fn count_in_thread(db: &DatabaseConnection, thread_id: i32) -> Result<u64, Error> {
    Entity::find()
        .filter(Column::ThreadId.eq(thread_id))
        .count(db)
        .await
        .map_err(Error::LoadEntries)
}
