//! Stremio's API. It has no documentation: this is what its own apps use, as
//! seen in their source code (<https://github.com/Stremio/stremio-core>).

use std::{collections::BTreeMap, error::Error as _};

use chrono::{DateTime, Utc};
use loom_client::reqwest::{
    self, StatusCode, Url,
    blocking::{Client, RequestBuilder},
};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// Where the account's data is.
const API: &str = "https://api.strem.io/api";

/// Where a program logs in with a link that the user approves in a browser.
const LINK_API: &str = "https://link.stremio.com/api/v2";

/// Where the API keeps what the user watched.
const LIBRARY: &str = "libraryItem";

/// The API's code for a key it doesn't know.
const NO_SESSION: i64 = 1;

/// The link API's code for a link that wasn't approved yet. It's also the one
/// for a link that expired, so they can't be told apart.
const NOT_APPROVED: i64 = 101;

/// Why a request to Stremio failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach Stremio: {0}")]
    Unreachable(String),

    /// It answered with something this program doesn't know how to read.
    #[error("Stremio answered ({0}), but not as expected; its API may have changed")]
    Unexpected(StatusCode),
    #[error("Stremio doesn't take this login")]
    WrongKey,

    /// It answered with another error.
    #[error("Stremio answered with an error: {message} ({code})")]
    Refused { code: i64, message: String },
}

/// A way to log in: the user opens `link` in a browser, and approves it
/// there.
#[derive(Debug, Deserialize)]
pub struct Link {
    pub link: String,

    /// What `Stremio::key` asks with.
    pub code: String,
}

/// What Stremio knows about a title the user opened or added.
#[derive(Debug, Deserialize)]
pub struct Title {
    /// From IMDb ("tt0903747"), or whatever the add-on it's from uses.
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub state: Playback,
}

/// What a title is.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Movie,
    Series,

    /// Live TV, a channel, or a type made up by an add-on.
    #[serde(other)]
    Other,
}

/// How much of a title was played. The times are in milliseconds.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playback {
    /// It also changes when the title is only opened for a moment, and when a
    /// movie is marked by hand. Marking an episode may only move it to when
    /// that episode came out.
    #[serde(default, deserialize_with = "read_date")]
    pub last_watched: Option<DateTime<Utc>>,

    /// How many times it was watched: for a series, each episode counts. It
    /// also grows when the title is marked by hand.
    pub times_watched: u64,

    /// 1 once most of the current movie or episode was played. Marking it by
    /// hand doesn't change this.
    pub flagged_watched: u64,

    /// How much of the current movie or episode was played.
    pub time_watched: u64,

    /// How much of the title was played, ever. For a series, Stremio counts
    /// some of it twice.
    pub overall_time_watched: u64,

    /// Where the current movie or episode was left. It goes back to the start
    /// after the end.
    pub time_offset: u64,

    /// Of the current movie or episode.
    pub duration: u64,

    /// The current movie or episode. After the end of an episode, it's
    /// already the next one.
    #[serde(default, rename = "video_id", deserialize_with = "read_text")]
    pub video_id: Option<String>,

    /// Which episodes were watched (see `watched`). Movies may have
    /// something here too, without a meaning.
    #[serde(default, deserialize_with = "read_text")]
    pub watched: Option<String>,
}

/// Reads a text that is null or empty when there's none.
fn read_text<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    Ok(Option::deserialize(input)?.filter(|text: &String| !text.is_empty()))
}

/// Reads a date that is null or empty when there's none.
fn read_date<'de, D: Deserializer<'de>>(input: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    read_text(input)?
        .map(|date| date.parse().map_err(serde::de::Error::custom))
        .transpose()
}

/// Every answer has one or the other, both with the status `200`.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer<T> {
    Result(T),
    Error { code: i64, message: String },
}

/// Stremio's API.
pub struct Stremio {
    client: Client,
}

impl Stremio {
    /// Nothing is sent yet.
    pub fn new() -> Self {
        Self {
            client: loom_client::http_client()
                .build()
                .expect("the client's settings are valid"),
        }
    }

    /// Makes a new link to log in with.
    pub fn link(&self) -> Result<Link, Error> {
        send(self.client.get(link_url("create", &[("type", "Create")])))
    }

    /// The account's key, once the user approved the link with this `code`.
    /// `None` if they didn't yet, or if the link expired.
    pub fn key(&self, code: &str) -> Result<Option<String>, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Approved {
            auth_key: String,
        }
        let url = link_url("read", &[("type", "Read"), ("code", code)]);
        let answer = send::<Approved>(self.client.get(url));
        match answer {
            Ok(Approved { auth_key }) => Ok(Some(auth_key)),
            Err(Error::Refused {
                code: NOT_APPROVED, ..
            }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// When each title in the account last changed, by its id, in
    /// milliseconds since 1970.
    pub fn changes(&self, key: &str) -> Result<BTreeMap<String, i64>, Error> {
        send(
            self.client
                .post(format!("{API}/datastoreMeta"))
                .json(&json!({
                    "authKey": key,
                    "collection": LIBRARY,
                })),
        )
        .map(|changes: Vec<(String, i64)>| changes.into_iter().collect())
    }

    /// The titles with these ids. One that can't be read is left out, with a
    /// warning, so that it doesn't stop the others.
    pub fn titles(&self, key: &str, ids: &[&str]) -> Result<Vec<Title>, Error> {
        send(
            self.client
                .post(format!("{API}/datastoreGet"))
                .json(&json!({
                    "authKey": key,
                    "collection": LIBRARY,
                    "ids": ids,
                    "all": false,
                })),
        )
        .map(read_titles)
    }
}

/// Reads the titles, leaving out the ones that can't be read.
fn read_titles(titles: Vec<Value>) -> Vec<Title> {
    titles
        .into_iter()
        .filter_map(|title| {
            let id = title["_id"].as_str().unwrap_or_default().to_owned();
            serde_json::from_value(title)
                .inspect_err(|error| {
                    tracing::warn!(id, %error, "Left out a title that can't be read");
                })
                .ok()
        })
        .collect()
}

/// The address of the link API's `path`, with the encoded `parameters`.
fn link_url(path: &str, parameters: &[(&str, &str)]) -> Url {
    Url::parse_with_params(&format!("{LINK_API}/{path}"), parameters)
        .expect("only the parameters vary, and they're encoded")
}

/// Makes a request, and turns the error answers into errors.
fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, Error> {
    let response = request.send().map_err(|error| unreachable(&error))?;
    let status = response.status();
    let body = response.text().map_err(|error| unreachable(&error))?;
    read(status, &body)
}

/// Reads an answer.
fn read<T: DeserializeOwned>(status: StatusCode, body: &str) -> Result<T, Error> {
    match serde_json::from_str(body) {
        Ok(Answer::Result(result)) => Ok(result),
        Ok(Answer::Error {
            code: NO_SESSION, ..
        }) => Err(Error::WrongKey),
        Ok(Answer::Error { code, message }) => Err(Error::Refused { code, message }),
        Err(error) => {
            // Without the body, since it may have the key.
            tracing::debug!(%status, %error, "Got an answer that can't be read");
            Err(Error::Unexpected(status))
        }
    }
}

/// The error for a request that got no answer that can be read.
fn unreachable(error: &reqwest::Error) -> Error {
    Error::Unreachable(reason(error))
}

/// Why a request failed. `reqwest`'s message only says that it did; what
/// happened (a name not found, a bad certificate) is in the errors behind it.
pub fn reason(error: &reqwest::Error) -> String {
    let mut reason = error.source();
    while let Some(next) = reason.and_then(|error| error.source()) {
        reason = Some(next);
    }
    reason.map_or_else(|| error.to_string(), |reason| reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_results() {
        let body = r#"{"result":{"success":true,"code":"AB12",
            "link":"https://link.stremio.com/AB12","qrcode":"data:..."}}"#;
        let link: Link = read(StatusCode::OK, body).unwrap();
        assert_eq!(link.code, "AB12");
        assert_eq!(link.link, "https://link.stremio.com/AB12");
    }

    #[test]
    fn reads_errors() {
        let read = |body| read::<Link>(StatusCode::OK, body).unwrap_err();

        let error = read(r#"{"error":{"code":1,"message":"Session does not exist"}}"#);
        assert!(matches!(error, Error::WrongKey), "{error:?}");
        let error = read(r#"{"error":{"code":101,"message":"Invalid or expired token"}}"#);
        assert!(
            matches!(
                error,
                Error::Refused {
                    code: NOT_APPROVED,
                    ..
                }
            ),
            "{error:?}"
        );
        let error = read("<html>");
        assert!(matches!(error, Error::Unexpected(_)), "{error:?}");
    }

    #[test]
    fn reads_titles() {
        let state = json!({
            "lastWatched": "2026-12-26T23:58:35.135Z", "timesWatched": 3, "flaggedWatched": 0,
            "timeWatched": 0, "overallTimeWatched": 16571180, "timeOffset": 1,
            "duration": 2633631, "video_id": "tt10986410:4:5", "noNotif": false,
            "watched": "tt10986410:4:4:47:eJxjYACCAgYAAOcAcQ==",
        });
        let mut unopened = state.clone();
        unopened["lastWatched"] = json!("");
        unopened["video_id"] = Value::Null;
        unopened["watched"] = json!("");
        let titles = read_titles(vec![
            json!({"_id": "tt10986410", "name": "Ted Lasso", "type": "series", "state": state}),
            json!({"_id": "broken", "name": "No state", "type": "movie"}),
            json!({"_id": "x:1", "name": "Another", "type": "made up", "state": unopened}),
        ]);

        assert_eq!(titles.len(), 2);
        assert_eq!(titles[0].kind, Kind::Series);
        assert_eq!(
            titles[0].state.last_watched,
            Some("2026-12-26T23:58:35.135Z".parse().unwrap())
        );
        assert_eq!(titles[1].kind, Kind::Other);
        assert_eq!(titles[1].state.last_watched, None);
        assert_eq!(titles[1].state.video_id, None);
        assert_eq!(titles[1].state.watched, None);
    }
}
