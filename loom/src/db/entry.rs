//! Journal entries: the `entries` table and the operations on it.

use std::{collections::HashMap, fmt, str::FromStr, time::SystemTime};

use sea_orm::{
    ActiveValue::Set, Condition, DatabaseTransaction, QueryOrder, QuerySelect, TransactionTrait,
    entity::prelude::*,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::{Error, attachment, file, thread};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "entries")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,

    /// When the entry happened, in UTC.
    pub date: DateTimeUtc,
    pub content: String,
    pub thread_id: i32,

    /// Where the entry happened, if known; both or neither (see
    /// `Model::location`).
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,

    /// For entries sent through the API: the spool or spinner that sent it
    /// (such as "dayone"), the entry's id there, unique per source, and a
    /// link to the original, if it has one. All `None` for entries made in
    /// Loom itself.
    pub source: Option<String>,
    pub external_id: Option<String>,
    pub source_url: Option<String>,
    #[sea_orm(belongs_to, from = "thread_id", to = "id")]
    pub thread: BelongsTo<super::thread::Entity>,
    #[sea_orm(has_many)]
    pub attachments: HasMany<super::attachment::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

impl Model {
    /// Where the entry happened, if it has a location.
    pub fn location(&self) -> Option<Location> {
        match (self.latitude, self.longitude) {
            (Some(latitude), Some(longitude)) => Some(Location {
                latitude,
                longitude,
            }),
            _ => None,
        }
    }
}

/// A place on Earth, in degrees (WGS 84, as GPS and maps use). Made with
/// `Location::new`, so it's always on the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Location {
    latitude: f64,
    longitude: f64,
}

impl Location {
    /// The place at `latitude` (-90 to 90, south to north) and `longitude`
    /// (-180 to 180, west to east); anything else is rejected with
    /// `Error::InvalidLocation`.
    pub fn new(latitude: f64, longitude: f64) -> Result<Self, Error> {
        if (-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude) {
            Ok(Self {
                latitude,
                longitude,
            })
        } else {
            Err(Error::InvalidLocation)
        }
    }

    /// From -90 to 90, south to north.
    pub fn latitude(self) -> f64 {
        self.latitude
    }

    /// From -180 to 180, west to east.
    pub fn longitude(self) -> f64 {
        self.longitude
    }
}

/// As "latitude, longitude", like maps show coordinates.
impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, {}", self.latitude, self.longitude)
    }
}

/// Reads "latitude, longitude": two numbers, separated by a comma, spaces,
/// or both (as maps copy them). Anything else, or a place off the map, is
/// `Error::InvalidLocation`.
impl FromStr for Location {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let mut numbers = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(str::parse::<f64>);
        match (numbers.next(), numbers.next(), numbers.next()) {
            (Some(Ok(latitude)), Some(Ok(longitude)), None) => Self::new(latitude, longitude),
            _ => Err(Error::InvalidLocation),
        }
    }
}

/// Where an entry sent through the API came from: the spool or spinner
/// that sent it, its id there, and a link to the original, if any.
pub struct Origin<'a> {
    pub source: &'a str,
    pub external_id: &'a str,
    pub url: Option<&'a str>,
}

/// What `insert` and `change` save.
struct Fields<'a> {
    content: &'a str,
    thread_id: i32,
    date: DateTimeUtc,
    location: Option<Location>,
    attachments: &'a [i32],
}

/// An entry as saved, with its thread and attachments.
pub type Saved = (Model, thread::Model, Vec<attachment::WithFile>);

/// Saves a new entry in the thread `thread_id`, dated `date` (or now, if
/// none), at `location` (if any), with the uploaded attachments
/// `attachments`, and returns it as saved, with its thread and attachments.
///
/// An entry with neither content (or only whitespace) nor attachments is
/// rejected with `Error::EmptyEntry`, a thread that doesn't exist with
/// `Error::ThreadNotFound`, and an attachment that doesn't exist or is
/// already attached to an entry with `Error::AttachmentNotFound`; nothing is
/// saved then. Otherwise the content is stored as given.
pub async fn add(
    db: &DatabaseConnection,
    content: &str,
    thread_id: i32,
    date: Option<DateTimeUtc>,
    location: Option<Location>,
    attachments: &[i32],
) -> Result<Saved, Error> {
    let date = date.unwrap_or_else(|| DateTimeUtc::from(SystemTime::now()));
    // All or nothing: the entry isn't saved if its attachments can't be
    // attached.
    let txn = db.begin().await.map_err(Error::SaveEntry)?;
    let fields = Fields {
        content,
        thread_id,
        date,
        location,
        attachments,
    };
    let saved = insert(&txn, &fields, None).await?;
    txn.commit().await.map_err(Error::SaveEntry)?;
    Ok(saved)
}

/// Changes an entry's content, thread, date, location (none removes it) and
/// attachments, and returns it as saved, with its thread and attachments.
///
/// `attachments` is the full list: its own attachments missing from it are
/// deleted (their files are deleted from disk later, once nothing uses
/// them), and new uploads in it are attached.
///
/// Checked like in `add`; an entry that doesn't exist is rejected with
/// `Error::EntryNotFound`. Nothing is saved if any check fails. Where it
/// came from (for entries sent through the API) stays as it was.
pub async fn update(
    db: &DatabaseConnection,
    id: i32,
    content: &str,
    thread_id: i32,
    date: DateTimeUtc,
    location: Option<Location>,
    attachments: &[i32],
) -> Result<Saved, Error> {
    let txn = db.begin().await.map_err(Error::SaveEntry)?;
    if get(&txn, id).await?.is_none() {
        return Err(Error::EntryNotFound);
    }
    let fields = Fields {
        content,
        thread_id,
        date,
        location,
        attachments,
    };
    let saved = change(&txn, id, &fields, None).await?;
    txn.commit().await.map_err(Error::SaveEntry)?;
    Ok(saved)
}

/// Saves the entry sent through the API from `origin`: a new one, or, if
/// that source already sent one with the same external id, a replacement
/// for it, keeping its id. Returns it as saved, and whether it's new.
///
/// The rest is like `add` (when new) or `update` (when replacing), checked
/// the same way; the link to the original is replaced too.
pub async fn put(
    db: &DatabaseConnection,
    origin: &Origin<'_>,
    content: &str,
    thread_id: i32,
    date: DateTimeUtc,
    location: Option<Location>,
    attachments: &[i32],
) -> Result<(Saved, bool), Error> {
    let fields = Fields {
        content,
        thread_id,
        date,
        location,
        attachments,
    };
    let txn = db.begin().await.map_err(Error::SaveEntry)?;
    let existing = find_external(&txn, origin.source, origin.external_id).await?;
    let saved = match existing {
        Some(entry) => (
            change(&txn, entry.id, &fields, Some(origin.url)).await?,
            false,
        ),
        None => (insert(&txn, &fields, Some(origin)).await?, true),
    };
    txn.commit().await.map_err(Error::SaveEntry)?;
    Ok(saved)
}

/// Deletes the entry that `source` sent with this external id, and returns
/// its id; one that doesn't exist is rejected with `Error::EntryNotFound`.
pub async fn delete_external(
    db: &DatabaseConnection,
    source: &str,
    external_id: &str,
) -> Result<i32, Error> {
    let Some(entry) = find_external(db, source, external_id).await? else {
        return Err(Error::EntryNotFound);
    };
    let id = entry.id;
    entry.delete(db).await.map_err(Error::DeleteEntry)?;
    Ok(id)
}

/// The entry that `source` sent with this external id, if there is one.
async fn find_external(
    db: &impl ConnectionTrait,
    source: &str,
    external_id: &str,
) -> Result<Option<Model>, Error> {
    Entity::find()
        .filter(Column::Source.eq(source))
        .filter(Column::ExternalId.eq(external_id))
        .one(db)
        .await
        .map_err(Error::LoadEntries)
}

/// Inserts a new entry, from `origin` if sent through the API, inside the
/// transaction `txn` (see `add`).
async fn insert(
    txn: &DatabaseTransaction,
    fields: &Fields<'_>,
    origin: Option<&Origin<'_>>,
) -> Result<Saved, Error> {
    let &Fields {
        content,
        thread_id,
        date,
        location,
        attachments,
    } = fields;
    // A knot needs something: text, or at least a bead.
    if content.trim().is_empty() && attachments.is_empty() {
        return Err(Error::EmptyEntry);
    }
    let Some(thread) = thread::get(txn, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let entry = ActiveModel {
        date: Set(date),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
        latitude: Set(location.map(Location::latitude)),
        longitude: Set(location.map(Location::longitude)),
        source: Set(origin.map(|origin| origin.source.to_owned())),
        external_id: Set(origin.map(|origin| origin.external_id.to_owned())),
        source_url: Set(origin.and_then(|origin| origin.url.map(str::to_owned))),
        ..Default::default()
    }
    .insert(txn)
    .await
    .map_err(Error::SaveEntry)?;
    let attachments = set_attachments(txn, entry.id, attachments).await?;
    Ok((entry, thread, attachments))
}

/// Changes the existing entry `id` inside the transaction `txn` (see
/// `update`). `source_url` replaces the link to the original if given, and
/// otherwise keeps it.
async fn change(
    txn: &DatabaseTransaction,
    id: i32,
    fields: &Fields<'_>,
    source_url: Option<Option<&str>>,
) -> Result<Saved, Error> {
    let &Fields {
        content,
        thread_id,
        date,
        location,
        attachments,
    } = fields;
    // A knot needs something: text, or at least a bead.
    if content.trim().is_empty() && attachments.is_empty() {
        return Err(Error::EmptyEntry);
    }
    let Some(thread) = thread::get(txn, thread_id).await? else {
        return Err(Error::ThreadNotFound);
    };
    let mut entry = ActiveModel {
        id: Set(id),
        date: Set(date),
        content: Set(content.to_owned()),
        thread_id: Set(thread_id),
        latitude: Set(location.map(Location::latitude)),
        longitude: Set(location.map(Location::longitude)),
        // Where it came from stays: editing doesn't change the source.
        ..Default::default()
    };
    if let Some(url) = source_url {
        entry.source_url = Set(url.map(str::to_owned));
    }
    let entry = entry.update(txn).await.map_err(Error::SaveEntry)?;
    let attachments = set_attachments(txn, id, attachments).await?;
    Ok((entry, thread, attachments))
}

/// Makes `attachments` the full list of the entry `id`'s attachments, and
/// returns them: its own attachments missing from it are deleted, and new
/// uploads in it are attached. An id that doesn't exist, or belongs to
/// another entry, is rejected with `Error::AttachmentNotFound`.
async fn set_attachments(
    txn: &DatabaseTransaction,
    id: i32,
    attachments: &[i32],
) -> Result<Vec<attachment::WithFile>, Error> {
    let mut attachments = attachments.to_vec();
    attachments.sort_unstable();
    attachments.dedup();
    attachment::Entity::delete_many()
        .filter(attachment::Column::EntryId.eq(id))
        .filter(attachment::Column::Id.is_not_in(attachments.iter().copied()))
        .exec(txn)
        .await
        .map_err(Error::SaveEntry)?;
    attachment::Entity::update_many()
        .col_expr(attachment::Column::EntryId, Expr::value(id))
        .filter(attachment::Column::Id.is_in(attachments.iter().copied()))
        .filter(attachment::Column::EntryId.is_null())
        .exec(txn)
        .await
        .map_err(Error::SaveEntry)?;
    // Every id must now be one of the entry's attachments: one that doesn't
    // exist, or belongs to another entry, wasn't attached.
    let attached = attachment::Entity::find()
        .filter(attachment::Column::EntryId.eq(id))
        .count(txn)
        .await
        .map_err(Error::SaveEntry)?;
    if attached != attachments.len() as u64 {
        return Err(Error::AttachmentNotFound);
    }
    attachment::Entity::find()
        .find_both_related(file::Entity)
        .filter(attachment::Column::EntryId.eq(id))
        .order_by_asc(attachment::Column::Id)
        .all(txn)
        .await
        .map_err(Error::SaveEntry)
}

/// Deletes an entry; one that doesn't exist is rejected with
/// `Error::EntryNotFound`.
pub async fn delete(db: &DatabaseConnection, id: i32) -> Result<(), Error> {
    let Some(entry) = get(db, id).await? else {
        return Err(Error::EntryNotFound);
    };
    entry.delete(db).await.map_err(Error::DeleteEntry)?;
    Ok(())
}

/// The entries dated from `from` (included) to `before` (excluded), either
/// open-ended if `None`, of all threads or only the thread `thread_id`, with
/// their threads and attachments, newest first. The timeline loads its
/// parts with it (see `part_start`).
pub async fn list(
    db: &DatabaseConnection,
    thread_id: Option<i32>,
    from: Option<DateTimeUtc>,
    before: Option<DateTimeUtc>,
) -> Result<Vec<Saved>, Error> {
    let mut query = Entity::find().find_both_related(thread::Entity);
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    if let Some(from) = from {
        query = query.filter(Column::Date.gte(from));
    }
    if let Some(before) = before {
        query = query.filter(Column::Date.lt(before));
    }
    let entries = query
        .order_by_desc(Column::Date)
        // Entries saved at the same time: the last saved first.
        .order_by_desc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// When the `count`th newest entry before `before` (or of all, if `None`)
/// happened, of all threads or only the thread `thread_id`; `None` if there
/// are fewer. A part of the timeline holds at least `count` entries: from
/// the start of this entry's month.
pub async fn part_start(
    db: &DatabaseConnection,
    thread_id: Option<i32>,
    before: Option<DateTimeUtc>,
    count: u64,
) -> Result<Option<DateTimeUtc>, Error> {
    let mut query = Entity::find();
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    if let Some(before) = before {
        query = query.filter(Column::Date.lt(before));
    }
    let entry = query
        .order_by_desc(Column::Date)
        .order_by_desc(Column::Id)
        .offset(count.saturating_sub(1))
        .one(db)
        .await
        .map_err(Error::LoadEntries)?;
    Ok(entry.map(|entry| entry.date))
}

/// Whether there's any entry before `before`, of all threads or only the
/// thread `thread_id`.
pub async fn any_before(
    db: &DatabaseConnection,
    thread_id: Option<i32>,
    before: DateTimeUtc,
) -> Result<bool, Error> {
    let mut query = Entity::find().filter(Column::Date.lt(before));
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    let entry = query.one(db).await.map_err(Error::LoadEntries)?;
    Ok(entry.is_some())
}

/// The highest entry id (the last entry saved), if there's any entry.
pub async fn last_id(db: &DatabaseConnection) -> Result<Option<i32>, Error> {
    let entry = Entity::find()
        .order_by_desc(Column::Id)
        .one(db)
        .await
        .map_err(Error::LoadEntries)?;
    Ok(entry.map(|entry| entry.id))
}

/// When the oldest entry happened, if there's any.
pub async fn oldest_date(db: &DatabaseConnection) -> Result<Option<DateTimeUtc>, Error> {
    let oldest = Entity::find()
        .order_by_asc(Column::Date)
        .one(db)
        .await
        .map_err(Error::LoadEntries)?;
    Ok(oldest.map(|entry| entry.date))
}

/// Entries that happened inside any of the `ranges` (each from its start,
/// included, to its end, excluded), all of them or only the thread
/// `thread_id`'s, with their threads and attachments, newest first.
pub async fn within(
    db: &DatabaseConnection,
    ranges: &[(DateTimeUtc, DateTimeUtc)],
    thread_id: Option<i32>,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    if ranges.is_empty() {
        return Ok(Vec::new());
    }
    let mut condition = Condition::any();
    for (start, end) in ranges {
        condition = condition.add(
            Condition::all()
                .add(Column::Date.gte(*start))
                .add(Column::Date.lt(*end)),
        );
    }
    let mut query = Entity::find()
        .find_both_related(thread::Entity)
        .filter(condition);
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    let entries = query
        .order_by_desc(Column::Date)
        // Entries saved at the same time: the last saved first.
        .order_by_desc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// The entries whose content has all the words in `text`, of all threads or
/// only the thread `thread_id`, newest first, each as its id and date; none if
/// `text` has no words.
///
/// The words can be in any order, and each can be only a part of a longer
/// one. Neither case nor accents count (see `plain`), which databases don't
/// agree on, so the content of every entry is read and compared here.
pub async fn search(
    db: &DatabaseConnection,
    text: &str,
    thread_id: Option<i32>,
) -> Result<Vec<(i32, DateTimeUtc)>, Error> {
    let text = plain(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = Entity::find()
        .select_only()
        .column(Column::Id)
        .column(Column::Date)
        .column(Column::Content);
    if let Some(thread_id) = thread_id {
        query = query.filter(Column::ThreadId.eq(thread_id));
    }
    let entries: Vec<(i32, DateTimeUtc, String)> = query
        .order_by_desc(Column::Date)
        // Entries saved at the same time: the last saved first.
        .order_by_desc(Column::Id)
        .into_tuple()
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    Ok(entries
        .into_iter()
        .filter(|(_, _, content)| {
            let content = plain(content);
            words.iter().all(|word| content.contains(word))
        })
        .map(|(id, date, _)| (id, date))
        .collect())
}

/// The entries with these ids, with their threads and attachments, newest
/// first. An id that doesn't exist is left out.
pub async fn with_ids(db: &DatabaseConnection, ids: &[i32]) -> Result<Vec<Saved>, Error> {
    let entries = Entity::find()
        .find_both_related(thread::Entity)
        .filter(Column::Id.is_in(ids.iter().copied()))
        .order_by_desc(Column::Date)
        // Entries saved at the same time: the last saved first.
        .order_by_desc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// `text` as the search compares it: in lowercase and without accents, so
/// "Não" is the same as "nao". Letters such as `ø` aren't accented ones for
/// Unicode, so they stay.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect()
}

/// The entry with this id, if there is one.
pub async fn get(db: &impl ConnectionTrait, id: i32) -> Result<Option<Model>, Error> {
    Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(Error::LoadEntries)
}

/// Entries saved after the one with this id, with their threads and
/// attachments, oldest first.
pub async fn after(
    db: &DatabaseConnection,
    id: i32,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    let entries = Entity::find()
        .find_both_related(thread::Entity)
        .filter(Column::Id.gt(id))
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    with_attachments(db, entries).await
}

/// All entries, with their threads and attachments, in the order they were
/// saved.
pub async fn all(db: &impl ConnectionTrait) -> Result<Vec<Saved>, Error> {
    let entries = Entity::find()
        .find_both_related(thread::Entity)
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadEntries)?;
    // Not by the entries' ids, as `with_attachments` does: a database only
    // takes so many values in a query.
    let attachments = attachment::Entity::find()
        .find_both_related(file::Entity)
        .filter(attachment::Column::EntryId.is_not_null())
        .order_by_asc(attachment::Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadAttachments)?;
    Ok(join_attachments(entries, attachments))
}

/// Adds each entry's attachments, with their files, in the order they were
/// uploaded, loaded for all the entries with a single query.
async fn with_attachments(
    db: &DatabaseConnection,
    entries: Vec<(Model, thread::Model)>,
) -> Result<Vec<(Model, thread::Model, Vec<attachment::WithFile>)>, Error> {
    let ids: Vec<i32> = entries.iter().map(|(entry, _)| entry.id).collect();
    let attachments = attachment::Entity::find()
        .find_both_related(file::Entity)
        .filter(attachment::Column::EntryId.is_in(ids))
        .order_by_asc(attachment::Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadAttachments)?;
    Ok(join_attachments(entries, attachments))
}

/// Puts each of the `attachments` with its entry, keeping their order.
fn join_attachments(
    entries: Vec<(Model, thread::Model)>,
    attachments: Vec<attachment::WithFile>,
) -> Vec<Saved> {
    let mut by_entry: HashMap<i32, Vec<attachment::WithFile>> = HashMap::new();
    for (attachment, file) in attachments {
        if let Some(entry_id) = attachment.entry_id {
            by_entry
                .entry(entry_id)
                .or_default()
                .push((attachment, file));
        }
    }
    entries
        .into_iter()
        .map(|(entry, thread)| {
            let attachments = by_entry.remove(&entry.id).unwrap_or_default();
            (entry, thread, attachments)
        })
        .collect()
}

/// How many entries the thread `thread_id` has.
pub async fn count_in_thread(db: &DatabaseConnection, thread_id: i32) -> Result<u64, Error> {
    Entity::find()
        .filter(Column::ThreadId.eq(thread_id))
        .count(db)
        .await
        .map_err(Error::LoadEntries)
}

#[cfg(test)]
mod tests {
    use sea_orm::DatabaseConnection;

    use super::{Error, Location, add, plain, search, with_ids};
    use crate::db;

    /// Saves an entry with this content in the thread `thread_id`, dated
    /// `date` (RFC 3339), and returns its id.
    async fn save(db: &DatabaseConnection, thread_id: i32, date: &str, content: &str) -> i32 {
        let date = Some(date.parse().unwrap());
        let (entry, _, _) = add(db, content, thread_id, date, None, &[]).await.unwrap();
        entry.id
    }

    #[tokio::test]
    async fn searches_entries() {
        let db = db::connect("sqlite::memory:").await.unwrap();
        let games = db::thread::add(&db, "Search games", "#e53935")
            .await
            .unwrap()
            .id;
        let trips = db::thread::add(&db, "Search trips", "#1e88e5")
            .await
            .unwrap()
            .id;
        // Not saved in the order of their dates.
        let new = save(
            &db,
            trips,
            "2026-12-03T10:00:00Z",
            "Não choveu em **São Paulo**",
        )
        .await;
        let old = save(
            &db,
            games,
            "2026-12-01T10:00:00Z",
            "NÃO ganhei;\n100% de azar",
        )
        .await;
        let middle = save(&db, trips, "2026-12-02T10:00:00Z", "Paulo ganhou").await;

        for (text, thread, expected) in [
            // Case and accents don't count, on either side.
            ("não", None, vec![new, old]),
            ("NAO", None, vec![new, old]),
            // All the words, in any order, even parts of longer ones.
            ("paulo", None, vec![new, middle]),
            ("paulo sao", None, vec![new]),
            ("  ganh\tnao ", None, vec![old]),
            ("paulo azar", None, vec![]),
            // Nothing in it is special.
            ("100%", None, vec![old]),
            ("1%0", None, vec![]),
            ("n_o", None, vec![]),
            // Only one thread.
            ("nao", Some(games), vec![old]),
            ("ganh", Some(trips), vec![middle]),
            // No words.
            ("", None, vec![]),
            (" \n ", None, vec![]),
        ] {
            let found = search(&db, text, thread).await.unwrap();
            let found: Vec<i32> = found.into_iter().map(|(id, _)| id).collect();
            assert_eq!(found, expected, "{text:?} in {thread:?}");
        }

        // Loaded newest first too, whatever the order of the ids.
        let loaded = with_ids(&db, &[old, new, -1]).await.unwrap();
        let loaded: Vec<i32> = loaded.iter().map(|(entry, _, _)| entry.id).collect();
        assert_eq!(loaded, [new, old]);
    }

    #[test]
    fn plain_text_has_no_case_or_accents() {
        for (text, expected) in [
            ("Ação, ÀS 10h!", "acao, as 10h!"),
            // The accent as a character of its own, as macOS writes it.
            ("Sa\u{303}o", "sao"),
            ("Ærøskøbing", "ærøskøbing"),
            ("日本 🎮", "日本 🎮"),
        ] {
            assert_eq!(plain(text), expected);
        }
    }

    #[test]
    fn locations_are_on_the_map() {
        let porto_alegre = Location::new(-30.0346, -51.2177).unwrap();
        assert_eq!(porto_alegre.latitude(), -30.0346);
        assert_eq!(porto_alegre.longitude(), -51.2177);
        assert!(Location::new(90.0, 180.0).is_ok());
        assert!(Location::new(-90.0, -180.0).is_ok());

        for (latitude, longitude) in [
            (90.5, 0.0),
            (-91.0, 0.0),
            (0.0, 180.1),
            (0.0, -200.0),
            (f64::NAN, 0.0),
            (0.0, f64::INFINITY),
        ] {
            assert!(matches!(
                Location::new(latitude, longitude),
                Err(Error::InvalidLocation)
            ));
        }
    }

    #[test]
    fn locations_as_text() {
        for text in [
            "-30.0346, -51.2177",
            "-30.0346,-51.2177",
            "-30.0346 -51.2177",
            "  -30.0346 ,  -51.2177  ",
        ] {
            let location: Location = text.parse().unwrap();
            assert_eq!(
                (location.latitude(), location.longitude()),
                (-30.0346, -51.2177)
            );
            assert_eq!(location.to_string(), "-30.0346, -51.2177");
        }
        for text in [
            "",
            "-30.0346",
            "-30.0346, -51.2177, 10",
            "north, west",
            "91, 0",
        ] {
            assert!(text.parse::<Location>().is_err(), "{text:?}");
        }
    }
}
