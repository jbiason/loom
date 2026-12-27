//! Static files, served under `/static`. The files live in `vendor/` and are
//! compiled into the binary.
//!
//! `static` is a Rust keyword, so the module has another name and `segment!`
//! sets its URL segment.
//!
//! The files change with each build, under the same URLs, so the browser is
//! told to check with the server before using its copy (`no_cache`).

use topcoat::{
    Result,
    context::Cx,
    router::{
        Body, HeaderName, HeaderValue, Next,
        content::{Css, Js},
        layer,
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

/// Adds `Cache-Control: no-cache` to the files: the browser may keep them,
/// but asks the server each time before using them, so a new build's CSS
/// shows on a normal reload.
///
/// Without an `ETag`, the server can't answer "unchanged" (304), so the files
/// are downloaded on every page load.
///
/// TODO before the first release: in release builds, send the package
/// version (`CARGO_PKG_VERSION`) as the `ETag`, and answer 304 when the
/// request's `If-None-Match` matches it. Debug builds stay as they are, since
/// the version doesn't change while the files do.
#[layer]
async fn no_cache(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    response_headers(cx).append(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("no-cache"),
    );
    next.run(cx, body).await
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
