//! Static files, served under `/static`. The files live in `vendor/` and are
//! compiled into the binary.
//!
//! `static` is a Rust keyword, so the module has another name and `segment!`
//! sets its URL segment.

use topcoat::{
    Result,
    context::Cx,
    router::{content::Js, route, segment},
};

segment!(rename: "static");

/// htmx 2.0.11, from the GitHub release (Zero-Clause BSD).
const HTMX: &str = include_str!("vendor/htmx.min.js");
/// htmx's SSE extension 2.2.4 (`htmx-ext-sse`), from npm (Zero-Clause BSD).
const SSE: &str = include_str!("vendor/sse.min.js");

#[route(GET "./htmx.js")]
pub(super) async fn htmx(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(HTMX))
}

#[route(GET "./sse.js")]
pub(super) async fn sse(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(SSE))
}
