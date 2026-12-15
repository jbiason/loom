//! Creates the `files` table, one row per file stored on disk, and the
//! `attachments` table, one row per file attached to an entry.
//!
//! The same file attached twice (to two entries, or under two names) is
//! stored once: two `attachments` rows with the same `files` row.

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261215_000001_create_attachments"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("files")
                    // The SHA-256 of the content, in lowercase hex; also the
                    // file's name on disk (see `storage`).
                    .col(string("sha256").primary_key())
                    // As sent with the first upload of this content.
                    .col(string("content_type"))
                    // In bytes.
                    .col(big_integer("size"))
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table("attachments")
                    .col(pk_auto("id"))
                    // Empty from the upload until the entry is saved.
                    .col(integer_null("entry_id"))
                    .col(string("sha256"))
                    // The file's name as uploaded, shown to people.
                    .col(string("name"))
                    .col(timestamp_with_time_zone("created_at"))
                    // Deleting an entry deletes its attachments; their files
                    // are deleted from disk later, once nothing uses them.
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_attachments_entry")
                            .from("attachments", "entry_id")
                            .to("entries", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    // A file can't be deleted while an attachment uses it.
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_attachments_file")
                            .from("attachments", "sha256")
                            .to("files", "sha256")
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("attachments").to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table("files").to_owned())
            .await
    }
}
