//! Reusable pieces of the web interface.

use topcoat::{
    Result,
    context::Cx,
    view::{View, component, view},
};

/// A single journal entry.
#[component]
pub async fn entry(cx: &Cx, content: &str) -> Result<impl View> {
    Ok(view! {
        <div class="entry">
            (content)
        </div>
    })
}
