//! Reusable pieces of the web interface.

use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat, Utc};
use serde_json::json;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{error::internal_server_error, href},
    view::{Child, Unescaped, View, component, view},
};

use super::{
    attachments::{IMAGE_TYPES, attachment_id, is_kmz, is_track},
    database,
    dates::DateFormatter,
    entries::entry_id,
    markdown,
    sources::Sources,
};
use crate::db;

/// The "New entry" panel's thread select: the thread the entry goes into.
/// The `selected` one is chosen (the thread the page shows, if only one), or
/// else the first one (usually "Journal").
///
/// Threads added or renamed later reach it through events (see
/// `thread_option` and `thread_option_name`).
#[component]
pub async fn entry_thread_select(
    cx: &Cx,
    threads: &[db::thread::Model],
    selected: Option<i32>,
) -> Result<impl View> {
    Ok(view! {
        <select id="new-entry-thread" name="thread" aria-label="Thread" required="">
            for thread in threads {
                if selected == Some(thread.id) {
                    <option value=(thread.id.to_string()) selected="">(&thread.name)</option>
                } else {
                    <option value=(thread.id.to_string())>(&thread.name)</option>
                }
            }
        </select>
    })
}

/// The thread selects on the page, which list every thread: the "New knot"
/// panel's, the edit panel's, and the top bar's thread filter.
const THREAD_SELECTS: &str = "select[name='thread']";

/// A new thread's option, added at the end of every thread select on the
/// page (threads are listed in the order they were added). Marked for an
/// out-of-band swap; the `<datalist>` around it is only a wrapper, where an
/// option is a valid child: htmx adds only its content. A `<select>` wrapper
/// would make the option selected (the first option of a select is), and it
/// would stay selected in every select it's added to.
#[component]
pub async fn thread_option(cx: &Cx, thread: &db::thread::Model) -> Result<impl View> {
    let target = format!("beforeend:{THREAD_SELECTS}");
    Ok(view! {
        <datalist hx-swap-oob=(target)>
            <option value=(thread.id.to_string())>(&thread.name)</option>
        </datalist>
    })
}

/// A thread's new name for its options in every thread select on the page
/// (see `THREAD_SELECTS`). Marked for an out-of-band swap that replaces only
/// the options' text, so each option stays the same element, and stays
/// selected if it was.
#[component]
pub async fn thread_option_name(cx: &Cx, thread: &db::thread::Model) -> Result<impl View> {
    let target = format!("innerHTML:{THREAD_SELECTS} > option[value='{}']", thread.id);
    Ok(view! {
        <span hx-swap-oob=(target)>(&thread.name)</span>
    })
}

/// Removes a deleted thread's options from every thread select on the page
/// (see `THREAD_SELECTS`), as an out-of-band swap. A select that had it
/// chosen falls back to its first option.
#[component]
pub async fn thread_option_removal(cx: &Cx, id: i32) -> Result<impl View> {
    let target = format!("delete:{THREAD_SELECTS} > option[value='{id}']");
    Ok(view! {
        <div hx-swap-oob=(target)></div>
    })
}

/// Removes the cards of a thread deleted with its entries, as an
/// out-of-band swap. They're found by their label, which says their thread
/// even after an earlier move. Days and months left empty are hidden by CSS.
#[component]
pub async fn thread_entries_removal(cx: &Cx, id: i32) -> Result<impl View> {
    let target = format!("delete:.entry:has(.thread[data-thread='{id}'])");
    Ok(view! {
        <div hx-swap-oob=(target)></div>
    })
}

/// The removal of an entry's card, marked for an out-of-band swap: for an
/// entry deleted, or moved out of the thread a page shows.
#[component]
pub async fn entry_removal(cx: &Cx, id: i32) -> Result<impl View> {
    let target = format!("delete:#entry-{id}");
    Ok(view! {
        <div hx-swap-oob=(target)></div>
    })
}

/// A card's thread label: the thread's name, on its color. `data-thread`
/// holds the thread's id, so all of a thread's labels can be found at once.
///
/// With `replaces`, it's marked for an out-of-band swap that replaces every
/// label of that thread on the page: the same thread, so a renamed or
/// recolored thread shows on all its cards without a reload, or a deleted
/// thread whose entries were moved to this one.
#[component]
pub async fn thread_label(
    cx: &Cx,
    thread: &db::thread::Model,
    replaces: Option<i32>,
) -> Result<impl View> {
    let id = thread.id.to_string();
    let style = format!("--thread-color: {}", thread.color);
    Ok(view! {
        if let Some(replaced) = replaces {
            <span
                class="thread"
                data-thread=(&id)
                style=(&style)
                hx-swap-oob=(format!("outerHTML:.thread[data-thread='{replaced}']"))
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

/// How many entries a part of the timeline, or of a search, holds at least: it ends on a
/// whole month, so usually more (see `load_part`).
pub const PART_SIZE: u64 = 50;

/// An entry, with its thread and attachments.
type Row = db::entry::Saved;

/// A part of the timeline: the newest entries before `before` (or the
/// newest of all, if `None`), of all threads or only the thread `thread`,
/// at least `PART_SIZE` of them, from the start of a month (in the
/// configured timezone), so a month is never split between two parts. Also
/// gives where the next part ends (this part's start), if there are older
/// entries.
pub async fn load_part(
    cx: &Cx,
    thread: Option<i32>,
    before: Option<DateTime<Utc>>,
) -> Result<(Vec<Row>, Option<DateTime<Utc>>)> {
    let db = database(cx);
    let dates = context::<DateFormatter>(cx);
    let loaded = async {
        // From the start of the month of the `PART_SIZE`th entry, or all
        // that's left if there are fewer.
        let start = db::entry::part_start(db, thread, before, PART_SIZE)
            .await?
            .map(|date| dates.month_start(&date).unwrap_or(date));
        let entries = db::entry::list(db, thread, start, before).await?;
        let older = match start {
            Some(start) if db::entry::any_before(db, thread, start).await? => Some(start),
            _ => None,
        };
        Ok::<_, db::Error>((entries, older))
    };
    loaded.await.map_err(|error| {
        tracing::error!(?error, "Failed to load the entries");
        internal_server_error(Error::msg("failed to load the entries")).into()
    })
}

/// The timeline: its first part (see `load_part`), grouped by month and,
/// inside each month, by day, newest first, or a message inviting to write
/// the first entry when there are none. Older parts load as it scrolls (see
/// `timeline_part`).
///
/// Also listens for new and changed entries (see `events`): a `new-entry`
/// or `entry-changed` event brings an entry wrapped in its day and month,
/// and `placeEntry` (in `static_files/vendor/loom.js`) moves it where it
/// belongs, replacing its old card if it has one.
#[component]
pub async fn timeline(cx: &Cx, thread: Option<i32>) -> Result<impl View> {
    let (entries, older) = load_part(cx, thread, None).await?;

    // The stream starts after the last entry saved (the highest id: not
    // the newest date, since an entry may be dated before others saved
    // earlier, which may also be in a part not loaded yet), and sends only
    // the shown thread's entries.
    let last = match db::entry::last_id(database(cx)).await {
        Ok(last) => last,
        Err(error) => {
            tracing::error!(?error, "Failed to load the entries");
            return Err(internal_server_error(Error::msg("failed to load the entries")).into());
        }
    };
    let mut query = Vec::new();
    if let Some(last) = last {
        query.push(format!("after={last}"));
    }
    if let Some(thread) = thread {
        query.push(format!("thread={thread}"));
    }
    let events = href!(super::events::events).resolve(cx);
    let events = if query.is_empty() {
        events
    } else {
        format!("{events}?{}", query.join("&"))
    };

    Ok(view! {
        <div
            id="timeline"
            hx-ext="sse"
            sse-connect=(events)
        >
            // Receives `new-entry` and `entry-changed` events, adding each
            // at the end; once htmx has set them up, `placeEntry` moves them
            // into the timeline. A change can also be only the removal of
            // a card, which htmx applies itself.
            <div
                hidden=""
                sse-swap="new-entry,entry-changed"
                hx-swap="beforeend"
                hx-on:htmx:after-settle="placeEntry(this)"
            ></div>
            // Receive `thread-added`, `thread-changed` and `thread-deleted`
            // events. Their content is marked for out-of-band swaps, which
            // htmx applies to the thread selects, labels and cards; nothing
            // goes into these elements themselves.
            // Receives `entry-deleted` events: the removal of a card.
            <div hidden="" sse-swap="entry-deleted" hx-swap="none"></div>
            <div hidden="" sse-swap="thread-added" hx-swap="none"></div>
            <div hidden="" sse-swap="thread-changed" hx-swap="none"></div>
            <div hidden="" sse-swap="thread-deleted" hx-swap="none"></div>
            // Hidden by CSS as soon as an entry is added (from this tab or
            // another), so it needs no event of its own. Only rendered when
            // the page loads without entries: deleting the last entry, or
            // other cards removed by events, don't bring it back until a
            // reload.
            // Showing only one thread, it's that thread that's empty (and
            // "New knot" starts with it chosen).
            if entries.is_empty() && thread.is_some() {
                <div class="empty-tapestry">
                    <h2>"Nothing in this thread yet."</h2>
                    <button type="button" popovertarget="new-entry">"Tie a knot"</button>
                </div>
            } else if entries.is_empty() {
                <div class="empty-tapestry">
                    <h2>"Your tapestry is empty."</h2>
                    <p>"Every knot you tie is woven into it."</p>
                    <button type="button" popovertarget="new-entry">"Tie your first knot"</button>
                </div>
            }
            timeline_part(entries: &entries, thread: thread, text: "", older: older)
        </div>
    })
}

/// A part of the timeline's months (see `load_part`): `entries` grouped by
/// month and, inside each month, by day. If there are `older` entries (the
/// part's start), it ends with a button that loads the next part in its
/// place (`/older`, see `older`), clicked by htmx as soon as it
/// scrolls into view, so the months stay the timeline's own children.
///
/// The search shows its entries with it too: `text` is what was searched for,
/// which the button sends along, or empty in the timeline.
#[component]
pub async fn timeline_part(
    cx: &Cx,
    entries: &[Row],
    thread: Option<i32>,
    text: &str,
    older: Option<DateTime<Utc>>,
) -> Result<impl View> {
    // Group the entries by month, and each month's by day. They come newest
    // first, so each month's and each day's entries are next to each other.
    // A day's entries, and the day.
    type Day<'a> = (NaiveDate, Vec<&'a Row>);
    let dates = context::<DateFormatter>(cx);
    let sources = Sources::load(cx).await;
    let mut months: Vec<(NaiveDate, Vec<Day<'_>>)> = Vec::new();
    for row in entries {
        let day = dates.local_day(&row.0.date);
        match months.last_mut() {
            Some((last, days)) if same_month(*last, day) => match days.last_mut() {
                Some((last, entries)) if *last == day => entries.push(row),
                _ => days.push((day, vec![row])),
            },
            _ => months.push((day, vec![(day, vec![row])])),
        }
    }
    let months: Vec<(NaiveDate, String, Vec<Day<'_>>)> = months
        .into_iter()
        .map(|(day, days)| (day, dates.month(day), days))
        .collect();

    let older = older.map(|start| {
        let mut url = format!(
            "{}?before={}",
            href!(super::older::older_part).resolve(cx),
            start.to_rfc3339_opts(SecondsFormat::Secs, true)
        );
        if let Some(thread) = thread {
            url.push_str(&format!("&thread={thread}"));
        }
        url
    });
    // htmx adds these to the address, encoded.
    let values = (!text.is_empty()).then(|| json!({ "q": text }).to_string());

    Ok(view! {
        for (first_day, name, days) in &months {
            month(
                day: *first_day,
                name: name,
                for (day, entries) in days {
                    day(
                        day: *day,
                        for (item, thread, attachments) in entries.iter().copied() {
                            entry(
                                id: item.id,
                                content: &item.content,
                                date: &item.date,
                                thread: thread,
                                location: item.location(),
                                source: sources.name(item),
                                source_url: item.source_url.as_deref(),
                                attachments: attachments,
                            )
                        }
                    )
                }
            )
        }
        if let Some(url) = &older {
            <div class="load-older">
                <button
                    type="button"
                    class="outline secondary"
                    hx-get=(url)
                    hx-vals=(values.as_deref())
                    hx-trigger="click, revealed"
                    hx-target="closest .load-older"
                    hx-swap="outerHTML"
                >
                    "Load older knots"
                </button>
            </div>
        }
    })
}

/// The icon of what opens the map viewer: before a map file's name (GPX, KML
/// or KMZ), and after a card's thread label when its entry has a location. A
/// globe, drawn in the text's color, at the text's size; the name, or the
/// link's label, says what it is, so screen readers skip it.
const GLOBE_ICON: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/></svg>"#;

/// A single journal entry: on the left, its day of the month and weekday; on
/// the right, its text, then its attachments (map files as rows with a globe
/// before their names, opening a map; images as thumbnails; other files as
/// rows with their names, after a player for videos and audio; each linking
/// to the file), then a line with its time on the left and its thread, as a
/// label in the thread's color, on the right, followed by a globe opening its
/// location on a map, if it has one.
/// After the time of an entry sent through the API comes the name of its
/// `source` (see `Sources`), linking to the original if it has an address:
/// "14:30, via Mastodon".
///
/// Clicking it (unless text is being selected, or on a link or a player), or
/// pressing Enter on it (not on a link or a player), loads its edit form into
/// the `#edit-entry` panel and opens the panel.
#[component]
pub async fn entry(
    cx: &Cx,
    id: i32,
    content: &str,
    date: &DateTime<Utc>,
    thread: &db::thread::Model,
    location: Option<db::entry::Location>,
    source: Option<&str>,
    source_url: Option<&str>,
    attachments: &[db::attachment::WithFile],
) -> Result<impl View> {
    let dates = context::<DateFormatter>(cx);
    let time = dates.time(date);
    let day_number = dates.day_number(date);
    let weekday = dates.weekday(date);
    // Map files (GPX, KML and KMZ) come first, then images, then other
    // files, each in the order they were attached. Each as its address and
    // name; map files also with what the map loads (the file itself, or the
    // KML extracted from a KMZ), images with their thumbnail's address, and
    // other files with whether they're a video or audio.
    let mut tracks = Vec::new();
    let mut images = Vec::new();
    let mut files = Vec::new();
    for (attachment, file) in attachments {
        let url =
            href!(attachment_id::download_attachment, attachment_id: attachment.id).resolve(cx);
        let name = attachment.name.clone();
        if IMAGE_TYPES.contains(&file.content_type.as_str()) {
            let thumbnail =
                href!(attachment_id::thumbnail::attachment_thumbnail, attachment_id: attachment.id)
                    .resolve(cx);
            images.push((url, thumbnail, name));
        } else if is_track(&name, &file.content_type) {
            tracks.push((url.clone(), url, name));
        } else if is_kmz(&name, &file.content_type) {
            let kml = href!(attachment_id::kml::kmz_kml, attachment_id: attachment.id).resolve(cx);
            tracks.push((url, kml, name));
        } else {
            let is = |kind| file.content_type.starts_with(kind);
            files.push((url, name, is("video/"), is("audio/")));
        }
    }
    // Only a web address: it comes from outside, and anything else (such as
    // `javascript:`) could run something here.
    let source_url = source_url.filter(|url| markdown::is_safe(url));
    // The exact moment, for screen readers and scripts.
    let moment = date.to_rfc3339_opts(SecondsFormat::Secs, true);
    Ok(view! {
        <article
            id=(format!("entry-{id}"))
            class="entry"
            tabindex="0"
            hx-get=(href!(entry_id::edit::edit_entry, entry_id: id))
            hx-trigger="
                click[!window.getSelection().toString() && !target.closest('a, video, audio')],
                keyup[key=='Enter' && !target.closest('a, video, audio')]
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
            // The day, on the left: shown only on a day's first (newest)
            // entry, by CSS (see `day`), so a new entry arriving on top of
            // its day takes it over from the one below.
            <div class="entry-day">
                <span class="day-number">(day_number)</span>
                <span class="weekday">(weekday)</span>
            </div>
            <div class="entry-body">
                // Safe to insert as is: `to_html` escapes raw HTML and drops
                // unsafe links (see `markdown`).
                <div class="entry-content">(Unescaped::new_unchecked(markdown::to_html(content)))</div>
                // Map files (GPX, KML and KMZ) are shown in the page's map viewer,
                // images in its image viewer; other files open in a new tab, where they're
                // downloaded.
                if !tracks.is_empty() {
                    <ul class="entry-attachments">
                        for (url, map, name) in &tracks {
                            <li>
                                // A plain click shows the file in the page's map
                                // viewer instead (see `static_files/vendor/map.js`);
                                // with a modifier key, the link works as usual, and
                                // downloads the file.
                                <a
                                    href=(url)
                                    target="_blank"
                                    rel="noopener"
                                    data-name=(name)
                                    data-map=(map)
                                    hx-on:click="
                                        if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) {
                                            return;
                                        }
                                        event.preventDefault();
                                        showTrack(this.dataset.map, this.dataset.name);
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
                        for (url, thumbnail, name) in &images {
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
                                // The thumbnail, loaded only when scrolled into
                                // view; the viewer shows the image itself.
                                <img src=(thumbnail) alt=(name) loading="lazy" />
                            </a>
                        }
                    </div>
                }
                if !files.is_empty() {
                    <ul class="entry-attachments">
                        for (url, name, is_video, is_audio) in &files {
                            <li>
                                // The browser's own player, which gets only the
                                // start of the file until it's played. The link
                                // stays, to download it: the browser may not
                                // know the format.
                                if *is_video {
                                    <video
                                        src=(url)
                                        controls=""
                                        playsinline=""
                                        preload="metadata"
                                        aria-label=(name)
                                    ></video>
                                }
                                if *is_audio {
                                    <audio
                                        src=(url)
                                        controls=""
                                        preload="metadata"
                                        aria-label=(name)
                                    ></audio>
                                }
                                <a href=(url) target="_blank" rel="noopener">(name)</a>
                            </li>
                        }
                    </ul>
                }
            </div>
            // Last, after the attachments, so it closes the card.
            <div class="entry-meta">
                <span>
                    <time datetime=(moment)>(time)</time>
                    if let Some(source) = source {
                        ", via "
                        if let Some(url) = source_url {
                            <a class="entry-source" href=(url) target="_blank" rel="noopener">
                                (source)
                            </a>
                        } else {
                            (source)
                        }
                    }
                </span>
                <span class="entry-tags">
                    thread_label(thread: thread, replaces: None)
                    if let Some(location) = location {
                        location_link(location: location)
                    }
                </span>
            </div>
        </article>
    })
}

/// The globe after a card's thread label, for its entry's `location`: a
/// plain click shows the spot in the page's map viewer (see
/// `static_files/vendor/map.js`); with a modifier key, the link opens it on
/// OpenStreetMap's site, which is its address.
#[component]
pub async fn location_link(cx: &Cx, location: db::entry::Location) -> Result<impl View> {
    let (latitude, longitude) = (location.latitude(), location.longitude());
    let url = format!(
        "https://www.openstreetmap.org/?mlat={latitude}&mlon={longitude}#map=16/{latitude}/{longitude}"
    );
    let name = location.to_string();
    Ok(view! {
        <a
            class="entry-location"
            href=(url)
            target="_blank"
            rel="noopener"
            title=(&name)
            aria-label=(format!("Show {name} on a map"))
            data-latitude=(latitude.to_string())
            data-longitude=(longitude.to_string())
            data-name=(&name)
            hx-on:click="
                if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) {
                    return;
                }
                event.preventDefault();
                showLocation(
                    Number(this.dataset.latitude),
                    Number(this.dataset.longitude),
                    this.dataset.name,
                );
            "
        >
            (Unescaped::new_unchecked(GLOBE_ICON))
        </a>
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

/// Whether two days are in the same month (of the same year).
pub fn same_month(a: NaiveDate, b: NaiveDate) -> bool {
    (a.year(), a.month()) == (b.year(), b.month())
}

/// A month in the timeline: its name (see `DateFormatter::month`) followed
/// by its days. `day` is any day in it, for its id (`month-2026-08`).
#[component]
pub async fn month(
    cx: &Cx,
    day: NaiveDate,
    name: &str,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    Ok(view! {
        <section id=(day.format("month-%Y-%m").to_string()) class="month">
            <h2>(name)</h2>
            <div class="days">
                (child)
            </div>
        </section>
    })
}

/// A day's entries in the timeline, without a heading of its own: the first
/// entry shows the day (see `entry`). `day` is the day, in the configured
/// timezone, for its id (`day-2026-08-02`).
#[component]
pub async fn day(cx: &Cx, day: NaiveDate, #[default] child: Child<'_>) -> Result<impl View> {
    Ok(view! {
        <div id=(day.format("day-%Y-%m-%d").to_string()) class="day">
            (child)
        </div>
    })
}
