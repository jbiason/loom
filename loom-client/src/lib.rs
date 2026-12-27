//! A client for Loom's API, for spools and spinners.
//!
//! It's blocking: both do one thing after another, so there's nothing to
//! gain from async.
//!
//! `http_client` also makes clients for other servers, with `reqwest` as
//! re-exported here.
//!
//! It also has what the spinners would otherwise repeat: their files
//! (`spinner`), asking questions (`terminal`), when days start and end
//! (`timezone`, `days`), and writing text and HTML as Markdown (`markdown`,
//! `html`).

pub mod days;
pub mod html;
pub mod markdown;
pub mod spinner;
pub mod terminal;
pub mod timezone;

use std::time::Duration;

pub use reqwest;
use reqwest::{
    StatusCode,
    blocking::{Client, ClientBuilder, RequestBuilder, Response},
};
use serde::{Deserialize, Serialize};

/// The settings of an HTTP client that can use `https://`. Every client has
/// to come from here: `reqwest` panics making one until the process has a
/// cryptography library, which is `ring`, as Loom's database libraries use.
pub fn http_client() -> ClientBuilder {
    // Deprecated for lacking post-quantum key exchange, not for being unsafe
    // today. The alternative, `aws-lc-rs`, would be a second cryptography
    // library in the tree, with C code to compile.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    // Fails if there's one already, from an earlier call.
    let _ = provider.install_default();
    Client::builder().user_agent(concat!("Loom/", env!("CARGO_PKG_VERSION")))
}

/// How long an upload may take. `reqwest`'s 30 seconds are short for a large
/// file on a slow connection.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How to log in to Loom's API.
pub enum Login {
    /// With the account, as spools do.
    Account { user: String, password: String },

    /// With a spinner's token, from Loom's settings page.
    Token(String),
}

/// Why a request failed. The variants tell what can be done about it.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Loom didn't answer, or not in full. It may be down, so the same
    /// request may work later.
    #[error("can't reach Loom at {api}: {error}")]
    Unreachable { api: String, error: reqwest::Error },

    /// Loom doesn't know the username and password.
    #[error("wrong username or password")]
    WrongAccount,

    /// Loom doesn't know the token: it's mistyped, replaced or revoked.
    #[error("wrong or revoked token")]
    WrongToken,

    /// Loom answered with another error, with its message. A `5xx` status is
    /// a problem in Loom; any other is one in the request, which would fail
    /// again.
    #[error("{status}: {message}")]
    Refused { status: StatusCode, message: String },
}

/// What Loom answers to `Loom::health`.
#[derive(Debug, Deserialize)]
pub struct Health {
    /// Loom's version.
    pub version: String,

    /// The `source` a spinner's entries must be sent with; `None` for the
    /// account, which may use any.
    pub source: Option<String>,

    /// The timezone Loom shows dates in, as an IANA name such as
    /// "America/Sao_Paulo".
    pub timezone: String,
}

/// An entry to send.
#[derive(Serialize)]
pub struct Entry<'a> {
    /// When it happened, in RFC 3339.
    pub occurred_at: &'a str,

    /// The thread's name; Loom creates it if it doesn't exist.
    pub thread: &'a str,

    /// Markdown.
    pub content: &'a str,

    /// The ids of its uploads (see `Loom::upload`).
    pub attachments: &'a [i32],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,

    /// A link to the original.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<&'a str>,
}

/// Where an entry happened, or a photo was taken, in degrees.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Location {
    pub lat: f64,
    pub lon: f64,
}

/// A file that Loom has, to attach to an entry.
#[derive(Debug, Deserialize)]
pub struct Uploaded {
    /// What to list in the entry's `attachments`.
    pub id: i32,

    /// Where it was taken, if it's a photo that says it.
    pub location: Option<Location>,
}

/// Loom's API, logged in with every request.
pub struct Loom {
    client: Client,
    api: String,
    login: Login,
}

impl Loom {
    /// The API at `address`, which gets `http://` if it has no scheme.
    /// Nothing is sent yet: `health` checks the address and the login.
    pub fn new(address: &str, login: Login) -> Self {
        Self {
            client: http_client()
                .build()
                .expect("the client's settings are valid"),
            api: api_url(address),
            login,
        }
    }

    /// Checks the address and the login.
    pub fn health(&self) -> Result<Health, Error> {
        let request = self.client.get(format!("{}/v1/health", self.api));
        let response = self.send(request)?;
        self.read(response)
    }

    /// Uploads a file, to attach to an entry sent after it.
    pub fn upload(
        &self,
        name: &str,
        content_type: &str,
        content: Vec<u8>,
    ) -> Result<Uploaded, Error> {
        let request = self
            .client
            .post(format!("{}/v1/attachments?name={}", self.api, encode(name)))
            .timeout(UPLOAD_TIMEOUT)
            .header("content-type", content_type)
            .body(content);
        let response = self.send(request)?;
        self.read(response)
    }

    /// Sends an entry, known by `source` and its id there, replacing the one
    /// sent before with the same ones. Returns whether it's new.
    pub fn put(&self, source: &str, external_id: &str, entry: &Entry<'_>) -> Result<bool, Error> {
        let request = self
            .client
            .put(format!(
                "{}/v1/entries/{}/{}",
                self.api,
                encode(source),
                encode(external_id)
            ))
            .json(entry);
        let response = self.send(request)?;
        Ok(response.status() == StatusCode::CREATED)
    }

    /// Sends a request, logged in, and turns the error answers into errors.
    fn send(&self, request: RequestBuilder) -> Result<Response, Error> {
        let request = match &self.login {
            Login::Account { user, password } => request.basic_auth(user, Some(password)),
            Login::Token(token) => request.bearer_auth(token),
        };
        let response = request.send().map_err(|error| self.unreachable(error))?;
        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::UNAUTHORIZED => Err(match self.login {
                Login::Account { .. } => Error::WrongAccount,
                Login::Token(_) => Error::WrongToken,
            }),
            status => Err(Error::Refused {
                status,
                message: error_message(response),
            }),
        }
    }

    /// Reads a successful answer's JSON.
    fn read<T: serde::de::DeserializeOwned>(&self, response: Response) -> Result<T, Error> {
        response.json().map_err(|error| self.unreachable(error))
    }

    /// The error for a request that got no answer that can be read.
    fn unreachable(&self, error: reqwest::Error) -> Error {
        Error::Unreachable {
            api: self.api.clone(),
            error,
        }
    }
}

/// An error answer's message. Loom always sends one, but something between
/// it and here (such as a proxy) may answer instead.
fn error_message(response: Response) -> String {
    #[derive(Deserialize)]
    struct ApiError {
        error: String,
    }
    match response.json::<ApiError>() {
        Ok(error) => error.error,
        Err(_) => "no message".to_owned(),
    }
}

/// The API's address as a base URL: with `http://` if it has no scheme
/// (`127.0.0.1:8081`), and without a slash at the end.
fn api_url(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    if address.contains("://") {
        address.to_owned()
    } else {
        format!("http://{address}")
    }
}

/// The content type of a file with this extension, for `Loom::upload`.
pub fn content_type(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "webp" => "image/webp",
        "mov" => "video/quicktime",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Percent-encodes a path segment or a query value (most ids need nothing,
/// but file names often do).
fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_urls() {
        assert_eq!(api_url("127.0.0.1:8089"), "http://127.0.0.1:8089");
        assert_eq!(api_url("localhost:8081/"), "http://localhost:8081");
        assert_eq!(api_url("http://127.0.0.1:8081/"), "http://127.0.0.1:8081");
        assert_eq!(api_url("https://loom.example"), "https://loom.example");
    }

    #[test]
    fn encodes_ids() {
        assert_eq!(encode("0A1B-c2"), "0A1B-c2");
        assert_eq!(encode("<a@b>"), "%3Ca%40b%3E");
    }
}
