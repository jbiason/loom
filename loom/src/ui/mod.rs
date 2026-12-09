//! Web interface. This module maps to `/`.

mod components;

use topcoat::{
    Result,
    context::Cx,
    router::{Router, module_router, page},
    view::{View, view},
};

use self::components::entry;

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
                entry(content: "First entry.")
                entry(content: "Second entry.")
            </body>
        </html>
    })
}
