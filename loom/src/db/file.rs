//! Stored files: the `files` table, one row per file on disk (see
//! `storage`), whatever the number of attachments using it.

use sea_orm::entity::prelude::*;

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
