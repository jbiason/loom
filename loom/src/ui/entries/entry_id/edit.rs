//! The edit form for an entry. This module maps to
//! `/entries/{entry_id}/edit`.

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::Html,
        error::{internal_server_error, not_found},
        href,
        response::{IntoResponse, Response},
        route,
    },
    view::view,
};

use super::{entry_id, update_entry};
use crate::{
    db,
    ui::{database, dates::DateFormatter, render},
};

/// The content of the edit panel (`#edit-entry`) for an entry: its thread,
/// text, and date and time, with "Save". Clicking a card loads it there and
/// opens the panel.
#[route(GET)]
pub(in crate::ui) async fn edit_entry(cx: &Cx) -> Result<Response> {
    let id = *entry_id(cx)?;
    let (entry, threads) = match tokio::try_join!(
        db::entry::get(database(cx), id),
        db::thread::list(database(cx)),
    ) {
        Ok((Some(entry), threads)) => (entry, threads),
        Ok((None, _)) => return Err(not_found().into()),
        Err(error) => {
            eprintln!("Failed to load the entry: {error:?}");
            return Err(internal_server_error(Error::msg("failed to load the entry")).into());
        }
    };
    let date = context::<DateFormatter>(cx).input_value(&entry.date);
    let save = href!(update_entry, entry_id: entry.id);

    Html(
        render(
            cx,
            view! {
                <div class="panel-header">
                    <h3>"Edit entry"</h3>
                    <button
                        type="button"
                        class="panel-close"
                        popovertarget="edit-entry"
                        popovertargetaction="hide"
                        aria-label="Close"
                    >
                        "×"
                    </button>
                </div>
                <form hx-post=(save) hx-swap="none">
                    <select name="thread" aria-label="Thread" required="">
                        for thread in &threads {
                            if thread.id == entry.thread_id {
                                <option value=(thread.id.to_string()) selected="">
                                    (&thread.name)
                                </option>
                            } else {
                                <option value=(thread.id.to_string())>(&thread.name)</option>
                            }
                        }
                    </select>
                    <textarea name="content" required="">(&entry.content)</textarea>
                    <input
                        type="datetime-local"
                        name="date"
                        value=(date)
                        aria-label="Date and time"
                        required=""
                    />
                    <button type="submit">"Save"</button>
                </form>
            },
        )
        .await?,
    )
    .into_response(cx)
}
