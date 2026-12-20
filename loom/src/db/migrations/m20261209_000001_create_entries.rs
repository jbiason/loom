//! Creates the `threads` table, with the "Journal" thread, and the `entries`
//! table, where every entry belongs to a thread, and those sent through the
//! API are known by their source and their id there.

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261209_000001_create_entries"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("threads")
                    .col(pk_auto("id"))
                    // Unique as typed; Loom also rejects names that differ
                    // only in case or surrounding spaces.
                    .col(string_uniq("name"))
                    // As `#rrggbb`.
                    .col(string("color"))
                    .to_owned(),
            )
            .await?;

        // Loom starts with a single thread.
        manager
            .exec_stmt(
                Query::insert()
                    .into_table("threads")
                    .columns(["name", "color"])
                    .values_panic(["Journal".into(), "#1e88e5".into()])
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table("entries")
                    .col(pk_auto("id"))
                    .col(timestamp_with_time_zone("date"))
                    .col(text("content"))
                    .col(integer("thread_id"))
                    // Where the entry happened, in degrees (WGS 84, as GPS
                    // and maps use): both or neither.
                    .col(double_null("latitude"))
                    .col(double_null("longitude"))
                    // Where an entry sent through the API came from: the
                    // spool or spinner that sent it, its id there, and a
                    // link to the original. All empty for entries made in
                    // Loom itself.
                    .col(string_null("source"))
                    .col(string_null("external_id"))
                    .col(string_null("source_url"))
                    // A thread can't be deleted while entries use it: Loom
                    // moves or deletes them first.
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_entries_thread")
                            .from("entries", "thread_id")
                            .to("threads", "id")
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        // Sending the same entry again replaces it, so each source has its
        // ids only once. Entries without a source don't clash: NULLs are
        // never equal.
        manager
            .create_index(
                Index::create()
                    .name("idx_entries_source_external_id")
                    .table("entries")
                    .col("source")
                    .col("external_id")
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("entries").to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table("threads").to_owned())
            .await
    }
}
