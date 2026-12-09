//! Web interface. This module maps to `/`.

mod components;

use topcoat::{
    Result,
    context::Cx,
    router::{Router, module_router, page},
    view::{View, view},
};

use self::components::{day, entry};

pub fn router() -> Router {
    module_router!().build()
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
