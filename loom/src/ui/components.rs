//! Reusable pieces of the web interface.

use topcoat::{
    Result,
    context::Cx,
    view::{Child, View, component, view},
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

/// A day in the timeline: the date followed by that day's entries.
#[component]
pub async fn day(cx: &Cx, date: &str, #[default] child: Child<'_>) -> Result<impl View> {
    Ok(view! {
        <section class="day">
            <h2>(date)</h2>
            (child)
        </section>
    })
}
