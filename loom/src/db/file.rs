//! Stored files: the `files` table, one row per file on disk (see
//! `storage`), whatever the number of attachments using it.

use sea_orm::entity::prelude::*;

use super::Error;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "files")]
pub struct Model {
    /// The SHA-256 of the content, in lowercase hex.
    #[sea_orm(primary_key, auto_increment = false)]
    pub sha256: String,

    /// As sent with the first upload of this content.
    pub content_type: String,

    /// In bytes.
    pub size: i64,
    #[sea_orm(has_many)]
    pub attachments: HasMany<super::attachment::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Deletes the rows of the files no attachment uses, and returns their
/// hashes, so the files can be removed from disk.
pub async fn delete_unused(db: &impl ConnectionTrait) -> Result<Vec<String>, Error> {
    let unused: Vec<String> = Entity::find()
        .left_join(super::attachment::Entity)
        .filter(super::attachment::Column::Id.is_null())
        .all(db)
        .await
        .map_err(Error::DeleteAttachments)?
        .into_iter()
        .map(|file| file.sha256)
        .collect();
    Entity::delete_many()
        .filter(Column::Sha256.is_in(unused.iter().cloned()))
        .exec(db)
        .await
        .map_err(Error::DeleteAttachments)?;
    Ok(unused)
}
