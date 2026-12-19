//! Reusable pieces of the web interface.

use chrono::{DateTime, SecondsFormat, Utc};
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{error::internal_server_error, href},
    view::{Child, Unescaped, View, component, view},
};

use super::{
    attachments::{IMAGE_TYPES, attachment_id, is_track},
    database,
    dates::DateFormatter,
    entries::entry_id,
    markdown,
};
use crate::db;

/// The "New entry" panel's thread select: the thread the entry goes into. The
/// first one (usually "Journal") is chosen by default.
///
/// With `oob`, it's marked for an out-of-band swap (`hx-swap-oob`): sent along
/// with another answer, htmx uses it to replace the select on the page, by
/// its id, so it shows threads added or renamed since the page loaded.
#[component]
pub async fn entry_thread_select(
    cx: &Cx,
    threads: &[db::thread::Model],
    oob: bool,
) -> Result<impl View> {
    Ok(view! {
        if oob {
            <select
                id="new-entry-thread"
                name="thread"
                aria-label="Thread"
                required=""
                hx-swap-oob="true"
            >
                for thread in threads {
                    <option value=(thread.id.to_string())>(&thread.name)</option>
                }
            </select>
        } else {
            <select id="new-entry-thread" name="thread" aria-label="Thread" required="">
                for thread in threads {
                    <option value=(thread.id.to_string())>(&thread.name)</option>
                }
            </select>
        }
    })
}

/// A card's thread label: the thread's name, on its color. `data-thread`
/// holds the thread's id, so all of a thread's labels can be found at once.
///
/// With `oob`, it's marked for an out-of-band swap that replaces every label
/// of the thread on the page, so a renamed or recolored thread shows on all
/// its cards without a reload.
#[component]
pub async fn thread_label(cx: &Cx, thread: &db::thread::Model, oob: bool) -> Result<impl View> {
    let id = thread.id.to_string();
    let style = format!("--thread-color: {}", thread.color);
    Ok(view! {
        if oob {
            <span
                class="thread"
                data-thread=(&id)
                style=(&style)
                hx-swap-oob=(format!("outerHTML:.thread[data-thread='{id}']"))
            >
                (&thread.name)
            </span>
        } else {
            <span class="thread" data-thread=(&id) style=(&style)>
                (&thread.name)
            </span>
        }
    })
}

/// All entries, grouped by day, newest first, or a message inviting to write
/// the first one when there are none.
///
/// Also listens for new entries (see `events`): a `new-date` event goes at the
/// top of the timeline, and a `new-entry` event at the top of the newest day.
#[component]
pub async fn timeline(cx: &Cx) -> Result<impl View> {
    let entries = match db::entry::list(database(cx)).await {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("Failed to load the entries: {error:?}");
            return Err(internal_server_error(Error::msg("failed to load the entries")).into());
        }
    };

    // The stream starts after the newest entry shown here.
    let events = href!(super::events::events).resolve(cx);
    let events = match entries.first() {
        Some((newest, ..)) => format!("{events}?after={}", newest.id),
        None => events,
    };

    // Group the entries, each with its thread and attachments, by day. They
    // come newest first, so each day's entries are next to each other.
    type Row = (
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    );
    let mut days: Vec<(String, Vec<Row>)> = Vec::new();
    for row in entries {
        let date = context::<DateFormatter>(cx).day(&row.0.date);
        match days.last_mut() {
            Some((last, entries)) if *last == date => entries.push(row),
            _ => days.push((date, vec![row])),
        }
    }

    Ok(view! {
        <div
            id="timeline"
            hx-ext="sse"
            sse-connect=(events)
            sse-swap="new-date"
            hx-swap="afterbegin"
        >
            <div
                hidden=""
                sse-swap="new-entry"
                hx-target="#timeline .entries"
                hx-swap="afterbegin"
            ></div>
            // Receives `thread-update` events. Their content is a label
            // marked for an out-of-band swap, which htmx applies to the
            // thread's labels; nothing goes into this element itself.
            <div hidden="" sse-swap="thread-update" hx-swap="none"></div>
            // Hidden by CSS as soon as a day is added (a new entry, from this
            // tab or another), so it needs no event of its own. Deleting the
            // last entry reloads the page, which brings it back.
            if days.is_empty() {
                <div class="empty-tapestry">
                    <h2>"Your tapestry is empty."</h2>
                    <p>"Every knot you tie is woven into it."</p>
                    <button type="button" popovertarget="new-entry">"Tie your first knot"</button>
                </div>
            }
            for (date, entries) in &days {
                day(
                    date: date,
                    for (item, thread, attachments) in entries {
                        entry(
                            id: item.id,
                            content: &item.content,
                            date: &item.date,
                            thread: thread,
                            attachments: attachments,
                        )
                    }
                )
            }
        </div>
    })
}

/// The icon before a GPX file's name: a globe. Drawn in the text's color,
/// at the text's size; the name says what it is, so screen readers skip it.
const GLOBE_ICON: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/></svg>"#;

/// A single journal entry: its text, then its attachments (GPX files as rows
/// with a globe before their names, opening a map; images as thumbnails;
/// other files as rows with their names; each linking to the file), then a
/// line with its time on the left and its thread, as a label in the thread's
/// color, on the right.
///
/// Clicking it (unless text is being selected, or on a link), or pressing
/// Enter on it (not on a link), loads its edit form into the `#edit-entry`
/// panel and opens the panel.
#[component]
pub async fn entry(
    cx: &Cx,
    id: i32,
    content: &str,
    date: &DateTime<Utc>,
    thread: &db::thread::Model,
    attachments: &[db::attachment::WithFile],
) -> Result<impl View> {
    let time = context::<DateFormatter>(cx).time(date);
    // GPX files come first, then images, then other files, each in the order
    // they were attached. Each as its address and name.
    let mut tracks = Vec::new();
    let mut images = Vec::new();
    let mut files = Vec::new();
    for (attachment, file) in attachments {
        let url =
            href!(attachment_id::download_attachment, attachment_id: attachment.id).resolve(cx);
        let name = attachment.name.clone();
        if IMAGE_TYPES.contains(&file.content_type.as_str()) {
            images.push((url, name));
        } else if is_track(&name, &file.content_type) {
            tracks.push((url, name));
        } else {
            files.push((url, name));
        }
    }
    // The exact moment, for screen readers and scripts.
    let moment = date.to_rfc3339_opts(SecondsFormat::Secs, true);
    Ok(view! {
        <article
            class="entry"
            tabindex="0"
            hx-get=(href!(entry_id::edit::edit_entry, entry_id: id))
            hx-trigger="
                click[!window.getSelection().toString() && !target.closest('a')],
                keyup[key=='Enter' && !target.closest('a')]
            "
            hx-target="#edit-entry"
            // Replaces the panel's content. Without it, the card would inherit
            // `#timeline`'s `afterbegin` and add a form on every click.
            hx-swap="innerHTML"
            hx-on:htmx:after-request="
                if (event.detail.successful) {
                    document.getElementById('edit-entry').showPopover();
                }
            "
        >
            // Safe to insert as is: `to_html` escapes raw HTML and drops
            // unsafe links (see `markdown`).
            <div class="entry-content">(Unescaped::new_unchecked(markdown::to_html(content)))</div>
            // GPX files are shown in the page's map viewer, images in its
            // image viewer; other files open in a new tab, where they're
            // downloaded.
            if !tracks.is_empty() {
                <ul class="entry-attachments">
                    for (url, name) in &tracks {
                        <li>
                            // A plain click shows the track in the page's map
                            // viewer instead (see `static_files/vendor/map.js`);
                            // with a modifier key, the link works as usual, and
                            // downloads the file.
                            <a
                                href=(url)
                                target="_blank"
                                rel="noopener"
                                data-name=(name)
                                hx-on:click="
                                    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) {
                                        return;
                                    }
                                    event.preventDefault();
                                    showTrack(this.href, this.dataset.name);
                                "
                            >
                                (Unescaped::new_unchecked(GLOBE_ICON))
                                (name)
                            </a>
                        </li>
                    }
                </ul>
            }
            if !images.is_empty() {
                <div class="entry-images">
                    for (url, name) in &images {
                        // A plain click shows the image in the page's viewer
                        // instead; with a modifier key (to open it in a new
                        // tab or window), the link works as usual.
                        <a
                            href=(url)
                            target="_blank"
                            rel="noopener"
                            hx-on:click="
                                if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) {
                                    return;
                                }
                                event.preventDefault();
                                const viewer = document.getElementById('image-viewer');
                                const image = viewer.querySelector('img');
                                const name = this.querySelector('img').alt;
                                image.removeAttribute('src');
                                image.src = this.href;
                                image.alt = name;
                                viewer.querySelector('.name').textContent = name;
                                viewer.showPopover();
                            "
                        >
                            // Loaded only when scrolled into view.
                            <img src=(url) alt=(name) loading="lazy" />
                        </a>
                    }
                </div>
            }
            if !files.is_empty() {
                <ul class="entry-attachments">
                    for (url, name) in &files {
                        <li>
                            <a href=(url) target="_blank" rel="noopener">(name)</a>
                        </li>
                    }
                </ul>
            }
            // Last, after the attachments, so it closes the card.
            <div class="entry-meta">
                <time datetime=(moment)>(time)</time>
                thread_label(thread: thread, oob: false)
            </div>
        </article>
    })
}

/// A message for a failed request, shown right before the element that sent
/// it (see `HTMX_CONFIG`). It removes
/// itself after 5 seconds (htmx fires `htmx:load` when it inserts it), or
/// when its close button is pressed. See `error_response`.
#[component]
pub async fn callout(cx: &Cx, message: &str) -> Result<impl View> {
    Ok(view! {
        <article
            class="callout"
            role="alert"
            hx-on:htmx:load="setTimeout(() => this.remove(), 5000)"
        >
            <p>(message)</p>
            <button
                type="button"
                aria-label="Close"
                hx-on:click="this.closest('article').remove()"
            >
                "×"
            </button>
        </article>
    })
}

/// A day in the timeline: the date followed by that day's entries.
#[component]
pub async fn day(cx: &Cx, date: &str, #[default] child: Child<'_>) -> Result<impl View> {
    Ok(view! {
        <section class="day">
            <h2>(date)</h2>
            <div class="entries">
                (child)
            </div>
        </section>
    })
}
