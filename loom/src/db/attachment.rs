//! Attachments: the `attachments` table, one row per file attached to an
//! entry, and the operations on it.

use std::time::SystemTime;

use sea_orm::{ActiveValue::Set, QueryOrder, TransactionTrait, entity::prelude::*};

use super::{Error, file};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "attachments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,

    /// The entry it's attached to; `None` from the upload until the entry is
    /// saved.
    pub entry_id: Option<i32>,

    /// The file's content (see `file`).
    pub sha256: String,

    /// The file's name as uploaded, shown to people.
    pub name: String,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "sha256", to = "sha256")]
    pub file: BelongsTo<super::file::Entity>,

    /// `Option`, since `entry_id` is empty until the entry is saved.
    #[sea_orm(belongs_to, from = "entry_id", to = "id")]
    pub entry: BelongsTo<Option<super::entry::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}

/// An attachment with its file, which holds its content type and size.
pub type WithFile = (Model, file::Model);

/// Deletes the uploads not attached to any entry that were made before
/// `before`: a panel closed without saving its knot leaves them behind.
/// Returns how many were deleted.
pub async fn delete_unattached(
    db: &impl ConnectionTrait,
    before: DateTimeUtc,
) -> Result<u64, Error> {
    let deleted = Entity::delete_many()
        .filter(Column::EntryId.is_null())
        .filter(Column::CreatedAt.lt(before))
        .exec(db)
        .await
        .map_err(Error::DeleteAttachments)?;
    Ok(deleted.rows_affected)
}

/// The attachments of the entry `entry_id`, in the order they were uploaded.
pub async fn of_entry(db: &DatabaseConnection, entry_id: i32) -> Result<Vec<Model>, Error> {
    Entity::find()
        .filter(Column::EntryId.eq(entry_id))
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadAttachments)
}

/// The attachment with this id, with its file, if there is one.
pub async fn get(db: &DatabaseConnection, id: i32) -> Result<Option<(Model, file::Model)>, Error> {
    let found = Entity::find_by_id(id)
        .find_both_related(file::Entity)
        .one(db)
        .await
        .map_err(Error::LoadAttachments)?;
    Ok(found)
}

/// Saves an upload not attached to any entry yet, and returns it as saved,
/// with its file.
///
/// The file must already be on disk (see `storage`), so a row never points
/// to a missing file. Its `files` row is added if this content wasn't stored
/// before; if it was, it stays as it was, with the type it was first
/// uploaded with.
pub async fn add(
    db: &DatabaseConnection,
    sha256: &str,
    content_type: &str,
    size: i64,
    name: &str,
) -> Result<WithFile, Error> {
    let txn = db.begin().await.map_err(Error::SaveAttachment)?;
    let stored = file::Entity::find_by_id(sha256)
        .one(&txn)
        .await
        .map_err(Error::SaveAttachment)?;
    let file = match stored {
        Some(file) => file,
        None => file::ActiveModel {
            sha256: Set(sha256.to_owned()),
            content_type: Set(content_type.to_owned()),
            size: Set(size),
        }
        .insert(&txn)
        .await
        .map_err(Error::SaveAttachment)?,
    };
    let attachment = ActiveModel {
        entry_id: Set(None),
        sha256: Set(sha256.to_owned()),
        name: Set(name.to_owned()),
        created_at: Set(SystemTime::now().into()),
        ..Default::default()
    }
    .insert(&txn)
    .await
    .map_err(Error::SaveAttachment)?;
    txn.commit().await.map_err(Error::SaveAttachment)?;
    Ok((attachment, file))
}
