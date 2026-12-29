//! The older parts of the timeline, or of a search. This module maps to `/older`.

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
    render, search,
};

#[query_params(error = bad_request)]
struct OlderQuery {
    /// Where the part ends: the start of the oldest month shown, in RFC 3339.
    before: String,

    /// The only thread shown, if the page shows only one.
    thread: Option<i32>,

    /// The words searched for, on the search page.
    q: Option<String>,
}

/// The next part before `before` of the timeline (see `load_part`), or of a
/// search if there are words to look for (see `search::load`), for the button
/// at the end of the page, which it replaces: its months, and another such
/// button if there are older entries.
#[route(GET)]
pub(super) async fn older_part(cx: &Cx) -> Result<Response> {
    let query = query_params::<OlderQuery>(cx)?;
    let Ok(before) = DateTime::parse_from_rfc3339(&query.before) else {
        return Err(bad_request("invalid `before` date").into());
    };
    let thread = query.thread;
    let text = query.q.as_deref().unwrap_or_default();
    // Not the words: they're as private as the journal.
    let searching = !text.is_empty();
    tracing::debug!(before = %query.before, ?thread, searching, "Loading an older part");
    let before = Some(before.with_timezone(&Utc));
    let (entries, older) = if searching {
        let results = search::load(cx, text, thread, before).await?;
        (results.entries, results.older)
    } else {
        load_part(cx, thread, before).await?
    };
    Html(
        render(
            cx,
            view! { timeline_part(entries: &entries, thread: thread, text: text, older: older) },
        )
        .await?,
    )
    .into_response(cx)
}
