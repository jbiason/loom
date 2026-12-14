//! A single thread. This module maps to `/threads/{thread_id}`; `edit`
//! serves its edit form, and `delete` deletes it.

pub(super) mod delete;
pub(super) mod edit;

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::{Form, Html},
        error::{bad_request, internal_server_error, not_found},
        module_param,
        response::{IntoResponse, Response},
        route,
    },
    view::view,
};

use super::thread_row;
use crate::{
    db,
    ui::{
        components::entry_thread_select,
        database,
        events::{Update, Updates},
        render,
    },
};

module_param!(pub thread_id: i32 else bad_request);

/// The thread's row, unchanged: what the edit form's "Cancel" puts back.
#[route(GET)]
pub(in crate::ui) async fn show_thread(cx: &Cx) -> Result<Response> {
    let thread = load(cx).await?;
    Html(render(cx, view! { thread_row(thread: &thread) }).await?).into_response(cx)
}

/// Saves the edit form's name and color, and answers with the updated row,
/// plus the "New entry" thread select as an out-of-band swap, so a new name
/// shows there without a reload. (A color change doesn't affect the select,
/// but it's sent anyway.)
#[route(POST)]
pub(in crate::ui) async fn update_thread(
    cx: &Cx,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let id = *thread_id(cx)?;
    let (Some(name), Some(color)) = (form.get("name"), form.get("color")) else {
        return Err(bad_request("missing `name` or `color` field").into());
    };

    let thread = match db::thread::update(database(cx), id, name, color).await {
        Ok(thread) => thread,
        Err(db::Error::ThreadNotFound) => return Err(not_found().into()),
        Err(
            error @ (db::Error::EmptyThreadName
            | db::Error::DuplicateThreadName(_)
            | db::Error::InvalidColor(_)),
        ) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            eprintln!("Failed to save the thread: {error:?}");
            return Err(internal_server_error(Error::msg("failed to save the thread")).into());
        }
    };
    // Fails only when no event stream is open, which is fine.
    let _ = context::<Updates>(cx)
        .0
        .send(Update::ThreadChanged(thread.clone()));
    let threads = match db::thread::list(database(cx)).await {
        Ok(threads) => threads,
        Err(error) => {
            eprintln!("Failed to load the threads: {error:?}");
            return Err(internal_server_error(Error::msg("failed to load the threads")).into());
        }
    };
    Html(
        render(
            cx,
            view! {
                thread_row(thread: &thread)
                entry_thread_select(threads: &threads, oob: true)
            },
        )
        .await?,
    )
    .into_response(cx)
}

/// The thread in the path, or a `404` if there's none.
async fn load(cx: &Cx) -> Result<db::thread::Model> {
    let id = *thread_id(cx)?;
    match db::thread::get(database(cx), id).await {
        Ok(Some(thread)) => Ok(thread),
        Ok(None) => Err(not_found().into()),
        Err(error) => {
            eprintln!("Failed to load the thread: {error:?}");
            Err(internal_server_error(Error::msg("failed to load the thread")).into())
        }
    }
}
