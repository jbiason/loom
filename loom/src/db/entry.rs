//! Journal entries: the `entries` table and the operations on it.

use std::time::SystemTime;

use sea_orm::{ActiveValue::Set, QueryOrder, entity::prelude::*};

use super::Error;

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

/// Saves a new entry, dated now.
pub async fn add(db: &DatabaseConnection, content: &str) -> Result<(), Error> {
    ActiveModel {
        date: Set(DateTimeUtc::from(SystemTime::now())),
        content: Set(content.to_owned()),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::Insert)?;
    Ok(())
}

/// All entries, newest first.
pub async fn list(db: &DatabaseConnection) -> Result<Vec<Model>, Error> {
    Entity::find()
        .order_by_desc(Column::Date)
        .all(db)
        .await
        .map_err(Error::Select)
}
