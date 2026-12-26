//! Spinners: the `spinners` table, the programs that keep sending entries
//! through the API, each logging in with its own token.

use sea_orm::entity::prelude::*;
use sha2::{Digest, Sha256};

use super::Error;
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

/// The spinner whose token is `token`, if there is one. A revoked token is
/// no spinner's.
pub async fn find_by_token(db: &impl ConnectionTrait, token: &str) -> Result<Option<Model>, Error> {
    Entity::find()
        .filter(Column::TokenHash.eq(hash(token)))
        .one(db)
        .await
        .map_err(Error::LoadSpinners)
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
    fn hashes_tokens() {
        assert_eq!(
            hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
