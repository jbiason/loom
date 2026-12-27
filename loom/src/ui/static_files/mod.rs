//! Static files, served under `/static`. The files live in `vendor/` and are
//! compiled into the binary.
//!
//! `static` is a Rust keyword, so the module has another name and `segment!`
//! sets its URL segment.
//!
//! The files change with each version, under the same URLs, so the browser is
//! told to check with the server before using its copy (`no_cache`).

use topcoat::{
    Result,
    context::Cx,
    router::{
        Body, HeaderMap, HeaderName, HeaderValue, Next, StatusCode,
        content::{Css, Js},
        layer,
        request::headers,
        response::{IntoResponse, Response, response_headers},
        route, segment,
    },
};

segment!(rename: "static");

/// htmx 2.0.11, from the GitHub release (Zero-Clause BSD).
const HTMX: &str = include_str!("vendor/htmx.min.js");

/// htmx's SSE extension 2.2.4 (`htmx-ext-sse`), from npm (Zero-Clause BSD).
const SSE: &str = include_str!("vendor/sse.min.js");

/// Pico CSS 2.1.1, the classless version, from npm (`@picocss/pico`, MIT; the
/// license is in `vendor/pico-LICENSE.md`).
const PICO: &str = include_str!("vendor/pico.classless.min.css");

/// Leaflet 1.9.4, for maps, from npm (`leaflet`, BSD-2-Clause; the license
/// is in `vendor/leaflet-LICENSE`). Its CSS refers to a few images (marker
/// icons, the layers control) that aren't served: Loom doesn't use them.
const LEAFLET_JS: &str = include_str!("vendor/leaflet.js");
const LEAFLET_CSS: &str = include_str!("vendor/leaflet.css");

/// Loom's own script for maps, on top of Leaflet.
const MAP: &str = include_str!("vendor/map.js");

/// Loom's own script for the timeline.
const LOOM_JS: &str = include_str!("vendor/loom.js");

/// Loom's own styles, on top of Pico.
const LOOM: &str = include_str!("vendor/loom.css");

/// Loom's icon, for the browser's tab and the top bar.
const ICON: &str = include_str!("vendor/icon.svg");

/// The `ETag` of all the files: Loom's version, since they only change with
/// it.
///
/// Debug builds have none, since their files change while the version
/// doesn't.
const ETAG: Option<&str> = if cfg!(debug_assertions) {
    None
} else {
    Some(concat!("\"", env!("CARGO_PKG_VERSION"), "\""))
};

/// Adds `Cache-Control: no-cache` to the files: the browser may keep them,
/// but asks the server each time before using them, so a new version's CSS
/// shows on a normal reload.
///
/// With an `ETag` (see `ETAG`), a browser that has this version's files gets
/// a `304`, without the file. Without one, the files are downloaded on every
/// page load.
#[layer]
async fn no_cache(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    response_headers(cx).append(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("no-cache"),
    );
    if let Some(etag) = ETAG {
        response_headers(cx).append(
            HeaderName::from_static("etag"),
            HeaderValue::from_static(etag),
        );
        if has_copy(headers(cx), etag) {
            return StatusCode::NOT_MODIFIED.into_response(cx);
        }
    }
    next.run(cx, body).await
}

/// Whether the browser that sent these headers already has the file with this
/// `ETag`, by the ones it lists in `If-None-Match`.
///
/// A `W/` before a tag is ignored: a reverse proxy that compresses the files
/// adds it, and the browser sends it back.
fn has_copy(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all("if-none-match")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag.strip_prefix("W/").unwrap_or(tag) == etag)
}

/// Serves htmx (see `HTMX`).
#[route(GET "./htmx.js")]
pub(super) async fn htmx(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(HTMX))
}

/// Serves htmx's SSE extension (see `SSE`).
#[route(GET "./sse.js")]
pub(super) async fn sse(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(SSE))
}

/// Serves Pico CSS (see `PICO`).
#[route(GET "./pico.css")]
pub(super) async fn pico(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(PICO))
}

/// Serves Leaflet's script (see `LEAFLET_JS`).
#[route(GET "./leaflet.js")]
pub(super) async fn leaflet_js(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(LEAFLET_JS))
}

/// Serves Leaflet's styles (see `LEAFLET_JS`).
#[route(GET "./leaflet.css")]
pub(super) async fn leaflet_css(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(LEAFLET_CSS))
}

/// Serves the script for maps (see `MAP`).
#[route(GET "./map.js")]
pub(super) async fn map(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(MAP))
}

/// Serves the script for the timeline (see `LOOM_JS`).
#[route(GET "./loom.js")]
pub(super) async fn loom_js(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(LOOM_JS))
}

/// Serves Loom's own styles (see `LOOM`).
#[route(GET "./loom.css")]
pub(super) async fn loom(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(LOOM))
}

/// Serves Loom's icon (see `ICON`).
#[route(GET "./icon.svg")]
pub(super) async fn icon(cx: &Cx) -> Result<Response> {
    let content_type = (
        HeaderName::from_static("content-type"),
        HeaderValue::from_static("image/svg+xml"),
    );
    ([content_type], ICON).into_response(cx)
}

#[cfg(test)]
mod tests {
    use topcoat::router::{HeaderMap, HeaderValue};

    use super::has_copy;

    #[test]
    fn compares_etags() {
        for (sent, expected) in [
            ("\"1.2.3\"", true),
            ("W/\"1.2.3\"", true),
            ("\"1.2.2\", \"1.2.3\"", true),
            ("\"1.2.2\"", false),
            ("\"1.2.30\"", false),
            ("1.2.3", false),
            ("", false),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("if-none-match", HeaderValue::from_static(sent));
            assert_eq!(has_copy(&headers, "\"1.2.3\""), expected, "{sent}");
        }
        assert!(!has_copy(&HeaderMap::new(), "\"1.2.3\""));
    }
}
