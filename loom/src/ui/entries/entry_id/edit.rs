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

use super::{delete::delete_entry, entry_id, update_entry};
use crate::{
    db,
    ui::{attachments::attachments_field, database, dates::DateFormatter, render},
};

/// The content of the edit panel (`#edit-entry`) for an entry: its thread,
/// text, attachments (which can be removed, or added to), and date and time,
/// with "Save" and "Delete". "Delete" opens a
/// confirmation popover on top of the panel, which deletes the entry (see
/// `delete`). Clicking a card loads it there and
/// opens the panel.
#[route(GET)]
pub(in crate::ui) async fn edit_entry(cx: &Cx) -> Result<Response> {
    let id = *entry_id(cx)?;
    let (entry, threads, attachments) = match tokio::try_join!(
        db::entry::get(database(cx), id),
        db::thread::list(database(cx)),
        db::attachment::of_entry(database(cx), id),
    ) {
        Ok((Some(entry), threads, attachments)) => (entry, threads, attachments),
        Ok((None, ..)) => return Err(not_found().into()),
        Err(error) => {
            tracing::error!(?error, "Failed to load the entry");
            return Err(internal_server_error(Error::msg("failed to load the entry")).into());
        }
    };
    let date = context::<DateFormatter>(cx).input_value(&entry.date);
    let location = entry.location().map(|location| location.to_string());
    let save = href!(update_entry, entry_id: entry.id);
    let delete = href!(delete_entry, entry_id: entry.id);

    Html(
        render(
            cx,
            view! {
                <div class="panel-header">
                    <h3>"Edit knot"</h3>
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
                // The file input's uploads aren't sent again when saving:
                // only their ids, in the list's hidden fields, are.
                <form
                    hx-post=(save)
                    hx-swap="none"
                    hx-params="not file"
                    // Saved: the card changes through the event stream, so the
                    // panel just closes. A page without a stream ("On this
                    // day", the search) reloads instead.
                    hx-on:htmx:after-request="
                        if (event.detail.elt === this && event.detail.successful) {
                            if (document.querySelector('[sse-connect]')) {
                                document.getElementById('edit-entry').hidePopover();
                            } else {
                                location.reload();
                            }
                        }
                    "
                    // Ctrl+Enter (Cmd+Enter on a Mac) sends the form, like the
                    // button: the browser's checks still run.
                    hx-on:keydown="
                        if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
                            event.preventDefault();
                            this.requestSubmit();
                        }
                    "
                >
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
                    <textarea name="content">(&entry.content)</textarea>
                    <small>"Markdown enabled."</small>
                    attachments_field(attachments: &attachments, ask_photo: false)
                    <input
                        type="datetime-local"
                        name="date"
                        value=(date)
                        aria-label="Date and time"
                        required=""
                    />
                    // The location can't be typed, only removed: it comes
                    // from elsewhere (an image's, or a spinner's). Removing
                    // the row leaves the form without the field, which
                    // removes the location when saved.
                    if let Some(location) = location {
                        <div class="location-field">
                            <input
                                type="text"
                                name="location"
                                value=(location)
                                readonly=""
                                aria-label="Location"
                            />
                            <button
                                type="button"
                                aria-label="Remove the location"
                                hx-on:click="this.closest('.location-field').remove()"
                            >
                                "×"
                            </button>
                        </div>
                    }
                    <div class="panel-actions">
                        <button type="submit">"Save"</button>
                        <button
                            type="button"
                            class="danger"
                            popovertarget="confirm-delete"
                        >
                            "Delete"
                        </button>
                    </div>
                </form>
                // Inside the edit panel, so the browser keeps the panel open
                // under it; closing it (Esc, clicking outside, "Cancel")
                // returns to the panel.
                <div id="confirm-delete" class="confirm" popover="">
                    <p>"Delete this knot? This can't be undone."</p>
                    <form
                        hx-post=(delete)
                        hx-swap="none"
                        // Deleted: the card is removed through the event
                        // stream, so the panel just closes. A page without a stream ("On this
                        // day", the search) reloads instead.
                        hx-on:htmx:after-request="
                            if (event.detail.elt === this && event.detail.successful) {
                                if (document.querySelector('[sse-connect]')) {
                                    document.getElementById('edit-entry').hidePopover();
                                } else {
                                    location.reload();
                                }
                            }
                        "
                    >
                        <div class="panel-actions even">
                            <button type="submit" class="danger">
                                "Yes, delete this knot"
                            </button>
                            <button
                                type="button"
                                popovertarget="confirm-delete"
                                popovertargetaction="hide"
                            >
                                "Cancel"
                            </button>
                        </div>
                    </form>
                </div>
            },
        )
        .await?,
    )
    .into_response(cx)
}
