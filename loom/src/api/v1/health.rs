//! Checking that Loom answers. This module maps to `/v1/health`.

use serde::Serialize;
use topcoat::{
    Result,
    context::Cx,
    router::{content::Json, route},
};

/// What `health` answers.
#[derive(Serialize)]
pub(super) struct Health {
    /// Loom's version.
    version: &'static str,
}

/// Answers with Loom's version. Like every API route, it needs the
/// credentials, so a spool calls it first to check both the address and
/// them, before sending anything.
#[route(GET)]
pub(super) async fn health(cx: &Cx) -> Result<Json<Health>> {
    Ok(Json(Health {
        version: env!("CARGO_PKG_VERSION"),
    }))
}
