//! Spinners: the `spinners` table, the programs that keep sending entries
//! through the API, each logging in with its own token.

use std::time::{Duration, SystemTime};

use sea_orm::{ActiveValue::Set, QueryOrder, entity::prelude::*};
use sha2::{Digest, Sha256};

use super::{Error, entry};
use crate::storage::hex;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "spinners")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,

    /// As typed, shown to people.
    pub name: String,

    /// The `source` of the entries it sends, the only one it may use.
    #[sea_orm(unique)]
    pub source: String,

    /// The SHA-256 of its token (see `hash`); `None` once revoked.
    #[sea_orm(unique)]
    pub token_hash: Option<String>,

    /// When it last used the API, if ever.
    pub last_seen: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}

/// How old `last_seen` gets before `seen` updates it: a spinner importing a
/// whole account sends many requests, and one write for each would be a
/// waste.
const SEEN_EVERY: Duration = Duration::from_secs(60);

/// All spinners, revoked ones included, in the order they were added.
pub async fn list(db: &impl ConnectionTrait) -> Result<Vec<Model>, Error> {
    Entity::find()
        .order_by_asc(Column::Id)
        .all(db)
        .await
        .map_err(Error::LoadSpinners)
}

/// Adds a spinner, and returns it as saved, with its token, which isn't
/// stored (only its hash is).
///
/// Its source comes from its name (see `source_for`). An empty name is
/// rejected with `Error::EmptySpinnerName`, one that gives no source with
/// `Error::InvalidSpinnerName`, and one whose source another spinner has, or
/// existing entries (such as a spool's, which it could then replace), with
/// `Error::SourceTaken`.
pub async fn add(db: &DatabaseConnection, name: &str) -> Result<(Model, String), Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::EmptySpinnerName);
    }
    let source = source_for(name);
    if source.is_empty() {
        return Err(Error::InvalidSpinnerName);
    }
    let spinners = Entity::find()
        .filter(Column::Source.eq(&source))
        .count(db)
        .await
        .map_err(Error::LoadSpinners)?;
    let entries = entry::Entity::find()
        .filter(entry::Column::Source.eq(&source))
        .count(db)
        .await
        .map_err(Error::LoadEntries)?;
    if spinners + entries > 0 {
        return Err(Error::SourceTaken(source));
    }

    let token = make_token()?;
    let spinner = ActiveModel {
        name: Set(name.to_owned()),
        source: Set(source),
        token_hash: Set(Some(hash(&token))),
        last_seen: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .map_err(Error::SaveSpinner)?;
    Ok((spinner, token))
}

/// Gives a spinner a new token, and returns both, like `add`. The one it had
/// stops working; a revoked spinner works again.
pub async fn new_token(db: &DatabaseConnection, id: i32) -> Result<(Model, String), Error> {
    let token = make_token()?;
    let spinner = set_token_hash(db, id, Some(hash(&token))).await?;
    Ok((spinner, token))
}

/// Revokes a spinner's token, and returns the spinner as saved. It stays,
/// without a token, since its entries still show its name.
pub async fn revoke(db: &DatabaseConnection, id: i32) -> Result<Model, Error> {
    set_token_hash(db, id, None).await
}

/// Changes a spinner's token hash; one that doesn't exist is rejected with
/// `Error::SpinnerNotFound`.
async fn set_token_hash(
    db: &DatabaseConnection,
    id: i32,
    token_hash: Option<String>,
) -> Result<Model, Error> {
    let update = ActiveModel {
        id: Set(id),
        token_hash: Set(token_hash),
        ..Default::default()
    };
    match update.update(db).await {
        Ok(spinner) => Ok(spinner),
        Err(DbErr::RecordNotUpdated) => Err(Error::SpinnerNotFound),
        Err(error) => Err(Error::SaveSpinner(error)),
    }
}

/// Records that `spinner` is using the API now, unless that was already
/// recorded less than `SEEN_EVERY` ago.
pub async fn seen(db: &DatabaseConnection, spinner: &Model) -> Result<(), Error> {
    let now = SystemTime::now();
    if let Some(last) = spinner.last_seen
        && DateTimeUtc::from(now - SEEN_EVERY) < last
    {
        return Ok(());
    }
    let update = ActiveModel {
        id: Set(spinner.id),
        last_seen: Set(Some(DateTimeUtc::from(now))),
        ..Default::default()
    };
    update.update(db).await.map_err(Error::SaveSpinner)?;
    Ok(())
}

/// The spinner whose token is `token`, if there is one. A revoked token is
/// no spinner's.
pub async fn find_by_token(db: &impl ConnectionTrait, token: &str) -> Result<Option<Model>, Error> {
    Entity::find()
        .filter(Column::TokenHash.eq(hash(token)))
        .one(db)
        .await
        .map_err(Error::LoadSpinners)
}

/// The source for a spinner named `name`: in lowercase, with whatever isn't
/// an ASCII letter or digit as a `-` between them ("My Pixelfed" is
/// "my-pixelfed"), since it goes in the API's paths. Empty if there are
/// none.
fn source_for(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
}

/// A new token: 32 random bytes in hex, after a prefix that tells what it
/// is wherever it's found.
fn make_token() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(Error::MakeToken)?;
    Ok(format!("loom_sp_{}", hex(&bytes)))
}

/// How a token is stored: its SHA-256, in lowercase hex. A fast hash is
/// enough here, unlike for the password: tokens are long and random, so they
/// can't be guessed from their hash.
fn hash(token: &str) -> String {
    hex(&Sha256::digest(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_sources() {
        for (name, source) in [
            ("Mastodon", "mastodon"),
            ("My Pixelfed", "my-pixelfed"),
            ("  a / b_c! ", "a-b-c"),
            ("../entries", "entries"),
            ("日本 2", "2"),
            ("日本", ""),
            ("--", ""),
        ] {
            assert_eq!(source_for(name), source, "{name}");
        }
    }

    #[test]
    fn makes_tokens() {
        let token = make_token().unwrap();
        let random = token.strip_prefix("loom_sp_").unwrap();
        assert_eq!(random.len(), 64);
        assert!(random.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(token, make_token().unwrap());
    }

    #[test]
    fn hashes_tokens() {
        assert_eq!(
            hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
