//! Schema migrations, applied in the order listed in `Migrator::migrations`.
//!
//! A migration never changes once released: to change the schema, add a new
//! one. Migrations don't use the models (e.g. `db::entry::Model`), so later
//! changes to the models can't alter what an old migration does.

use sea_orm_migration::prelude::*;

mod m20261209_000001_create_entries;
mod m20261215_000001_create_attachments;
mod m20261226_000001_create_spinners;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261209_000001_create_entries::Migration),
            Box::new(m20261215_000001_create_attachments::Migration),
            Box::new(m20261226_000001_create_spinners::Migration),
        ]
    }
}
