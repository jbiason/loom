//! Creates the `spinners` table: the programs that keep sending entries
//! through the API, each with a token of its own.

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261226_000001_create_spinners"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("spinners")
                    .col(pk_auto("id"))
                    // As typed, shown to people.
                    .col(string("name"))
                    // What its entries have as their `source`. Not a foreign
                    // key there: spools send entries too, and have no row
                    // here.
                    .col(string_uniq("source"))
                    // The SHA-256 of its token, in lowercase hex; empty once
                    // revoked. The row stays, for the name.
                    .col(string_null("token_hash").unique_key())
                    .col(timestamp_with_time_zone_null("last_seen"))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("spinners").to_owned())
            .await
    }
}
