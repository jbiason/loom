//! The "On this day" tab: entries from today's day and month in earlier
//! years. This module maps to `/on-this-day`.

use topcoat::{
    Result,
    context::Cx,
    router::{page, segment},
    view::{View, view},
};

use super::{Tab, Title, journal, load_threads, tabs};

segment!(rename: "on-this-day");

#[page(with(Title("Loom: On this day")))]
pub(super) async fn on_this_day(cx: &Cx) -> Result<impl View> {
    let threads = load_threads(cx).await?;
    Ok(view! {
        journal(
            threads: &threads,
            tabs(current: Tab::OnThisDay)
            <div class="empty-tapestry">
                <h2>"Nothing on this day in earlier years."</h2>
            </div>
        )
    })
}
