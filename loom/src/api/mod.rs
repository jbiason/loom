//! The API, for spools and spinners: JSON, on its own listener (`--api-addr`),
//! away from the web interface. This module maps to `/` of that listener;
//! `v1` holds the first version of the API.
//!
//! Spools log in with the account, with HTTP Basic auth (the same username
//! and password as the web interface). Each spinner has a token of its own,
//! sent as `Authorization: Bearer`, and may only touch its own entries (see
//! `v1::entries::source`).

mod v1;

use std::{
    fmt,
    sync::{Mutex, PoisonError},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use chrono_tz::Tz;
use sea_orm::DatabaseConnection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        Body, HeaderMap, HeaderName, HeaderValue, LayerFn, LayerFuture, Next, Router, StatusCode,
        content::Json,
        error::BadRequestError,
        layer, module_router,
        request::headers,
        response::{IntoResponse, Response},
    },
};

use crate::{
    config::AccountConfig,
    db::{self, spinner},
    storage::Storage,
    updates::Updates,
    upload,
};

/// The API's routes, for the account `account`, on the same database,
/// storage, update channel, limit for uploads and timezone as the web
/// interface.
pub fn router(
    account: AccountConfig,
    db: DatabaseConnection,
    storage: Storage,
    updates: Updates,
    limit: upload::Limit,
    timezone: Tz,
) -> Router {
    module_router!()
        .with(Credentials {
            account,
            accepted: Mutex::new(None),
        })
        .with(db)
        .with(storage)
        .with(updates)
        .with(limit)
        .with(timezone)
        .layer(LayerFn::new(None::<&str>, turn_errors_into_json))
        .build()
}

/// Turns TopCoat's own error answers (such as a `413` for a body too large,
/// or a `400` for a bad query) into JSON, like the API's own errors.
///
/// It is registered by hand in `router`, since TopCoat allows only one
/// `#[layer]` per path and `require_credentials` is `/`'s. A layer
/// registered this way takes a plain function, so it returns its future
/// boxed.
fn turn_errors_into_json<'a>(cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
    Box::pin(async move {
        let error = match next.run(cx, body).await {
            Err(error) => error,
            result => return result,
        };
        // A bad request's description says what's wrong; the other errors
        // carry no message, so the status's name stands in.
        let description = error
            .downcast_ref::<BadRequestError>()
            .map(|error| error.description().to_owned());
        let response = error.into_response(cx)?;
        let status = response.status();
        if !(status.is_client_error() || status.is_server_error()) {
            return Ok(response);
        }
        let message = description.unwrap_or_else(|| match status {
            // Only uploads come close to a body limit.
            StatusCode::PAYLOAD_TOO_LARGE => format!(
                "the file is too big (the limit is {})",
                context::<upload::Limit>(cx)
            ),
            _ => status
                .canonical_reason()
                .unwrap_or("something went wrong")
                .to_ascii_lowercase(),
        });
        error_response(cx, status, &message)
    })
}

/// The account, and the hash of the last credentials that matched it.
///
/// Checking a password with Argon2 is slow on purpose, and a spool sends
/// thousands of requests with the same credentials, so once they match, the
/// next requests only compare their SHA-256. Loom restarts when the account
/// changes, which forgets them.
struct Credentials {
    account: AccountConfig,
    accepted: Mutex<Option<[u8; 32]>>,
}

impl Credentials {
    /// Whether the `Authorization` header's value `authorization` holds the
    /// account's username and password, as HTTP Basic auth.
    fn check(&self, authorization: &[u8]) -> Result<bool, crate::config::Error> {
        let hash: [u8; 32] = Sha256::digest(authorization).into();
        if *self.lock() == Some(hash) {
            return Ok(true);
        }

        let Some((username, password)) = basic_credentials(authorization) else {
            return Ok(false);
        };
        // The password is checked even when the username is wrong, so a
        // wrong username doesn't answer faster and give it away (like the
        // login page).
        let matches = self.account.verify(&password)? && username == self.account.username;
        if matches {
            *self.lock() = Some(hash);
        }
        Ok(matches)
    }

    /// The hash of the last `Authorization` value accepted, if any, locked.
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<[u8; 32]>> {
        // Only ever replaced whole, so a panic can't leave it half-changed.
        self.accepted.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Who a request comes from; `require_credentials` puts it in the context.
#[derive(Clone)]
pub(crate) enum Caller {
    /// The account, as spools log in.
    Account,
    Spinner(spinner::Model),
}

impl Caller {
    /// Whether it may create, replace and delete the entries of `source`:
    /// the account any, a spinner only its own.
    fn may_use(&self, source: &str) -> bool {
        match self {
            Self::Account => true,
            Self::Spinner(spinner) => spinner.source == source,
        }
    }
}

/// For the logs, so without the token's hash.
impl fmt::Display for Caller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account => write!(f, "the account"),
            Self::Spinner(spinner) => write!(f, "spinner {:?}", spinner.source),
        }
    }
}

/// Who the `Authorization` header's value `authorization` belongs to, if
/// anyone: a spinner, by its token, or the account. Tokens are looked up on
/// every request, so a revoked one stops working right away.
async fn caller(cx: &Cx, authorization: &[u8]) -> Result<Option<Caller>, CallerError> {
    if let Some(token) = bearer_token(authorization) {
        let db = context::<DatabaseConnection>(cx);
        let spinner = spinner::find_by_token(db, token).await?;
        // Only for the settings page, so not worth failing the request.
        if let Some(spinner) = &spinner
            && let Err(error) = spinner::seen(db, spinner).await
        {
            tracing::warn!(?error, "Failed to record when a spinner was last seen");
        }
        return Ok(spinner.map(Caller::Spinner));
    }
    let account = context::<Credentials>(cx).check(authorization)?;
    Ok(account.then_some(Caller::Account))
}

/// Why `caller` couldn't tell.
#[derive(Debug, thiserror::Error)]
enum CallerError {
    #[error("failed to check the password")]
    Password(#[from] crate::config::Error),
    #[error("failed to check the token")]
    Token(#[from] db::Error),
}

/// Lets through only requests with the account's credentials or a spinner's
/// token, with their `Caller` in the context; the others get a `401` asking
/// for them.
#[layer]
async fn require_credentials(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    let authorization = headers(cx)
        .get("authorization")
        .map(HeaderValue::as_bytes)
        .unwrap_or_default();
    match caller(cx, authorization).await {
        Ok(Some(caller)) => next.run(&cx.with(caller), body).await,
        Ok(None) => {
            tracing::warn!("API request with missing or wrong credentials");
            let mut response =
                error_response(cx, StatusCode::UNAUTHORIZED, "missing or wrong credentials")?;
            for scheme in [
                "Basic realm=\"Loom API\", charset=\"UTF-8\"",
                "Bearer realm=\"Loom API\"",
            ] {
                response.headers_mut().append(
                    HeaderName::from_static("www-authenticate"),
                    HeaderValue::from_static(scheme),
                );
            }
            Ok(response)
        }
        Err(error) => {
            tracing::error!(?error, "Failed to check an API request's credentials");
            error_response(cx, StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
        }
    }
}

/// An error answer: `{ "error": message }`, with `status`.
pub(crate) fn error_response(cx: &Cx, status: StatusCode, message: &str) -> Result<Response> {
    error_body(cx, status, message, None)
}

/// A `422` for the request field `field`, which makes no sense:
/// `{ "error": message, "field": field }`.
pub(crate) fn invalid(cx: &Cx, field: &str, message: &str) -> Result<Response> {
    error_body(cx, StatusCode::UNPROCESSABLE_ENTITY, message, Some(field))
}

/// An error answer with `status`: `{ "error": message }`, with the `field` it's
/// about if there's one.
fn error_body(cx: &Cx, status: StatusCode, message: &str, field: Option<&str>) -> Result<Response> {
    #[derive(Serialize)]
    struct ApiError<'a> {
        error: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        field: Option<&'a str>,
    }
    (
        status,
        HeaderMap::new(),
        Json(ApiError {
            error: message,
            field,
        }),
    )
        .into_response(cx)
}

/// The token in a Bearer auth header value (`Bearer token`), if it is one.
fn bearer_token(authorization: &[u8]) -> Option<&str> {
    let authorization = std::str::from_utf8(authorization).ok()?;
    let (scheme, token) = authorization.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}

/// The username and password in a Basic auth header value
/// (`Basic base64(username:password)`), if it is one. The password may
/// contain colons; the username can't.
fn basic_credentials(authorization: &[u8]) -> Option<(String, String)> {
    let authorization = std::str::from_utf8(authorization).ok()?;
    let (scheme, encoded) = authorization.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let (username, password) = decoded.split_once(':')?;
    Some((username.to_owned(), password.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bearer_tokens() {
        assert_eq!(bearer_token(b"Bearer loom_sp_1"), Some("loom_sp_1"));
        assert_eq!(bearer_token(b"bearer  loom_sp_1 "), Some("loom_sp_1"));
        for value in [&b"Basic bWU6aHVudGVyMg=="[..], b"Bearer", b"Bearer ", b""] {
            assert_eq!(bearer_token(value), None);
        }
    }

    #[test]
    fn spinners_use_only_their_source() {
        let spinner = Caller::Spinner(spinner::Model {
            id: 1,
            name: "Mastodon".to_owned(),
            source: "mastodon".to_owned(),
            token_hash: None,
            last_seen: None,
        });
        assert!(spinner.may_use("mastodon"));
        for source in ["pixelfed", "dayone", "Mastodon", "mastodon2", ""] {
            assert!(!spinner.may_use(source), "{source}");
        }
        assert!(Caller::Account.may_use("dayone"));
        assert!(Caller::Account.may_use("mastodon"));
    }

    #[test]
    fn reads_basic_credentials() {
        assert_eq!(
            basic_credentials(b"Basic bWU6aHVudGVyMg=="),
            Some(("me".to_owned(), "hunter2".to_owned()))
        );
        // "me:a:b": the password keeps its colon.
        assert_eq!(
            basic_credentials(b"basic bWU6YTpi"),
            Some(("me".to_owned(), "a:b".to_owned()))
        );
        // Another scheme, no colon, not Base64, no value: all wrong
        // credentials (a `401`).
        for value in [
            &b"Bearer bWU6aHVudGVyMg=="[..],
            b"Basic bWU=",
            b"Basic !!!",
            b"Basic bWU6aHVudGVyMg",
            b"Basic",
            b"",
        ] {
            assert_eq!(basic_credentials(value), None);
        }
    }
}
