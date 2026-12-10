//! A journal entry.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "entries")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// When the entry happened, in UTC.
    pub date: DateTimeUtc,
    pub content: String,
}

impl ActiveModelBehavior for ActiveModel {}
