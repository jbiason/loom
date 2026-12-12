//! Web interface. This module maps to `/`.

mod components;
mod events;
mod static_files;

use std::collections::HashMap;

use sea_orm::DatabaseConnection;
use tokio::sync::broadcast;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        Router, StatusCode,
        content::Form,
        error::{bad_request, internal_server_error, see_other},
        href, module_router, page,
        request::headers,
        response::{IntoResponse, Response},
        route,
    },
    view::{View, view},
};

use self::{components::timeline, events::NewEntries};
use crate::db;

pub fn router(db: DatabaseConnection) -> Router {
    // Only the newest few entries wait for slow event streams; one that
    // falls further behind misses some.
    let (new_entries, _) = broadcast::channel(16);
    module_router!()
        .with(db)
        .with(NewEntries(new_entries))
        .build()
}

/// The database connection given to `router`.
fn database(cx: &Cx) -> &DatabaseConnection {
    context(cx)
}

#[page]
async fn home(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html>
            <head>
                <title>"Loom"</title>
                <script src=(href!(static_files::htmx))></script>
                <script src=(href!(static_files::sse))></script>
            </head>
            <body>
                <h1>"Loom"</h1>
                <form
                    method="post"
                    hx-post=(href!(add_entry))
                    hx-swap="none"
                    hx-on:htmx:after-request="if (event.detail.successful) this.reset()"
                >
                    <textarea name="content" required=""></textarea>
                    <button type="submit">"Add"</button>
                </form>
                timeline()
            </body>
        </html>
    })
}

/// Receives the form on the home page.
///
/// The new entry reaches the page through the event stream, so htmx requests
/// get an empty response. Without JavaScript, it redirects back to the home
/// page, so reloading it doesn't send the form again.
#[route(POST)]
async fn add_entry(cx: &Cx, Form(form): Form<HashMap<String, String>>) -> Result<Response> {
    let Some(content) = form.get("content") else {
        return Err(bad_request("missing `content` field").into());
    };

    let entry = match db::entry::add(database(cx), content).await {
        Ok(entry) => entry,
        Err(error @ db::Error::EmptyEntry) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            eprintln!("Failed to save the entry: {error:?}");
            return Err(internal_server_error(Error::msg("failed to save the entry")).into());
        }
    };
    // Fails only when no event stream is open, which is fine.
    let _ = context::<NewEntries>(cx).0.send(entry);

    if headers(cx).contains_key("hx-request") {
        StatusCode::NO_CONTENT.into_response(cx)
    } else {
        see_other(href!(home).resolve(cx)).into_response(cx)
    }
}
