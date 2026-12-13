//! Journal entries: the `entries` table and the operations on it.

use std::time::SystemTime;

use chrono_tz::Tz;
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

impl Model {
    /// The day the entry belongs to in `timezone` (entries are stored in UTC).
    pub fn day(&self, timezone: Tz) -> Date {
        self.date.with_timezone(&timezone).date_naive()
    }
}

/// Saves a new entry, dated now, and returns it as saved.
///
/// Content that is empty or only whitespace is rejected with
/// `Error::EmptyEntry`. Otherwise it is stored as given.
pub async fn add(db: &DatabaseConnection, content: &str) -> Result<Model, Error> {
    if content.trim().is_empty() {
        return Err(Error::EmptyEntry);
    }

    ActiveModel {
        date: Set(DateTimeUtc::from(SystemTime::now())),
        content: Set(content.to_owned()),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::Insert)
}

/// All entries, newest first.
pub async fn list(db: &DatabaseConnection) -> Result<Vec<Model>, Error> {
    Entity::find()
        .order_by_desc(Column::Date)
        .all(db)
        .await
        .map_err(Error::Select)
}

/// The entry with this id, if there is one.
pub async fn get(db: &DatabaseConnection, id: i32) -> Result<Option<Model>, Error> {
    Entity::find_by_id(id).one(db).await.map_err(Error::Select)
}

/// Entries saved after the one with this id, oldest first.
pub async fn after(db: &DatabaseConnection, id: i32) -> Result<Vec<Model>, Error> {
    Entity::find()
        .filter(Column::Id.gt(id))
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::Select)
}
