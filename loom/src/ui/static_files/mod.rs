//! Static files, served under `/static`. The files live in `vendor/` and are
//! compiled into the binary.
//!
//! `static` is a Rust keyword, so the module has another name and `segment!`
//! sets its URL segment.

use topcoat::{
    Result,
    context::Cx,
    router::{
        content::{Css, Js},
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
/// Loom's own styles, on top of Pico.
const LOOM: &str = include_str!("vendor/loom.css");

#[route(GET "./htmx.js")]
pub(super) async fn htmx(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(HTMX))
}

#[route(GET "./sse.js")]
pub(super) async fn sse(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(SSE))
}

#[route(GET "./pico.css")]
pub(super) async fn pico(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(PICO))
}

#[route(GET "./loom.css")]
pub(super) async fn loom(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(LOOM))
}
