//! The edit form for a thread. This module maps to
//! `/threads/{thread_id}/edit`.

use topcoat::{
    Result,
    context::Cx,
    router::{
        content::Html,
        href,
        response::{IntoResponse, Response},
        route,
    },
    view::view,
};

use super::{load, show_thread, thread_id, update_thread};
use crate::ui::render;

/// A form in place of the thread's row, to change its color and name. "Save"
/// answers with the updated row, "Cancel" with the unchanged one; both
/// replace the form.
#[route(GET)]
pub(in crate::ui) async fn edit_thread(cx: &Cx) -> Result<Response> {
    let thread = load(cx).await?;
    let row = href!(show_thread, thread_id: thread.id);
    let save = href!(update_thread, thread_id: thread.id);

    Html(
        render(
            cx,
            view! {
                <li>
                    <form hx-post=(save) hx-target="closest li" hx-swap="outerHTML">
                        <input
                            type="color"
                            name="color"
                            value=(&thread.color)
                            aria-label="Color"
                        />
                        <input
                            name="name"
                            value=(&thread.name)
                            aria-label="Name"
                            required=""
                        />
                        <button type="submit">"Save"</button>
                        <button
                            type="button"
                            hx-get=(row)
                            hx-target="closest li"
                            hx-swap="outerHTML"
                        >
                            "Cancel"
                        </button>
                    </form>
                </li>
            },
        )
        .await?,
    )
    .into_response(cx)
}
