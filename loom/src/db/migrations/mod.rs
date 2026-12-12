//! Schema migrations, applied in the order listed in `Migrator::migrations`.
//!
//! A migration never changes once released: to change the schema, add a new
//! one. Migrations don't use the models (e.g. `db::entry::Model`), so later
//! changes to the models can't alter what an old migration does.

use sea_orm_migration::prelude::*;

mod m20261209_000001_create_entries;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m20261209_000001_create_entries::Migration)]
    }
}
