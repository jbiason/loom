//! Web interface. This module maps to `/`.

mod components;

use std::collections::HashMap;

use sea_orm::DatabaseConnection;
use topcoat::{
    Result,
    context::Cx,
    router::{
        Router,
        content::Form,
        error::{SeeOther, see_other},
        href, module_router, page, route,
    },
    view::{View, view},
};

use self::components::{day, entry};

pub fn router(db: DatabaseConnection) -> Router {
    module_router!().with(db).build()
}

#[page]
async fn home(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html>
            <head>
                <title>"Loom"</title>
            </head>
            <body>
                <h1>"Loom"</h1>
                <form method="post">
                    <textarea name="content"></textarea>
                    <button type="submit">"Add"</button>
                </form>
                day(
                    date: "2026-12-09",
                    entry(content: "Second entry of the day.")
                    entry(content: "First entry of the day.")
                )
                day(
                    date: "2026-12-08",
                    entry(content: "The only entry of the day.")
                )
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
    // Not saved yet.
    println!("New entry: {:?}", form.get("content"));
    Ok(see_other(href!(home).resolve(cx)))
}
