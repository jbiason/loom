//! Reusable pieces of the web interface.

use chrono::{DateTime, SecondsFormat, Utc};
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{error::internal_server_error, href},
    view::{Child, View, component, view},
};

use super::{database, dates::DateFormatter, entries::entry_id};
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

/// All entries, grouped by day, newest first.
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
        Some((newest, _)) => format!("{events}?after={}", newest.id),
        None => events,
    };

    // Group the entries, each with its thread, by day. They come newest
    // first, so each day's entries are next to each other.
    let mut days: Vec<(String, Vec<(db::entry::Model, db::thread::Model)>)> = Vec::new();
    for (entry, thread) in entries {
        let date = context::<DateFormatter>(cx).day(&entry.date);
        match days.last_mut() {
            Some((last, entries)) if *last == date => entries.push((entry, thread)),
            _ => days.push((date, vec![(entry, thread)])),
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
            for (date, entries) in &days {
                day(
                    date: date,
                    for (item, thread) in entries {
                        entry(
                            id: item.id,
                            content: &item.content,
                            date: &item.date,
                            thread: thread,
                        )
                    }
                )
            }
        </div>
    })
}

/// A single journal entry: its text, then a line with its time on the left
/// and its thread, as a label in the thread's color, on the right.
///
/// Clicking it (unless text is being selected), or pressing Enter on it,
/// loads its edit form into the `#edit-entry` panel and opens the panel.
#[component]
pub async fn entry(
    cx: &Cx,
    id: i32,
    content: &str,
    date: &DateTime<Utc>,
    thread: &db::thread::Model,
) -> Result<impl View> {
    let time = context::<DateFormatter>(cx).time(date);
    // The exact moment, for screen readers and scripts.
    let moment = date.to_rfc3339_opts(SecondsFormat::Secs, true);
    Ok(view! {
        <article
            class="entry"
            tabindex="0"
            hx-get=(href!(entry_id::edit::edit_entry, entry_id: id))
            hx-trigger="click[!window.getSelection().toString()], keyup[key=='Enter']"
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
            <div class="entry-content">(content)</div>
            <div class="entry-meta">
                <time datetime=(moment)>(time)</time>
                <span class="thread" style=(format!("--thread-color: {}", thread.color))>
                    (&thread.name)
                </span>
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
