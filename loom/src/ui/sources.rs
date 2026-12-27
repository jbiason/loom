//! The names of the sources of entries sent through the API, for the "via"
//! on their cards.

use std::collections::HashMap;

use topcoat::context::Cx;

use super::database;
use crate::db;

/// The names of the spools' sources. Unlike spinners, they aren't added in
/// Loom, so there's nowhere else to get them from. ListenBrainz's is also its
/// spinner's, whose name wins if there's one.
const SPOOLS: [(&str, &str); 2] = [("dayone", "Day One"), ("listenbrainz", "ListenBrainz")];

/// The sources' names. A page loads them once, for all of its cards.
pub struct Sources(HashMap<String, String>);

impl Sources {
    /// Loads the names: the spools', and the spinners' as typed in the
    /// settings page, revoked ones included. If the spinners can't be
    /// loaded, that's logged, and their entries show the source as sent:
    /// it's no reason not to show them.
    pub async fn load(cx: &Cx) -> Self {
        let spinners = db::spinner::list(database(cx))
            .await
            .unwrap_or_else(|error| {
                tracing::error!(?error, "Failed to load the spinners");
                Vec::new()
            });
        Self::new(spinners)
    }

    /// The names of the spools' sources and of these spinners'.
    fn new(spinners: Vec<db::spinner::Model>) -> Self {
        let spools = SPOOLS.map(|(source, name)| (source.to_owned(), name.to_owned()));
        let spinners = spinners
            .into_iter()
            .map(|spinner| (spinner.source, spinner.name));
        Self(spools.into_iter().chain(spinners).collect())
    }

    /// The name of the entry's source, or the source as sent if it's an
    /// unknown one; `None` for an entry made in Loom.
    pub fn name<'a>(&'a self, entry: &'a db::entry::Model) -> Option<&'a str> {
        let source = entry.source.as_deref()?;
        Some(self.0.get(source).map_or(source, String::as_str))
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::Sources;
    use crate::db;

    #[test]
    fn names_sources() {
        let sources = Sources::new(vec![db::spinner::Model {
            id: 1,
            name: "My Mastodon".to_owned(),
            source: "my-mastodon".to_owned(),
            token_hash: None,
            last_seen: None,
        }]);
        for (source, name) in [
            (Some("my-mastodon"), Some("My Mastodon")),
            (Some("dayone"), Some("Day One")),
            (Some("listenbrainz"), Some("ListenBrainz")),
            (Some("other"), Some("other")),
            (None, None),
        ] {
            let entry = db::entry::Model {
                id: 1,
                date: Utc::now(),
                content: String::new(),
                thread_id: 1,
                latitude: None,
                longitude: None,
                source: source.map(str::to_owned),
                external_id: None,
                source_url: None,
            };
            assert_eq!(sources.name(&entry), name);
        }
    }
}
