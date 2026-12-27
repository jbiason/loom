//! Threads: the `threads` table, the categories entries belong to.

use sea_orm::{ActiveValue::Set, QueryOrder, TransactionTrait, entity::prelude::*};

use super::{Error, entry};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "threads")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub name: String,

    /// As `#rrggbb`.
    pub color: String,
    #[sea_orm(has_many)]
    pub entries: HasMany<super::entry::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// All threads, in the order they were created (so "Journal" comes first,
/// unless it was deleted).
pub async fn list(db: &impl ConnectionTrait) -> Result<Vec<Model>, Error> {
    Entity::find()
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadThreads)
}

/// The thread with this id, if there is one.
pub async fn get(db: &impl ConnectionTrait, id: i32) -> Result<Option<Model>, Error> {
    Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(Error::LoadThreads)
}

/// The color a new thread starts with: the one the interface offers when
/// adding a thread, and the one given to threads created through the API.
pub const NEW_THREAD_COLOR: &str = "#e53935";

/// The thread named `name`, ignoring case and surrounding spaces (like
/// `check`), and whether it was just created: if there's none, it's added
/// with `NEW_THREAD_COLOR`. An empty name is rejected with
/// `Error::EmptyThreadName`.
pub async fn find_or_add(db: &DatabaseConnection, name: &str) -> Result<(Model, bool), Error> {
    let key = name.trim().to_lowercase();
    let found = list(db)
        .await?
        .into_iter()
        .find(|thread| thread.name.trim().to_lowercase() == key);
    match found {
        Some(thread) => Ok((thread, false)),
        None => Ok((add(db, name, NEW_THREAD_COLOR).await?, true)),
    }
}

/// Saves a new thread and returns it as saved.
///
/// See `check` for what is rejected; the name is stored trimmed and the
/// color in lowercase.
pub async fn add(db: &DatabaseConnection, name: &str, color: &str) -> Result<Model, Error> {
    let (name, color) = check(db, None, name, color).await?;
    ActiveModel {
        name: Set(name),
        color: Set(color),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::SaveThread)
}

/// Changes a thread's name and color, and returns it as saved.
///
/// Checked like in `add`; keeping the same name (or changing only its case)
/// is fine.
pub async fn update(
    db: &DatabaseConnection,
    id: i32,
    name: &str,
    color: &str,
) -> Result<Model, Error> {
    if get(db, id).await?.is_none() {
        return Err(Error::ThreadNotFound);
    }
    let (name, color) = check(db, Some(id), name, color).await?;
    ActiveModel {
        id: Set(id),
        name: Set(name),
        color: Set(color),
    }
    .update(db)
    .await
    .map_err(Error::SaveThread)
}

/// Deletes a thread after moving its entries to the thread `to`, and returns
/// that thread.
pub async fn delete_moving(db: &DatabaseConnection, id: i32, to: i32) -> Result<Model, Error> {
    if id == to {
        return Err(Error::MoveToSameThread);
    }

    // All or nothing: entries are never moved without the thread being
    // deleted, or the other way around.
    let txn = db.begin().await.map_err(Error::DeleteThread)?;
    let Some(thread) = get(&txn, id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let Some(to) = get(&txn, to).await? else {
        return Err(Error::ThreadNotFound);
    };
    entry::Entity::update_many()
        .col_expr(entry::Column::ThreadId, Expr::value(to.id))
        .filter(entry::Column::ThreadId.eq(id))
        .exec(&txn)
        .await
        .map_err(Error::DeleteThread)?;
    thread.delete(&txn).await.map_err(Error::DeleteThread)?;
    txn.commit().await.map_err(Error::DeleteThread)?;
    Ok(to)
}

/// Deletes a thread and all its entries.
///
/// The last thread can't be deleted (`Error::LastThread`), since every entry
/// needs one.
pub async fn delete_with_entries(db: &DatabaseConnection, id: i32) -> Result<(), Error> {
    let txn = db.begin().await.map_err(Error::DeleteThread)?;
    let Some(thread) = get(&txn, id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let threads = Entity::find()
        .count(&txn)
        .await
        .map_err(Error::DeleteThread)?;
    if threads <= 1 {
        return Err(Error::LastThread);
    }
    entry::Entity::delete_many()
        .filter(entry::Column::ThreadId.eq(id))
        .exec(&txn)
        .await
        .map_err(Error::DeleteThread)?;
    thread.delete(&txn).await.map_err(Error::DeleteThread)?;
    txn.commit().await.map_err(Error::DeleteThread)
}

/// Checks a thread's name and color, and returns them as they should be
/// stored: the name trimmed, the color in lowercase.
///
/// Rejects an empty name, a name another thread already has (ignoring case
/// and surrounding spaces, so "Toots" and " toots " are the same), and a
/// color that isn't `#rrggbb`. `id` is the thread being changed, if any, so
/// it doesn't count as a duplicate of itself.
async fn check(
    db: &DatabaseConnection,
    id: Option<i32>,
    name: &str,
    color: &str,
) -> Result<(String, String), Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::EmptyThreadName);
    }

    let key = name.to_lowercase();
    let taken = list(db)
        .await?
        .into_iter()
        .any(|thread| Some(thread.id) != id && thread.name.trim().to_lowercase() == key);
    if taken {
        return Err(Error::DuplicateThreadName(name.to_owned()));
    }

    let is_color = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !is_color {
        return Err(Error::InvalidColor(color.to_owned()));
    }

    Ok((name.to_owned(), color.to_lowercase()))
}
