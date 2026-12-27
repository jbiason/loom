//! Checking that Loom answers. This module maps to `/v1/health`.

use chrono_tz::Tz;
use serde::Serialize;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{content::Json, route},
};

use crate::api::Caller;

/// What `health` answers.
#[derive(Serialize)]
pub(super) struct Health {
    /// Loom's version.
    version: &'static str,

    /// The `source` the spinner logged in sends its entries as; missing for
    /// the account, which may use any.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,

    /// The timezone Loom shows dates in, as an IANA name, for a spinner that
    /// has to tell which day something belongs to.
    timezone: &'static str,
}

/// Answers with Loom's version and timezone. Like every API route, it needs the
/// credentials, so a spool or spinner calls it first to check both the
/// address and them, before sending anything. A spinner also learns its
/// `source` from it.
#[route(GET)]
pub(super) async fn health(cx: &Cx) -> Result<Json<Health>> {
    Ok(Json(Health {
        version: env!("CARGO_PKG_VERSION"),
        source: match context::<Caller>(cx) {
            Caller::Account => None,
            Caller::Spinner(spinner) => Some(spinner.source.clone()),
        },
        timezone: context::<Tz>(cx).name(),
    }))
}
