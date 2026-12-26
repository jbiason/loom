//! The entries one spool or spinner sent. This module maps to
//! `/v1/entries/{source}`, where `source` is its name (such as "dayone").

mod external_id;

use topcoat::{
    Result,
    context::{Cx, context},
    router::{Body, Next, StatusCode, layer, module_param, response::Response},
};
use tracing::warn;

use crate::api::{Caller, error_response};

module_param!(pub source: String else bad_request);

/// Keeps each spinner to its own entries: any other `source` is a `403`.
/// The account may use them all.
#[layer]
async fn require_own_source(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    let source = source(cx)?;
    let caller = context::<Caller>(cx);
    if caller.may_use(source) {
        return next.run(cx, body).await;
    }
    warn!(%caller, source, "API request for another source's entries");
    error_response(
        cx,
        StatusCode::FORBIDDEN,
        "this token is for another source's entries",
    )
}
