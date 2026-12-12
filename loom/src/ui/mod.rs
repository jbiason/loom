//! Web interface. This module maps to `/`.

mod components;
mod static_files;

use std::collections::HashMap;

use sea_orm::DatabaseConnection;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        Router,
        content::Form,
        error::{SeeOther, bad_request, internal_server_error, see_other},
        href, module_router, page, route,
    },
    view::{View, view},
};

use self::components::timeline;
use crate::db;

pub fn router(db: DatabaseConnection) -> Router {
    module_router!().with(db).build()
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
            </head>
            <body>
                <h1>"Loom"</h1>
                <form
                    method="post"
                    hx-post=(href!(add_entry))
                    hx-target="#timeline"
                    hx-swap="outerHTML"
                >
                    <textarea name="content"></textarea>
                    <button type="submit">"Add"</button>
                </form>
                timeline()
            </body>
        </html>
    })
}

/// Receives the form on the home page.
///
/// Redirects back to the home page afterwards, so reloading it doesn't send
/// the form again.
#[route(POST)]
async fn add_entry(cx: &Cx, Form(form): Form<HashMap<String, String>>) -> Result<SeeOther> {
    let Some(content) = form.get("content") else {
        return Err(bad_request("missing `content` field").into());
    };

    if let Err(error) = db::entry::add(database(cx), content).await {
        eprintln!("Failed to save the entry: {error:?}");
        return Err(internal_server_error(Error::msg("failed to save the entry")).into());
    }

    Ok(see_other(href!(home).resolve(cx)))
}
