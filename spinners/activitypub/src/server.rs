//! The Mastodon client API, which Pixelfed has too: logging in with OAuth,
//! and reading the account and its posts. The differences between the two
//! stay in here.

use std::{error::Error as _, thread, time::Duration};

use loom_client::reqwest::{
    self, StatusCode, Url,
    blocking::{Client, RequestBuilder, Response},
    header::HeaderMap,
    redirect::Policy,
};
use serde::{Deserialize, de::DeserializeOwned};

use crate::post::Post;

/// Tells the server to show the code instead of sending it to an address.
const SHOW_CODE: &str = "urn:ietf:wg:oauth:2.0:oob";

/// The permission asked for: only reading. Always given, since Pixelfed's
/// default includes writing.
const SCOPE: &str = "read";

/// How many posts to ask for at a time: the most Mastodon gives.
const PAGE: &str = "40";

/// How long to wait when the server asks to slow down without saying for how
/// long, and the longest wait taken from it. Mastodon counts the requests
/// of the last 5 minutes.
const WAIT: u64 = 60;
const MAX_WAIT: u64 = 300;

/// How many times in a row to wait for a server that asks to slow down.
const MAX_WAITS: u32 = 10;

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

    /// The server's address.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The server's name, as in the handles of its accounts.
    pub fn host(&self) -> &str {
        self.url
            .split_once("://")
            .map_or(self.url.as_str(), |(_, host)| host)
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

    /// The account's newest posts, a page of them, from the newest. The
    /// boosts are left out to make room for others (Pixelfed never lists
    /// them).
    pub fn recent_posts(&self, account: &Account) -> Result<Vec<Post>, Error> {
        let path = format!(
            "/api/v1/accounts/{}/statuses?limit={PAGE}&exclude_reblogs=true",
            account.id
        );
        self.send(self.client.get(self.at(&path)))
    }

    /// The account's posts newer than the one with the id `after`, or all of
    /// them if none, from the oldest.
    ///
    /// They're asked for from the newest back, a page at a time. Asking for
    /// the ones right after `after` (`min_id`) would be simpler, but only
    /// Mastodon answers that with the oldest; Pixelfed gives the newest, and
    /// the ones between would be missed.
    pub fn new_posts(&self, account: &Account, after: Option<&str>) -> Result<Vec<Post>, Error> {
        let path = format!("/api/v1/accounts/{}/statuses", account.id);
        let mut posts: Vec<Post> = Vec::new();
        let mut before: Option<String> = None;
        loop {
            let mut query = vec![("limit", PAGE)];
            query.extend(after.map(|id| ("since_id", id)));
            query.extend(before.as_deref().map(|id| ("max_id", id)));
            let url = Url::parse_with_params(&self.at(&path), query)
                .expect("the server's address was checked by `parse_url`");

            let response = self.answer(self.client.get(url))?;
            let linked = next_page(response.headers());
            let page: Vec<Post> = response.json().map_err(|error| self.unreachable(&error))?;
            tracing::debug!(posts = page.len(), before, "Got a page of posts");
            // An empty page is the end, unless it links to another one:
            // Pixelfed leaves out posts it can't show after counting them.
            let next = page.last().map(|post| post.id.clone()).or(linked);
            // The same page again: the server doesn't know `max_id`.
            if next == before {
                break;
            }
            posts.extend(page);
            if next.is_none() {
                break;
            }
            before = next;
        }
        posts.reverse();
        Ok(posts)
    }

    /// The address of `path` on the server.
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    /// Sends a request (see `answer`), and reads the answer's JSON.
    fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Error> {
        self.answer(request)?
            .json()
            .map_err(|error| self.unreachable(&error))
    }

    /// Sends a request, logged in if there's a token, and turns the error
    /// answers into errors.
    fn answer(&self, request: RequestBuilder) -> Result<Response, Error> {
        let request = match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        // Pixelfed answers some errors with a page, or a redirect to one,
        // unless JSON is asked for.
        let request = request.header("accept", "application/json");

        let response = send_waiting(request).map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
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

    /// The error for a request that got no answer that can be read.
    fn unreachable(&self, error: &reqwest::Error) -> Error {
        Error::Unreachable {
            url: self.url.clone(),
            reason: reason(error),
        }
    }
}

/// Sends a request, waiting and sending it again if the server asks to slow
/// down.
pub fn send_waiting(request: RequestBuilder) -> reqwest::Result<Response> {
    let mut waits = 0;
    loop {
        let request = request.try_clone().expect("the body isn't a stream");
        let response = request.send()?;
        if response.status() != StatusCode::TOO_MANY_REQUESTS || waits == MAX_WAITS {
            return Ok(response);
        }
        waits += 1;
        let seconds = wait_time(response.headers());
        tracing::warn!(seconds, "The server asks to slow down; waiting");
        thread::sleep(Duration::from_secs(seconds));
    }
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

/// How long the server asks to wait, in seconds.
fn wait_time(headers: &HeaderMap) -> u64 {
    headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .map_or(WAIT, |seconds| seconds.clamp(1, MAX_WAIT))
}

/// The `max_id` of the next page, if the answer links to one
/// (`Link: <https://...?max_id=123>; rel="next"`).
fn next_page(headers: &HeaderMap) -> Option<String> {
    let links = headers.get("link")?.to_str().ok()?;
    let next = links
        .split(',')
        .find(|link| link.contains("rel=\"next\""))?;
    let (_, url) = next.split_once('<')?;
    let (url, _) = url.split_once('>')?;
    let url = Url::parse(url).ok()?;
    url.query_pairs()
        .find(|(name, _)| name == "max_id")
        .map(|(_, id)| id.into_owned())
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
    fn reads_headers() {
        let headers = |name, value: &str| HeaderMap::from_iter([(name, value.parse().unwrap())]);
        let link = |value| next_page(&headers(reqwest::header::LINK, value));
        assert_eq!(
            link(
                r#"<https://a.example/x?limit=40&max_id=12>; rel="next", <https://a.example/x?min_id=50>; rel="prev""#
            )
            .as_deref(),
            Some("12")
        );
        assert_eq!(link(r#"<https://a.example/x?min_id=50>; rel="prev""#), None);
        assert_eq!(next_page(&HeaderMap::new()), None);

        let wait = |value| wait_time(&headers(reqwest::header::RETRY_AFTER, value));
        assert_eq!((wait("7"), wait("0"), wait("99999")), (7, 1, MAX_WAIT));
        assert_eq!(wait("Sat, 26 Dec 2026 10:00:00 GMT"), WAIT);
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
