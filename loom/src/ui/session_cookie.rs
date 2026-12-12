//! Carries the session token in a cookie.
//!
//! It sets the same cookie as TopCoat's own `CookieTokenStore`
//! (`__Host-session`, `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`), without
//! TopCoat's `cookie` feature and the crates it brings for signed and
//! encrypted cookies, which the session doesn't use.
//!
//! To switch to TopCoat's store: enable its `cookie` feature, add a
//! `CookieLayer` to the router, remove the `SessionTokenStore` from the
//! router, and delete this module.

use std::time::Duration;

use topcoat::{
    Result,
    context::Cx,
    router::{HeaderValue, header, request::headers, response::response_headers},
    session::{Token, TokenStore, TokenStoreFuture},
};

/// The cookie's name. The `__Host-` prefix makes browsers accept it only with
/// `Secure`, `Path=/` and no `Domain`, so it can't be set for other hosts.
const NAME: &str = "__Host-session";

pub struct CookieTokenStore;

impl TokenStore for CookieTokenStore {
    fn read<'a>(&'a self, cx: &'a Cx) -> TokenStoreFuture<'a, Option<Token>> {
        Box::pin(async move { Ok(find(cx).and_then(|value| Token::decode(value).ok())) })
    }

    fn write<'a>(
        &'a self,
        cx: &'a Cx,
        token: Token,
        max_age: Duration,
    ) -> TokenStoreFuture<'a, ()> {
        Box::pin(async move { set(cx, &token.encode(), max_age.as_secs()) })
    }

    fn delete<'a>(&'a self, cx: &'a Cx) -> TokenStoreFuture<'a, ()> {
        // An empty cookie that expires right away makes the browser drop it.
        Box::pin(async move { set(cx, "", 0) })
    }
}

/// The cookie's value in the request, if it has one.
fn find(cx: &Cx) -> Option<&str> {
    headers(cx)
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(NAME)?.strip_prefix('='))
}

/// Sends the cookie with the response.
fn set(cx: &Cx, value: &str, max_age: u64) -> Result<()> {
    let cookie =
        format!("{NAME}={value}; Max-Age={max_age}; Path=/; Secure; HttpOnly; SameSite=Lax");
    response_headers(cx).append(header::SET_COOKIE, HeaderValue::from_str(&cookie)?);
    Ok(())
}
