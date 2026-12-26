//! ListenBrainz's API, logged in with the user's token. What users play and
//! love there is public, but it answers most requests without a token with a
//! check for bots.

use std::{
    cell::Cell,
    error::Error as _,
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use loom_client::reqwest::{
    self, StatusCode, Url,
    blocking::{Client, Response},
    header::HeaderMap,
};
use serde::{Deserialize, de::DeserializeOwned};

use crate::day::Play;

/// The API's and the site's addresses, unless the user has another
/// ListenBrainz. The site doesn't answer the API's requests.
pub const DEFAULT_API: &str = "https://api.listenbrainz.org";
pub const DEFAULT_SITE: &str = "https://listenbrainz.org";

/// Who makes the requests. ListenBrainz requires a way to contact the
/// program's authors in it, in this format.
const USER_AGENT: &str = concat!(
    "Loom/",
    env!("CARGO_PKG_VERSION"),
    " ( https://codeberg.org/jbiason/loom )"
);

/// The time between requests: it allows one per second.
const INTERVAL: Duration = Duration::from_secs(1);

/// How many times to wait for a request when asked to slow down.
const MAX_WAITS: u32 = 5;

/// How long to wait when asked to slow down without being told for how long,
/// and the longest to wait, in seconds.
const WAIT: u64 = 10;
const MAX_WAIT: u64 = 10 * 60;

/// How many plays to ask for at a time, the most it gives.
const PAGE: usize = 1000;

/// What the page of its bot check has.
const BOT_CHECK: &str = "Verifying your browser";

/// Why a request to ListenBrainz failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach ListenBrainz at {api}: {reason}")]
    Unreachable { api: String, reason: String },
    /// It answered with something else, such as a page.
    #[error("{api} answered ({status}), but not as ListenBrainz's API does")]
    NotTheApi { api: String, status: StatusCode },
    /// It asks for proof of being a browser, which is meant to keep programs
    /// out, so it's respected.
    #[error("{api} answered with a check for bots instead of data; try again later")]
    BotCheck { api: String },
    #[error("wrong or reset ListenBrainz token")]
    WrongToken,
    /// It answered with another error.
    #[error("{api} answered {status}: {message}")]
    Refused {
        api: String,
        status: StatusCode,
        message: String,
    },
}

/// A play, as ListenBrainz has it. There's much more in each.
#[derive(Clone, Debug, Deserialize)]
struct Listen {
    /// In seconds since 1970.
    listened_at: i64,
    /// The song's id: with the time, it's unique for the user.
    recording_msid: String,
    track_metadata: Track,
}

/// The names as the player sent them, not as ListenBrainz matched them,
/// which can be wrong.
#[derive(Clone, Debug, Deserialize)]
struct Track {
    artist_name: String,
    track_name: String,
}

/// ListenBrainz's API, logged in with every request.
pub struct ListenBrainz {
    client: Client,
    api: String,
    token: String,
    /// When the last request was made.
    last_request: Cell<Option<Instant>>,
}

impl ListenBrainz {
    /// The API at `api` (see `parse_url`). Nothing is sent yet: `user` checks
    /// the address and the token.
    pub fn new(api: &str, token: &str) -> Self {
        let client = loom_client::http_client()
            .user_agent(USER_AGENT)
            .build()
            .expect("the client's settings are valid");
        Self {
            client,
            api: api.to_owned(),
            token: token.to_owned(),
            last_request: Cell::new(None),
        }
    }

    /// Checks the address and the token, and returns the username it's from.
    pub fn user(&self) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Answer {
            /// Missing for a wrong token, which isn't an error status.
            user_name: Option<String>,
        }
        let answer: Answer = self.get(self.at(&["validate-token"]))?;
        answer.user_name.ok_or(Error::WrongToken)
    }

    /// The songs `user` played from `from` until right before `until`, from
    /// the oldest.
    pub fn plays(
        &self,
        user: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Vec<Play>, Error> {
        #[derive(Deserialize)]
        struct Answer {
            payload: Payload,
        }
        #[derive(Deserialize)]
        struct Payload {
            listens: Vec<Listen>,
        }
        let listens = read_pages(from.timestamp(), |after| {
            let mut url = self.at(&["user", user, "listens"]);
            // Both leave out their own second.
            url.query_pairs_mut()
                .append_pair("min_ts", &after.to_string())
                .append_pair("max_ts", &until.timestamp().to_string())
                .append_pair("count", &PAGE.to_string());
            self.get(url).map(|answer: Answer| answer.payload.listens)
        })?;
        let plays = listens.into_iter().filter_map(|listen| {
            Some(Play {
                at: DateTime::from_timestamp(listen.listened_at, 0)?,
                artist: listen.track_metadata.artist_name,
                title: listen.track_metadata.track_name,
            })
        });
        Ok(plays.collect())
    }

    /// The API's address for `path`, whose parts are encoded.
    fn at(&self, path: &[&str]) -> Url {
        let mut url = Url::parse(&self.api).expect("the address was checked by `parse_url`");
        url.path_segments_mut()
            .expect("`http` addresses have a path")
            .pop_if_empty()
            .push("1")
            .extend(path);
        url
    }

    /// Asks for `url`, and turns the error answers into errors.
    fn get<T: DeserializeOwned>(&self, url: Url) -> Result<T, Error> {
        let response = self.send(&url).map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        let body = response.text().map_err(|error| self.unreachable(&error))?;
        if !status.is_success() {
            return Err(self.refused(status, &body));
        }
        self.read(status, &body)
    }

    /// Asks for `url`, no sooner than ListenBrainz allows, and again if it
    /// asks to slow down.
    fn send(&self, url: &Url) -> reqwest::Result<Response> {
        let mut waits = 0;
        loop {
            if let Some(last) = self.last_request.get() {
                thread::sleep(INTERVAL.saturating_sub(last.elapsed()));
            }
            self.last_request.set(Some(Instant::now()));
            let response = self
                .client
                .get(url.clone())
                .header("authorization", format!("Token {}", self.token))
                .send()?;
            if response.status() != StatusCode::TOO_MANY_REQUESTS || waits == MAX_WAITS {
                return Ok(response);
            }
            waits += 1;
            let seconds = wait_time(response.headers());
            tracing::warn!(seconds, "ListenBrainz asks to slow down; waiting");
            thread::sleep(Duration::from_secs(seconds));
        }
    }

    /// Reads an answer's JSON.
    fn read<T: DeserializeOwned>(&self, status: StatusCode, body: &str) -> Result<T, Error> {
        serde_json::from_str(body).map_err(|error| {
            let start: String = body.chars().take(200).collect();
            tracing::debug!(%status, %error, start, "Got an answer that can't be read");
            if body.contains(BOT_CHECK) {
                return Error::BotCheck {
                    api: self.api.clone(),
                };
            }
            Error::NotTheApi {
                api: self.api.clone(),
                status,
            }
        })
    }

    /// The error in an error answer.
    fn refused(&self, status: StatusCode, body: &str) -> Error {
        #[derive(Deserialize)]
        struct ApiError {
            error: String,
        }
        let message = match self.read::<ApiError>(status, body) {
            Ok(ApiError { error }) => error,
            Err(error) => return error,
        };
        Error::Refused {
            api: self.api.clone(),
            status,
            message: message.trim_end_matches('.').to_owned(),
        }
    }

    fn unreachable(&self, error: &reqwest::Error) -> Error {
        Error::Unreachable {
            api: self.api.clone(),
            reason: reason(error),
        }
    }
}

/// Reads the plays since `from`, and returns them from the oldest. `page`
/// gives the first ones after a time, up to `PAGE`.
fn read_pages(
    from: i64,
    mut page: impl FnMut(i64) -> Result<Vec<Listen>, Error>,
) -> Result<Vec<Listen>, Error> {
    let mut listens = Vec::new();
    let mut after = from - 1;
    loop {
        let next = page(after)?;
        let full = next.len() >= PAGE;
        let newest = next.iter().map(|listen| listen.listened_at).max();
        listens.extend(next);
        let Some(newest) = newest.filter(|_| full) else {
            break;
        };
        // The page may have ended between two plays of the same second, so
        // that second is asked for again, unless the page had nothing else.
        after = if newest - 1 > after {
            newest - 1
        } else {
            newest
        };
    }
    // The seconds asked for again came twice.
    let key = |listen: &Listen| (listen.listened_at, listen.recording_msid.clone());
    listens.sort_by_key(key);
    listens.dedup_by_key(|listen| key(listen));
    Ok(listens)
}

/// How long ListenBrainz asks to wait, in seconds.
fn wait_time(headers: &HeaderMap) -> u64 {
    headers
        .get("x-ratelimit-reset-in")
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .map_or(WAIT, |seconds| seconds.clamp(1, MAX_WAIT))
}

/// The page on the site with the user's plays from right before `until`
/// back.
pub fn plays_page(site: &str, user: &str, until: DateTime<Utc>) -> String {
    let mut url = Url::parse(site).expect("the address was checked by `parse_url`");
    url.path_segments_mut()
        .expect("`http` addresses have a path")
        .pop_if_empty()
        .extend(["user", user, ""]);
    url.query_pairs_mut()
        .append_pair("max_ts", &until.timestamp().to_string());
    url.into()
}

/// Why a request failed. `reqwest`'s message only says that it did; what
/// happened (a name not found, a bad certificate) is in the errors behind it.
fn reason(error: &reqwest::Error) -> String {
    let mut reason = error.source();
    while let Some(next) = reason.and_then(|error| error.source()) {
        reason = Some(next);
    }
    reason.map_or_else(|| error.to_string(), |reason| reason.to_string())
}

/// The address the user typed, of the API or the site: with `https://` if it
/// has no scheme, and without a slash at the end. `http://` works too, for a
/// ListenBrainz of one's own.
pub fn parse_url(answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    let address = if answer.contains("://") {
        answer.to_owned()
    } else {
        format!("https://{answer}")
    };
    let invalid = || format!("{answer:?} isn't a web address");
    let mut url = Url::parse(&address).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid());
    }
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_addresses() {
        for (answer, address) in [
            ("api.listenbrainz.org", DEFAULT_API),
            (" https://api.listenbrainz.org/ ", DEFAULT_API),
            ("http://localhost:8100", "http://localhost:8100"),
            ("https://a.example/music/?x=1#y", "https://a.example/music"),
        ] {
            assert_eq!(parse_url(answer).as_deref(), Ok(address), "{answer}");
        }
        for answer in ["", "ftp://a.example", "https://", "a b"] {
            assert!(parse_url(answer).is_err(), "{answer}");
        }
    }

    #[test]
    fn reads_every_page() {
        // More in the same second than what's left of the first page.
        let all: Vec<_> = (0..2500)
            .map(|number| Listen {
                listened_at: 100 + number / 7,
                recording_msid: format!("{number:04}"),
                track_metadata: Track {
                    artist_name: "A".to_owned(),
                    track_name: "a".to_owned(),
                },
            })
            .collect();
        let mut pages = 0;
        let listens = read_pages(101, |after| {
            pages += 1;
            let page = all.iter().filter(|listen| listen.listened_at > after);
            let mut page: Vec<_> = page.take(PAGE).cloned().collect();
            page.reverse();
            Ok(page)
        });
        let ids: Vec<_> = listens
            .unwrap()
            .into_iter()
            .map(|listen| listen.recording_msid)
            .collect();
        let expected: Vec<_> = (7..2500).map(|number| format!("{number:04}")).collect();
        assert_eq!(ids, expected);
        assert_eq!(pages, 3);
    }

    #[test]
    fn links_to_the_plays() {
        let until = DateTime::from_timestamp(1_798_254_000, 0).unwrap();
        assert_eq!(
            plays_page(DEFAULT_SITE, "a b", until),
            "https://listenbrainz.org/user/a%20b/?max_ts=1798254000"
        );
    }

    #[test]
    fn encodes_the_username() {
        let url = |api, user| {
            let listenbrainz = ListenBrainz::new(api, "token");
            String::from(listenbrainz.at(&["user", user, "listens"]))
        };
        assert_eq!(
            url(DEFAULT_API, "me"),
            "https://api.listenbrainz.org/1/user/me/listens"
        );
        assert_eq!(
            url("https://a.example/music", "a b/ç?"),
            "https://a.example/music/1/user/a%20b%2F%C3%A7%3F/listens"
        );
    }
}
