//! The Mastodon client API, which Pixelfed has too: logging in with OAuth,
//! and reading the account and its posts. The differences between the two
//! stay in here.

use std::error::Error as _;

use loom_client::reqwest::{
    self, StatusCode, Url,
    blocking::{Client, RequestBuilder},
    redirect::Policy,
};
use serde::{Deserialize, de::DeserializeOwned};

/// Tells the server to show the code instead of sending it to an address.
const SHOW_CODE: &str = "urn:ietf:wg:oauth:2.0:oob";

/// The permission asked for: only reading. Always given, since Pixelfed's
/// default includes writing.
const SCOPE: &str = "read";

/// Why a request to the server failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not as this API does.
    #[error("can't reach {url}: {reason}")]
    Unreachable { url: String, reason: String },
    /// The login expired or was revoked.
    #[error("the server doesn't take the login")]
    Unauthorized,
    /// It answered with another error.
    #[error("the server answered {status}: {message}")]
    Refused { status: StatusCode, message: String },
}

/// The spinner as registered with a server.
#[derive(Deserialize)]
pub struct App {
    client_id: String,
    client_secret: String,
}

/// An account on the server.
#[derive(Debug, Deserialize)]
pub struct Account {
    pub id: String,
    pub username: String,
}

/// A post: only what the spinner uses.
#[derive(Debug, Deserialize)]
pub struct Post {
    pub id: String,
    pub account: Account,
}

/// A server, logged in if it has a token.
pub struct Server {
    client: Client,
    url: String,
    token: Option<String>,
}

impl Server {
    /// The server at `url` (see `parse_url`), not logged in.
    pub fn new(url: &str) -> Self {
        // Redirects aren't followed: a request that changes something would
        // turn into another one. `send` tells where they point to instead.
        let client = loom_client::http_client()
            .https_only(url.starts_with("https://"))
            .redirect(Policy::none())
            .build()
            .expect("the client's settings are valid");
        Self {
            client,
            url: url.to_owned(),
            token: None,
        }
    }

    /// Logged in with `token`.
    pub fn with_token(self, token: &str) -> Self {
        Self {
            token: Some(token.to_owned()),
            ..self
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Registers the spinner, which the server needs before anyone can
    /// authorize it.
    pub fn register(&self) -> Result<App, Error> {
        self.send(self.client.post(self.at("/api/v1/apps")).form(&[
            ("client_name", "Loom"),
            ("redirect_uris", SHOW_CODE),
            ("scopes", SCOPE),
        ]))
    }

    /// The page where the user authorizes the spinner and gets a code.
    pub fn authorize_url(&self, app: &App) -> String {
        Url::parse_with_params(
            &self.at("/oauth/authorize"),
            [
                ("response_type", "code"),
                ("client_id", &app.client_id),
                ("redirect_uri", SHOW_CODE),
                ("scope", SCOPE),
            ],
        )
        .expect("the server's address was checked by `parse_url`")
        .into()
    }

    /// Exchanges the code for a token.
    pub fn token(&self, app: &App, code: &str) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
        }
        self.send::<Token>(self.client.post(self.at("/oauth/token")).form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &app.client_id),
            ("client_secret", &app.client_secret),
            ("redirect_uri", SHOW_CODE),
            ("scope", SCOPE),
        ]))
        .map(|token| token.access_token)
    }

    /// The account logged in.
    pub fn account(&self) -> Result<Account, Error> {
        self.send(
            self.client
                .get(self.at("/api/v1/accounts/verify_credentials")),
        )
    }

    /// The post with this id.
    pub fn post(&self, id: &str) -> Result<Post, Error> {
        self.send(self.client.get(self.at(&format!("/api/v1/statuses/{id}"))))
    }

    /// The id of the account's newest post, whatever its kind, if it has
    /// any.
    pub fn newest_post(&self, account: &Account) -> Result<Option<String>, Error> {
        let path = format!("/api/v1/accounts/{}/statuses?limit=1", account.id);
        let posts: Vec<Post> = self.send(self.client.get(self.at(&path)))?;
        Ok(posts.into_iter().next().map(|post| post.id))
    }

    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    /// Sends a request, logged in if there's a token, and reads the answer's
    /// JSON.
    fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Error> {
        let request = match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let response = request
            // Pixelfed answers some errors with a page, or a redirect to
            // one, unless JSON is asked for.
            .header("accept", "application/json")
            .send()
            .map_err(|error| self.unreachable(&error))?;

        let status = response.status();
        if status.is_success() {
            return response.json().map_err(|error| self.unreachable(&error));
        }
        // Before logging in, a `401` is about the code or the app.
        if status == StatusCode::UNAUTHORIZED && self.token.is_some() {
            return Err(Error::Unauthorized);
        }
        let message = match response.headers().get("location") {
            Some(location) if status.is_redirection() => {
                format!(
                    "it moved to {}",
                    String::from_utf8_lossy(location.as_bytes())
                )
            }
            _ => error_message(&response.text().unwrap_or_default()),
        };
        Err(Error::Refused { status, message })
    }

    /// `reqwest`'s message only says that the request failed; what happened
    /// (a name not found, a bad certificate) is in the errors behind it.
    fn unreachable(&self, error: &reqwest::Error) -> Error {
        let mut reason = error.source();
        while let Some(next) = reason.and_then(|error| error.source()) {
            reason = Some(next);
        }
        Error::Unreachable {
            url: self.url.clone(),
            reason: reason.map_or_else(|| error.to_string(), |reason| reason.to_string()),
        }
    }
}

/// What an error answer says: OAuth's description, or the API's or Laravel's
/// (Pixelfed's framework) message, without the period at its end, since it
/// goes inside another one.
fn error_message(body: &str) -> String {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct ApiError {
        error_description: Option<String>,
        error: Option<String>,
        message: Option<String>,
    }
    let error: ApiError = serde_json::from_str(body).unwrap_or_default();
    error
        .error_description
        .or(error.error)
        .or(error.message)
        .map(|message| message.trim_end_matches('.').to_owned())
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| "no message".to_owned())
}

/// The base address of the server the user typed: `mastodon.social`, a full
/// address, or an account (`@me@mastodon.social`). It's always `https://`,
/// except for a server on this same computer (for testing), where
/// `http://` works too.
pub fn parse_url(answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    let (scheme, rest) = answer.split_once("://").unwrap_or(("https", answer));
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let url = Url::parse(&format!("{scheme}://{host}"))
        .map_err(|_| format!("{answer:?} isn't a server's address"))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err("only https:// servers work".to_owned()),
        _ => return Err(format!("{answer:?} isn't a server's address")),
    }
    Ok(url.origin().ascii_serialization())
}

/// The code in what the user pasted: the code itself (Mastodon shows it as
/// text), or the JSON with it that Pixelfed answers.
pub fn parse_code(answer: &str) -> String {
    #[derive(Deserialize)]
    struct Shown {
        code: String,
    }
    match serde_json::from_str::<Shown>(answer) {
        Ok(shown) => shown.code,
        Err(_) => answer.trim().to_owned(),
    }
}

/// The id of the post at `address`, on the server at `url`. Both Mastodon
/// (`/@me/123`) and Pixelfed (`/p/me/123`) have it last.
pub fn post_id(url: &str, address: &str) -> Result<String, String> {
    let parsed = Url::parse(address.trim()).map_err(|_| format!("{address:?} isn't an address"))?;
    if parsed.origin().ascii_serialization() != url {
        return Err(format!("that address isn't on {url}"));
    }
    parsed
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        // Only digits on these two; other servers may have letters too.
        .filter(|id| id.chars().any(|c| c.is_ascii_digit()))
        .filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_owned)
        .ok_or_else(|| "that isn't a post's address".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_server_addresses() {
        for (answer, url) in [
            ("mastodon.social", "https://mastodon.social"),
            (" https://Mastodon.Social/ ", "https://mastodon.social"),
            ("https://mastodon.social/@me/123", "https://mastodon.social"),
            ("@me@mastodon.social", "https://mastodon.social"),
            ("example.com:8443", "https://example.com:8443"),
            ("http://127.0.0.1:9000", "http://127.0.0.1:9000"),
        ] {
            assert_eq!(parse_url(answer).as_deref(), Ok(url), "{answer}");
        }
        for answer in ["", "http://mastodon.social", "ftp://a.b", "a b", "https://"] {
            assert!(parse_url(answer).is_err(), "{answer}");
        }
    }

    #[test]
    fn reads_codes() {
        assert_eq!(parse_code(" abc-1_2 "), "abc-1_2");
        assert_eq!(parse_code(r#"{"code":"def502","state":null}"#), "def502");
    }

    #[test]
    fn reads_post_addresses() {
        let url = "https://a.example";
        for address in [
            "https://a.example/@me/123",
            "https://a.example/p/me/123",
            "https://a.example/@me/123/?x=1#y",
        ] {
            assert_eq!(post_id(url, address).as_deref(), Ok("123"), "{address}");
        }
        for address in [
            "https://b.example/@me/123",
            "http://a.example/@me/123",
            "https://a.example/@me",
            "https://a.example/",
            "https://a.example/@me/1%2F2",
            "123",
        ] {
            assert!(post_id(url, address).is_err(), "{address}");
        }
    }

    #[test]
    fn reads_error_messages() {
        for (body, message) in [
            (
                r#"{"error":"invalid_grant","error_description":"Expired"}"#,
                "Expired",
            ),
            (r#"{"error":"Record not found"}"#, "Record not found"),
            (r#"{"message":"Unauthenticated."}"#, "Unauthenticated"),
            ("<html>", "no message"),
            ("", "no message"),
        ] {
            assert_eq!(error_message(body), message);
        }
    }

    #[test]
    fn escapes_the_authorize_url() {
        let app = App {
            client_id: "a&b".to_owned(),
            client_secret: String::new(),
        };
        assert_eq!(
            Server::new("https://a.example").authorize_url(&app),
            "https://a.example/oauth/authorize?response_type=code&client_id=a%26b\
             &redirect_uri=urn%3Aietf%3Awg%3Aoauth%3A2.0%3Aoob&scope=read"
        );
    }
}
