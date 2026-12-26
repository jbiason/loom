//! ListenBrainz's API. Reading only needs the username: what users play and
//! love there is public.

use std::error::Error as _;

use loom_client::reqwest::{self, StatusCode, Url, blocking::Client};
use serde::{Deserialize, de::DeserializeOwned};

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

/// Why a request to ListenBrainz failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach ListenBrainz at {api}: {reason}")]
    Unreachable { api: String, reason: String },
    /// It answered with something else, such as a page.
    #[error("{api} answered ({status}), but not as ListenBrainz's API does")]
    NotTheApi { api: String, status: StatusCode },
    #[error("ListenBrainz has no user {0:?}")]
    UnknownUser(String),
    /// It answered with another error.
    #[error("{api} answered {status}: {message}")]
    Refused {
        api: String,
        status: StatusCode,
        message: String,
    },
}

/// ListenBrainz, for the songs of one user.
pub struct ListenBrainz {
    client: Client,
    api: String,
    user: String,
}

impl ListenBrainz {
    /// The ListenBrainz with its API at `api` (see `parse_url`), for the
    /// songs of `user`. Nothing is sent yet: `play_count` checks both.
    pub fn new(api: &str, user: &str) -> Self {
        let client = loom_client::http_client()
            .user_agent(USER_AGENT)
            .build()
            .expect("the client's settings are valid");
        Self {
            client,
            api: api.to_owned(),
            user: user.to_owned(),
        }
    }

    /// How many songs the user has played.
    pub fn play_count(&self) -> Result<u64, Error> {
        #[derive(Deserialize)]
        struct Answer {
            payload: Payload,
        }
        #[derive(Deserialize)]
        struct Payload {
            count: u64,
        }
        let url = self.at(&["user", &self.user, "listen-count"]);
        self.get::<Answer>(url).map(|answer| answer.payload.count)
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
        let response = self
            .client
            .get(url)
            .send()
            .map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        let body = response.text().map_err(|error| self.unreachable(&error))?;
        if !status.is_success() {
            return Err(self.refused(status, &body));
        }
        self.read(status, &body)
    }

    /// Reads an answer's JSON.
    fn read<T: DeserializeOwned>(&self, status: StatusCode, body: &str) -> Result<T, Error> {
        serde_json::from_str(body).map_err(|error| {
            let start: String = body.chars().take(200).collect();
            tracing::debug!(%status, %error, start, "Got an answer that can't be read");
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
        // An address the API doesn't have is a `404` too, so only the
        // message tells that the user is what's missing.
        if status == StatusCode::NOT_FOUND && message.starts_with("Cannot find user") {
            return Error::UnknownUser(self.user.clone());
        }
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
/// ListenBrainz of one's own, since nothing secret is sent.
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
    fn encodes_the_username() {
        let url = |api, user| {
            let listenbrainz = ListenBrainz::new(api, user);
            String::from(listenbrainz.at(&["user", user, "listen-count"]))
        };
        assert_eq!(
            url(DEFAULT_API, "me"),
            "https://api.listenbrainz.org/1/user/me/listen-count"
        );
        assert_eq!(
            url("https://a.example/music", "a b/ç?"),
            "https://a.example/music/1/user/a%20b%2F%C3%A7%3F/listen-count"
        );
    }
}
