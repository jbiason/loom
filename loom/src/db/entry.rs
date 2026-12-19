//! Journal entries: the `entries` table and the operations on it.

use std::{collections::HashMap, time::SystemTime};

use sea_orm::{ActiveValue::Set, Condition, QueryOrder, TransactionTrait, entity::prelude::*};

use super::{Error, attachment, file, thread};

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
    #[sea_orm(has_many)]
    pub attachments: HasMany<super::attachment::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Saves a new entry in the thread `thread_id`, dated now, with the uploaded
/// attachments `attachments`, and returns it as saved, with its thread and
/// attachments.
///
/// Content that is empty or only whitespace is rejected with
/// `Error::EmptyEntry`, a thread that doesn't exist with
/// `Error::ThreadNotFound`, and an attachment that doesn't exist or is
/// already attached to an entry with `Error::AttachmentNotFound`; nothing is
/// saved then. Otherwise the content is stored as given.
pub async fn add(
    db: &DatabaseConnection,
    content: &str,
    thread_id: i32,
    attachments: &[i32],
) -> Result<(Model, thread::Model, Vec<attachment::WithFile>), Error> {
    if content.trim().is_empty() {
        return Err(Error::EmptyEntry);
    }

    // All or nothing: the entry isn't saved if its attachments can't be
    // attached.
    let txn = db.begin().await.map_err(Error::SaveEntry)?;
    let Some(thread) = thread::get(&txn, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let entry = ActiveModel {
        date: Set(DateTimeUtc::from(SystemTime::now())),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
        ..Default::default()
    }
    .insert(&txn)
    .await
    .map_err(Error::SaveEntry)?;

    let mut attachments = attachments.to_vec();
    attachments.sort_unstable();
    attachments.dedup();
    let attached = attachment::Entity::update_many()
        .col_expr(attachment::Column::EntryId, Expr::value(entry.id))
        .filter(attachment::Column::Id.is_in(attachments.iter().copied()))
        .filter(attachment::Column::EntryId.is_null())
        .exec(&txn)
        .await
        .map_err(Error::SaveEntry)?;
    if attached.rows_affected != attachments.len() as u64 {
        return Err(Error::AttachmentNotFound);
    }
    let attachments = attachment::Entity::find()
        .find_both_related(file::Entity)
        .filter(attachment::Column::EntryId.eq(entry.id))
        .order_by_asc(attachment::Column::Id)
        .all(&txn)
        .await
        .map_err(Error::SaveEntry)?;

    txn.commit().await.map_err(Error::SaveEntry)?;
    Ok((entry, thread, attachments))
}

/// Changes an entry's content, thread, date and attachments, and returns it
/// as saved, with its thread.
///
/// `attachments` is the full list: its own attachments missing from it are
/// deleted (their files are deleted from disk later, once nothing uses
/// them), and new uploads in it are attached.
///
/// Checked like in `add`; an entry that doesn't exist is rejected with
/// `Error::EntryNotFound`. Nothing is saved if any check fails.
pub async fn update(
    db: &DatabaseConnection,
    id: i32,
    content: &str,
    thread_id: i32,
    date: DateTimeUtc,
    attachments: &[i32],
) -> Result<(Model, thread::Model), Error> {
    if content.trim().is_empty() {
        return Err(Error::EmptyEntry);
    }

    let txn = db.begin().await.map_err(Error::SaveEntry)?;
    if get(&txn, id).await?.is_none() {
        return Err(Error::EntryNotFound);
    }
    let Some(thread) = thread::get(&txn, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let entry = ActiveModel {
        id: Set(id),
        date: Set(date),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
    }
    .update(&txn)
    .await
    .map_err(Error::SaveEntry)?;

    let mut attachments = attachments.to_vec();
    attachments.sort_unstable();
    attachments.dedup();
    attachment::Entity::delete_many()
        .filter(attachment::Column::EntryId.eq(id))
        .filter(attachment::Column::Id.is_not_in(attachments.iter().copied()))
        .exec(&txn)
        .await
        .map_err(Error::SaveEntry)?;
    attachment::Entity::update_many()
        .col_expr(attachment::Column::EntryId, Expr::value(id))
        .filter(attachment::Column::Id.is_in(attachments.iter().copied()))
        .filter(attachment::Column::EntryId.is_null())
        .exec(&txn)
        .await
        .map_err(Error::SaveEntry)?;
    // Every id must now be one of the entry's attachments: one that doesn't
    // exist, or belongs to another entry, wasn't attached.
    let attached = attachment::Entity::find()
        .filter(attachment::Column::EntryId.eq(id))
        .count(&txn)
        .await
        .map_err(Error::SaveEntry)?;
    if attached != attachments.len() as u64 {
        return Err(Error::AttachmentNotFound);
    }

    txn.commit().await.map_err(Error::SaveEntry)?;
    Ok((entry, thread))
}

/// Deletes an entry; one that doesn't exist is rejected with
/// `Error::EntryNotFound`.
pub async fn delete(db: &DatabaseConnection, id: i32) -> Result<(), Error> {
    let Some(entry) = get(db, id).await? else {
        return Err(Error::EntryNotFound);
    };
    entry.delete(db).await.map_err(Error::DeleteEntry)?;
    Ok(())
}

/// All entries, or only the thread `thread_id`'s, with their threads and
/// attachments, newest first.
pub async fn list(
    db: &DatabaseConnection,
    thread_id: Option<i32>,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    let mut query = Entity::find().find_both_related(thread::Entity);
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    let entries = query
        .order_by_desc(Column::Date)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// When the oldest entry happened, if there's any.
pub async fn oldest_date(db: &DatabaseConnection) -> Result<Option<DateTimeUtc>, Error> {
    let oldest = Entity::find()
        .order_by_asc(Column::Date)
        .one(db)
        .await
        .map_err(Error::LoadEntries)?;
    Ok(oldest.map(|entry| entry.date))
}

/// Entries that happened inside any of the `ranges` (each from its start,
/// included, to its end, excluded), all of them or only the thread
/// `thread_id`'s, with their threads and attachments, newest first.
pub async fn within(
    db: &DatabaseConnection,
    ranges: &[(DateTimeUtc, DateTimeUtc)],
    thread_id: Option<i32>,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    if ranges.is_empty() {
        return Ok(Vec::new());
    }
    let mut condition = Condition::any();
    for (start, end) in ranges {
        condition = condition.add(
            Condition::all()
                .add(Column::Date.gte(*start))
                .add(Column::Date.lt(*end)),
        );
    }
    let mut query = Entity::find()
        .find_both_related(thread::Entity)
        .filter(condition);
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    let entries = query
        .order_by_desc(Column::Date)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// The entry with this id, if there is one.
pub async fn get(db: &impl ConnectionTrait, id: i32) -> Result<Option<Model>, Error> {
    Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(Error::LoadEntries)
}

/// Entries saved after the one with this id, with their threads and
/// attachments, oldest first.
pub async fn after(
    db: &DatabaseConnection,
    id: i32,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    let entries = Entity::find()
        .find_both_related(thread::Entity)
        .filter(Column::Id.gt(id))
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// Adds each entry's attachments, with their files, in the order they were
/// uploaded, loaded for all the entries with a single query.
async fn with_attachments(
    db: &DatabaseConnection,
    entries: Vec<(Model, thread::Model)>,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    let ids: Vec<i32> = entries.iter().map(|(entry, _)| entry.id).collect();
    let attachments = attachment::Entity::find()
        .find_both_related(file::Entity)
        .filter(attachment::Column::EntryId.is_in(ids))
        .order_by_asc(attachment::Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadAttachments)?;

    let mut by_entry: HashMap<i32, Vec<attachment::WithFile>> = HashMap::new();
    for (attachment, file) in attachments {
        if let Some(entry_id) = attachment.entry_id {
            by_entry
                .entry(entry_id)
                .or_default()
                .push((attachment, file));
        }
    }
    Ok(entries
        .into_iter()
        .map(|(entry, thread)| {
            let attachments = by_entry.remove(&entry.id).unwrap_or_default();
            (entry, thread, attachments)
        })
        .collect())
}

/// How many entries the thread `thread_id` has.
pub async fn count_in_thread(db: &DatabaseConnection, thread_id: i32) -> Result<u64, Error> {
    Entity::find()
        .filter(Column::ThreadId.eq(thread_id))
        .count(db)
        .await
        .map_err(Error::LoadEntries)
}
