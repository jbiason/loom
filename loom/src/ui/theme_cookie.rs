//! Carries the theme chosen in this browser in a cookie, which wins over the
//! configuration's.
//!
//! Written by hand for the same reason as `session_cookie`. The two share no
//! code, so that module can still be deleted as it says.

use serde::{
    Deserialize,
    de::value::{Error, StrDeserializer},
};
use topcoat::{
    Result,
    context::Cx,
    router::{HeaderValue, header, request::headers, response::response_headers},
};

use crate::config::Theme;

/// The cookie's name. It says "loom" because browsers share cookies between
/// all the ports of a host, so other programs on the same computer could
/// have a "theme" too. For the `__Host-` prefix, see `session_cookie`.
const NAME: &str = "__Host-loom-theme";

/// How long the browser keeps the cookie, in seconds: 400 days, the longest
/// browsers allow.
const MAX_AGE: u32 = 400 * 24 * 60 * 60;

/// The theme chosen in this browser, or `None` if there's none, or it isn't
/// one Loom knows.
pub fn read(cx: &Cx) -> Option<Theme> {
    let value = headers(cx)
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(NAME)?.strip_prefix('='))?;
    // The same names as in the configuration file.
    Theme::deserialize(StrDeserializer::<Error>::new(value)).ok()
}

/// Saves `theme` as the one chosen in this browser, with the response.
pub fn write(cx: &Cx, theme: Theme) -> Result<()> {
    let cookie = format!(
        "{NAME}={}; Max-Age={MAX_AGE}; Path=/; Secure; HttpOnly; SameSite=Lax",
        theme.name()
    );
    response_headers(cx).append(header::SET_COOKIE, HeaderValue::from_str(&cookie)?);
    Ok(())
}
