//! Stremio's API. It has no documentation: this is what its own apps use, as
//! seen in their source code (<https://github.com/Stremio/stremio-core>).

use std::{collections::BTreeMap, error::Error as _};

use loom_client::reqwest::{
    self, StatusCode, Url,
    blocking::{Client, RequestBuilder},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;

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

/// `reqwest`'s message only says that a request failed; what happened (a name
/// not found, a bad certificate) is in the errors behind it.
fn unreachable(error: &reqwest::Error) -> Error {
    let mut reason = error.source();
    while let Some(next) = reason.and_then(|error| error.source()) {
        reason = Some(next);
    }
    Error::Unreachable(reason.map_or_else(|| error.to_string(), |reason| reason.to_string()))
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
}
