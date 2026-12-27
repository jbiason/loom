//! Cinemeta, Stremio's own service with information about movies and series.
//! It's public, and only knows titles by their IMDb ids.

use loom_client::reqwest::{StatusCode, blocking::Client};
use serde::Deserialize;

use crate::stremio::{Kind, reason};

const ADDRESS: &str = "https://v3-cinemeta.strem.io";

/// Why a request to Cinemeta failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach Cinemeta: {0}")]
    Unreachable(String),

    /// It answered with something this program doesn't know how to read.
    #[error("Cinemeta answered ({0}), but not as expected")]
    Unexpected(StatusCode),
}

/// What Cinemeta has about a title. There's much more in each.
#[derive(Debug, Deserialize)]
pub struct Info {
    pub name: String,

    /// Of a series, it's a range ("2008–2013").
    pub year: Option<String>,

    /// The summary, in English.
    pub description: Option<String>,

    /// The episodes of a series, in order (see `read`).
    #[serde(default)]
    pub videos: Vec<Episode>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Episode {
    /// The series' id, the season and the number ("tt0903747:2:2").
    pub id: String,
    pub name: Option<String>,

    /// 0 for the specials.
    pub season: Option<u32>,
    pub episode: Option<u32>,

    /// The summary, in English.
    pub description: Option<String>,
}

pub struct Cinemeta {
    client: Client,
}

impl Cinemeta {
    /// Nothing is sent yet.
    pub fn new() -> Self {
        Self {
            client: loom_client::http_client()
                .build()
                .expect("the client's settings are valid"),
        }
    }

    /// What it has about a title, if it knows it.
    pub fn info(&self, kind: Kind, id: &str) -> Result<Option<Info>, Error> {
        let kind = match kind {
            Kind::Movie => "movie",
            Kind::Series => "series",
            Kind::Other => return Ok(None),
        };
        if !is_imdb(id) {
            return Ok(None);
        }
        let response = self
            .client
            .get(format!("{ADDRESS}/meta/{kind}/{id}.json"))
            .send()
            .map_err(|error| Error::Unreachable(reason(&error)))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let body = response
            .text()
            .map_err(|error| Error::Unreachable(reason(&error)))?;
        let info = read(&body).map_err(|error| {
            tracing::debug!(%status, %error, id, "Got an answer that can't be read");
            Error::Unexpected(status)
        })?;
        if let Some(info) = &info {
            tracing::debug!(
                id,
                name = info.name,
                year = info.year,
                summary = info.description,
                episodes = info.videos.len(),
                "Got a title's information"
            );
        }
        Ok(info)
    }
}

/// Whether an id is from IMDb. It's also safe to put in an address.
pub fn is_imdb(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Reads an answer. The one for a title it doesn't know is empty (`{}`).
fn read(body: &str) -> serde_json::Result<Option<Info>> {
    #[derive(Deserialize)]
    struct Answer {
        meta: Option<Info>,
    }
    let mut info = serde_json::from_str::<Answer>(body)?.meta;
    if let Some(info) = &mut info {
        // The order Stremio marks the watched ones in.
        info.videos
            .sort_by_key(|video| (video.season, video.episode));
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_series_in_order() {
        let info = read(
            r#"{"meta": {"name": "Breaking Bad", "year": "2008–2013", "director": null,
                "description": "A chemistry teacher...", "videos": [
                {"id": "tt0903747:1:2", "name": "Cat's in the Bag...", "season": 1, "episode": 2,
                 "number": 2, "description": "Walt and Jesse..."},
                {"id": "tt0903747:1:1", "name": "Pilot", "season": 1, "episode": 1},
                {"id": "tt0903747:0:1", "season": 0, "episode": 1}]}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(info.name, "Breaking Bad");
        let ids: Vec<&str> = info.videos.iter().map(|video| video.id.as_str()).collect();
        assert_eq!(ids, ["tt0903747:0:1", "tt0903747:1:1", "tt0903747:1:2"]);
        assert_eq!(info.videos[0].name, None);
        assert_eq!(
            info.videos[2].description.as_deref(),
            Some("Walt and Jesse...")
        );
    }

    #[test]
    fn reads_what_it_does_not_know() {
        assert!(read("{}").unwrap().is_none());
        assert!(read("<html>").is_err());
    }

    #[test]
    fn tells_imdb_ids() {
        assert!(is_imdb("tt0903747"));
        for id in ["", "tt", "kitsu:1", "tt1/../x", "tt0903747:1:1"] {
            assert!(!is_imdb(id), "{id}");
        }
    }
}
