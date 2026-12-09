//! Web interface. This module maps to `/`.

use topcoat::{
    Result,
    context::Cx,
    router::{Router, module_router, page},
    view::{View, view},
};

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
                <p>"Nothing woven yet."</p>
            </body>
        </html>
    })
}
