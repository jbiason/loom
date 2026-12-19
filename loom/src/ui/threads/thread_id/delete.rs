//! Deleting a thread. This module maps to `/threads/{thread_id}/delete`.

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        HeaderName, HeaderValue, StatusCode,
        content::{Form, Html},
        error::{bad_request, internal_server_error, not_found},
        href,
        response::{IntoResponse, Response, response_headers},
        route,
    },
    view::view,
};

use super::{load, show_thread, thread_id};
use crate::{
    db,
    ui::{
        database,
        events::{Update, Updates},
        render,
    },
};

/// A form in place of the thread's row, asking what happens to its entries:
/// moved to another thread, or deleted with it (after a confirmation, since
/// that can't be undone). A thread without entries only asks to confirm.
/// "Cancel" puts the row back.
///
/// The last thread can't be deleted, since every entry needs one; that
/// answers with an error instead.
#[route(GET)]
pub(in crate::ui) async fn delete_form(cx: &Cx) -> Result<Response> {
    let thread = load(cx).await?;
    let (threads, entries) = match tokio::try_join!(
        db::thread::list(database(cx)),
        db::entry::count_in_thread(database(cx), thread.id),
    ) {
        Ok(loaded) => loaded,
        Err(error) => {
            tracing::error!(?error, "Failed to load the threads");
            return Err(internal_server_error(Error::msg("failed to load the threads")).into());
        }
    };
    if threads.len() <= 1 {
        return Err(bad_request(db::Error::LastThread.to_string()).into());
    }

    let others: Vec<_> = threads
        .iter()
        .filter(|other| other.id != thread.id)
        .collect();
    // Used by both forms, so resolved to a string once.
    let delete = href!(delete_thread, thread_id: thread.id).resolve(cx);
    let row = href!(show_thread, thread_id: thread.id);
    let count = match entries {
        1 => "1 knot".to_owned(),
        n => format!("{n} knots"),
    };
    let confirm = format!(
        "Delete \"{}\" and its {count}? This can't be undone.",
        thread.name
    );

    Html(
        render(
            cx,
            view! {
                <li class="deleting">
                    if entries == 0 {
                        <p>"Delete \"" (&thread.name) "\"?"</p>
                        <form hx-post=(&delete)>
                            <button type="submit">"Delete"</button>
                        </form>
                    } else {
                        <p>"Delete \"" (&thread.name) "\", which has " (&count) "?"</p>
                        <form hx-post=(&delete)>
                            <select name="move_to" aria-label="Move the knots to">
                                for other in &others {
                                    <option value=(other.id.to_string())>(&other.name)</option>
                                }
                            </select>
                            <button type="submit">"Move knots and delete"</button>
                        </form>
                        <form hx-post=(&delete) hx-confirm=(confirm)>
                            <button type="submit">"Delete with knots"</button>
                        </form>
                    }
                    <button
                        type="button"
                        hx-get=(row)
                        hx-target="closest li"
                        hx-swap="outerHTML"
                    >
                        "Cancel"
                    </button>
                </li>
            },
        )
        .await?,
    )
    .into_response(cx)
}

/// Deletes the thread: with a `move_to` field, after moving its entries to
/// that thread; without one, together with its entries.
///
/// Entries may have disappeared or changed thread, so the page is reloaded
/// (`HX-Refresh`) instead of updating its parts.
#[route(POST)]
pub(in crate::ui) async fn delete_thread(
    cx: &Cx,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let id = *thread_id(cx)?;
    let deleted = match form.get("move_to") {
        Some(to) => {
            let Ok(to) = to.parse() else {
                return Err(bad_request("invalid `move_to` field").into());
            };
            db::thread::delete_moving(database(cx), id, to)
                .await
                .map(Some)
        }
        None => db::thread::delete_with_entries(database(cx), id)
            .await
            .map(|()| None),
    };

    match deleted {
        // This page reloads; the others update from the event (see
        // `events`). Fails only when no event stream is open, which is fine.
        Ok(moved_to) => {
            let _ = context::<Updates>(cx)
                .0
                .send(Update::ThreadDeleted { id, moved_to });
        }
        Err(db::Error::ThreadNotFound) => return Err(not_found().into()),
        Err(error @ (db::Error::LastThread | db::Error::MoveToSameThread)) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            tracing::error!(?error, "Failed to delete the thread");
            return Err(internal_server_error(Error::msg("failed to delete the thread")).into());
        }
    }

    response_headers(cx).append(
        HeaderName::from_static("hx-refresh"),
        HeaderValue::from_static("true"),
    );
    StatusCode::NO_CONTENT.into_response(cx)
}
