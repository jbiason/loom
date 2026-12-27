//! The timeline's older parts. This module maps to `/older`.

use chrono::{DateTime, Utc};
use topcoat::{
    Result,
    context::Cx,
    router::{
        content::Html,
        error::bad_request,
        query_params,
        response::{IntoResponse, Response},
        route,
    },
    view::view,
};

use super::{
    components::{load_part, timeline_part},
    render,
};

#[query_params(error = bad_request)]
struct OlderQuery {
    /// Where the part ends: the start of the oldest month shown, in RFC 3339.
    before: String,

    /// The only thread shown, if the page shows only one.
    thread: Option<i32>,
}

/// The next part of the timeline before `before` (see `load_part`), for the
/// button at the end of the timeline, which it replaces: its months, and
/// another such button if there are older entries.
#[route(GET)]
pub(super) async fn older_part(cx: &Cx) -> Result<Response> {
    let query = query_params::<OlderQuery>(cx)?;
    let Ok(before) = DateTime::parse_from_rfc3339(&query.before) else {
        return Err(bad_request("invalid `before` date").into());
    };
    let thread = query.thread;
    tracing::debug!(before = %query.before, ?thread, "Loading an older part of the timeline");
    let (entries, older) = load_part(cx, thread, Some(before.with_timezone(&Utc))).await?;
    Html(
        render(
            cx,
            view! { timeline_part(entries: &entries, thread: thread, older: older) },
        )
        .await?,
    )
    .into_response(cx)
}
