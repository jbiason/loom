//! The API, for spools and spinners: JSON, on its own listener (`--api-addr`),
//! away from the web interface. This module maps to `/` of that listener;
//! `v1` holds the first version of the API.
//!
//! For now only the account logs in, with HTTP Basic auth (the same username
//! and password as the web interface), which is what spools use. Spinners
//! will get their own tokens.

mod v1;

use std::sync::{Mutex, PoisonError};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use sha2::{Digest, Sha256};
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        Body, HeaderMap, HeaderName, HeaderValue, Next, Router, StatusCode,
        content::Json,
        layer, module_router,
        request::headers,
        response::{IntoResponse, Response},
    },
};
use tracing::{error, warn};

use crate::config::AccountConfig;

/// The API's routes, for the account `account`.
pub fn router(account: AccountConfig) -> Router {
    module_router!()
        .with(Credentials {
            account,
            accepted: Mutex::new(None),
        })
        .build()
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

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<[u8; 32]>> {
        // Only ever replaced whole, so a panic can't leave it half-changed.
        self.accepted.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Lets through only requests with the account's credentials; the others
/// get a `401` asking for them.
#[layer]
async fn require_credentials(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    let authorization = headers(cx)
        .get("authorization")
        .map(HeaderValue::as_bytes)
        .unwrap_or_default();
    match context::<Credentials>(cx).check(authorization) {
        Ok(true) => next.run(cx, body).await,
        Ok(false) => {
            warn!("API request with missing or wrong credentials");
            let mut response = error_response(
                cx,
                StatusCode::UNAUTHORIZED,
                "missing or wrong username or password",
            )?;
            response.headers_mut().insert(
                HeaderName::from_static("www-authenticate"),
                HeaderValue::from_static("Basic realm=\"Loom API\", charset=\"UTF-8\""),
            );
            Ok(response)
        }
        Err(error) => {
            error!(%error, "Failed to check the password");
            error_response(
                cx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to check the password",
            )
        }
    }
}

/// An error answer: `{ "error": message }`, with `status`.
fn error_response(cx: &Cx, status: StatusCode, message: &str) -> Result<Response> {
    #[derive(Serialize)]
    struct ApiError<'a> {
        error: &'a str,
    }
    (status, HeaderMap::new(), Json(ApiError { error: message })).into_response(cx)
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
