//! Managing threads: the list in the threads popover, and the requests that
//! change it. This module maps to `/threads`.

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::Cx,
    router::{
        content::{Form, Html},
        error::{bad_request, internal_server_error},
        response::{IntoResponse, Response},
        route,
    },
    view::{View, component, view},
};

use super::{database, render};
use crate::db;

/// The threads, each with its color and name. Replaced as a whole whenever a
/// thread changes (see `add_thread`).
#[component]
pub async fn thread_list(cx: &Cx, threads: &[db::thread::Model]) -> Result<impl View> {
    Ok(view! {
        <ul id="thread-list">
            for thread in threads {
                <li>
                    <span
                        class="swatch"
                        style=(format!("background: {}", thread.color))
                    ></span>
                    (&thread.name)
                </li>
            }
        </ul>
    })
}

/// Creates a thread from the popover's form, and answers with the updated
/// list.
#[route(POST)]
pub(super) async fn add_thread(
    cx: &Cx,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let (Some(name), Some(color)) = (form.get("name"), form.get("color")) else {
        return Err(bad_request("missing `name` or `color` field").into());
    };

    match db::thread::add(database(cx), name, color).await {
        Ok(_) => {}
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
    }

    let threads = match db::thread::list(database(cx)).await {
        Ok(threads) => threads,
        Err(error) => {
            eprintln!("Failed to load the threads: {error:?}");
            return Err(internal_server_error(Error::msg("failed to load the threads")).into());
        }
    };
    Html(render(cx, view! { thread_list(threads: &threads) }).await?).into_response(cx)
}
