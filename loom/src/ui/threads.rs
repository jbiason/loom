//! Managing threads: the list in the settings page (see `settings`), and the
//! requests that change it. This module maps to `/threads`; `thread_id`
//! handles a single thread.

mod thread_id;

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::{Form, Html},
        error::{bad_request, internal_server_error},
        href,
        response::{IntoResponse, Response},
        route,
    },
    view::{View, component, view},
};

use super::{
    database,
    events::{Update, Updates},
    render,
};
use crate::db;

/// The threads, each with its color and name. Replaced as a whole when a
/// thread is added (see `add_thread`); a single row is replaced when it's
/// edited.
#[component]
pub async fn thread_list(cx: &Cx, threads: &[db::thread::Model]) -> Result<impl View> {
    Ok(view! {
        <ul id="thread-list">
            for thread in threads {
                thread_row(thread: thread)
            }
        </ul>
    })
}

/// A thread in the list: its color, its name, and the buttons that swap the
/// row for the edit form (see `thread_id::edit`) or the delete form (see
/// `thread_id::delete`).
#[component]
pub async fn thread_row(cx: &Cx, thread: &db::thread::Model) -> Result<impl View> {
    Ok(view! {
        <li>
            <span class="swatch" style=(format!("background: {}", thread.color))></span>
            <span class="name">(&thread.name)</span>
            <button
                type="button"
                hx-get=(href!(thread_id::edit::edit_thread, thread_id: thread.id))
                hx-target="closest li"
                hx-swap="outerHTML"
            >
                "Edit"
            </button>
            <button
                type="button"
                hx-get=(href!(thread_id::delete::delete_form, thread_id: thread.id))
                hx-target="closest li"
                hx-swap="outerHTML"
            >
                "Delete"
            </button>
        </li>
    })
}

/// Creates a thread from the settings' form, and answers with the updated
/// list. Every open page, this one included, adds the thread to its thread
/// selects from the event (see `events`).
#[route(POST)]
pub(super) async fn add_thread(
    cx: &Cx,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let (Some(name), Some(color)) = (form.get("name"), form.get("color")) else {
        return Err(bad_request("missing `name` or `color` field").into());
    };

    match db::thread::add(database(cx), name, color).await {
        // Fails only when no event stream is open, which is fine.
        Ok(thread) => {
            let _ = context::<Updates>(cx).0.send(Update::ThreadAdded(thread));
        }
        Err(
            error @ (db::Error::EmptyThreadName
            | db::Error::DuplicateThreadName(_)
            | db::Error::InvalidColor(_)),
        ) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            tracing::error!(?error, "Failed to save the thread");
            return Err(internal_server_error(Error::msg("failed to save the thread")).into());
        }
    }

    let threads = match db::thread::list(database(cx)).await {
        Ok(threads) => threads,
        Err(error) => {
            tracing::error!(?error, "Failed to load the threads");
            return Err(internal_server_error(Error::msg("failed to load the threads")).into());
        }
    };
    Html(render(cx, view! { thread_list(threads: &threads) }).await?).into_response(cx)
}
