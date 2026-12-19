//! Live timeline updates as server-sent events. This module maps to
//! `/events`.
//!
//! Each saved entry is sent as a `new-entry` event, carrying the rendered
//! entry and the entry id as the event id. When an entry starts a new day, a
//! `new-date` event with an empty day is sent before it, and when it also
//! starts a new month, a `new-month` event with an empty month before that.
//! A page showing only one thread asks for its entries only (`thread` in the
//! query); the others are skipped.
//!
//! An entry dated before the newest one the page shows (one dated by a
//! photo) doesn't belong at the top, so a `reload` event is sent instead,
//! and the page reloads.
//!
//! A new thread is sent as a `thread-added` event, carrying its option marked
//! for an out-of-band swap, so htmx adds it to every thread select.
//!
//! A renamed or recolored thread is sent as a `thread-changed` event,
//! carrying its label and its name, marked for out-of-band swaps, so htmx
//! updates the thread's labels on every card and its options in every thread
//! select.
//!
//! A deleted thread is sent as a `thread-deleted` event, which removes its
//! options from every thread select and, if its entries were moved, replaces
//! its labels with the other thread's, or else removes its cards.
//!
//! Thread events have no event id: the ids mark the last entry
//! sent, for resuming after a reconnect. A thread update sent while a browser
//! is disconnected is lost; the labels are right again on the next reload.

use chrono::{DateTime, NaiveDate, Utc};
use tokio::sync::{broadcast, mpsc};
use tokio_stream::{Stream, wrappers::ReceiverStream};
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::sse::{Event, KeepAlive, Sse, last_event_id},
        error::internal_server_error,
        query_params, route,
    },
    view::view,
};

use super::{
    components::{
        day, entry, month, same_month, thread_entries_removal, thread_label, thread_option,
        thread_option_name, thread_option_removal,
    },
    database,
    dates::DateFormatter,
    render,
};
use crate::db;

/// Every change the open event streams need to know about.
pub struct Updates(pub broadcast::Sender<Update>);

/// A change sent through `Updates`.
#[derive(Clone)]
pub enum Update {
    /// An entry was saved, in this thread, with these attachments.
    NewEntry(
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    ),
    /// A thread was added.
    ThreadAdded(db::thread::Model),
    /// A thread was renamed or recolored; it holds the thread as saved.
    ThreadChanged(db::thread::Model),
    /// The thread with this id was deleted, after moving its entries to
    /// `moved_to`, or with them if there's none.
    ThreadDeleted {
        id: i32,
        moved_to: Option<db::thread::Model>,
    },
}

#[query_params(error = bad_request)]
struct EventsQuery {
    /// The id of the last entry saved among those on the page (the highest).
    after: Option<i32>,
    /// The only thread whose entries to send, if the page shows only one.
    thread: Option<i32>,
}

#[route(GET)]
pub(super) async fn events(cx: &Cx) -> Result<Sse<impl Stream<Item = Result<Event>> + use<>>> {
    // The browser reconnects to the same address, so the query (and its
    // `thread`) is there on reconnects too.
    let query = query_params::<EventsQuery>(cx)?;

    // Where the browser left off: on a reconnect, the browser sends the id of
    // the last event it got; on the first connection, the page passes the
    // last entry saved among those it shows.
    let after = match last_event_id(cx).and_then(|id| id.parse().ok()) {
        Some(id) => Some(id),
        None => query.after,
    };

    // Subscribe before loading the missed entries, so an entry saved in
    // between isn't lost. It may arrive twice; `Progress` skips it.
    let mut updates = context::<Updates>(cx).0.subscribe();

    let mut progress = Progress {
        thread: query.thread,
        last_id: after,
        newest: None,
        last_day: None,
    };
    let mut missed = Vec::new();
    if let Some(id) = after {
        let loaded = match db::entry::newest_up_to(database(cx), id, query.thread).await {
            Ok(last) => db::entry::after(database(cx), id)
                .await
                .map(|missed| (last, missed)),
            Err(error) => Err(error),
        };
        match loaded {
            Ok((newest, entries)) => {
                if let Some(newest) = newest {
                    progress.last_day = Some(context::<DateFormatter>(cx).local_day(&newest.date));
                    progress.newest = Some(newest.date);
                }
                missed = entries;
            }
            Err(error) => {
                tracing::error!(?error, "Failed to load the entries");
                return Err(internal_server_error(Error::msg("failed to load the entries")).into());
            }
        }
    }

    // A task per connection sends the events; it ends when the browser
    // disconnects, since sending to the stream then fails.
    let (sender, receiver) = mpsc::channel(16);
    let cx = cx.clone();
    tokio::spawn(async move {
        for (entry, thread, attachments) in missed {
            if progress
                .send(&cx, &sender, entry, thread, attachments)
                .await
                .is_err()
            {
                return;
            }
        }
        loop {
            match updates.recv().await {
                Ok(Update::NewEntry(entry, thread, attachments)) => {
                    if progress
                        .send(&cx, &sender, entry, thread, attachments)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Update::ThreadAdded(thread)) => {
                    if send_new_thread(&cx, &sender, &thread).await.is_err() {
                        return;
                    }
                }
                Ok(Update::ThreadDeleted { id, moved_to }) => {
                    if send_deleted_thread(&cx, &sender, id, moved_to.as_ref())
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Update::ThreadChanged(thread)) => {
                    if send_thread(&cx, &sender, &thread).await.is_err() {
                        return;
                    }
                }
                // This connection fell behind and some updates were dropped.
                // Not handled for now.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });

    Ok(Sse::new(ReceiverStream::new(receiver)).keep_alive(KeepAlive::new()))
}

/// Sends a new thread as a `thread-added` event, with its option marked for
/// an out-of-band swap. Fails when the browser is gone.
async fn send_new_thread(
    cx: &Cx,
    sender: &mpsc::Sender<Result<Event>>,
    thread: &db::thread::Model,
) -> std::result::Result<(), ()> {
    let html = render(cx, view! { thread_option(thread: thread) }).await;
    sender
        .send(html.map(|html| Event::new().event("thread-added").data(html)))
        .await
        .map_err(|_| ())
}

/// Sends a deleted thread as a `thread-deleted` event: the removal of its
/// options, and either the thread its entries were moved to, as a label
/// replacing its labels, or the removal of its cards. Fails when the browser
/// is gone.
async fn send_deleted_thread(
    cx: &Cx,
    sender: &mpsc::Sender<Result<Event>>,
    id: i32,
    moved_to: Option<&db::thread::Model>,
) -> std::result::Result<(), ()> {
    let html = render(
        cx,
        view! {
            thread_option_removal(id: id)
            if let Some(to) = moved_to {
                thread_label(thread: to, replaces: Some(id))
            } else {
                thread_entries_removal(id: id)
            }
        },
    )
    .await;
    sender
        .send(html.map(|html| Event::new().event("thread-deleted").data(html)))
        .await
        .map_err(|_| ())
}

/// Sends a renamed or recolored thread as a `thread-changed` event, with its
/// label and its options' name marked for out-of-band swaps. Fails when the
/// browser is gone.
async fn send_thread(
    cx: &Cx,
    sender: &mpsc::Sender<Result<Event>>,
    thread: &db::thread::Model,
) -> std::result::Result<(), ()> {
    let html = render(
        cx,
        view! {
            thread_label(thread: thread, replaces: Some(thread.id))
            thread_option_name(thread: thread)
        },
    )
    .await;
    sender
        .send(html.map(|html| Event::new().event("thread-changed").data(html)))
        .await
        .map_err(|_| ())
}

/// How far one browser has got: what it has been sent so far.
struct Progress {
    /// The only thread whose entries are sent, if the page shows only one.
    thread: Option<i32>,
    /// The id of the last entry sent.
    last_id: Option<i32>,
    /// The date of the newest entry on the page: an entry dated before it
    /// doesn't belong at the top.
    newest: Option<DateTime<Utc>>,
    /// The day of the last entry sent.
    last_day: Option<NaiveDate>,
}

impl Progress {
    /// Sends `entry` (in `thread`, with `attachments`), preceded by a
    /// `new-date` event if it starts a new day, itself preceded by a
    /// `new-month` event if it also starts a new month. Skips it if it's
    /// already sent, or in a thread the page doesn't show, and sends a
    /// `reload` event instead if it's dated before the newest entry on the
    /// page. Fails when the browser is gone.
    async fn send(
        &mut self,
        cx: &Cx,
        sender: &mpsc::Sender<Result<Event>>,
        entry: db::entry::Model,
        thread: db::thread::Model,
        attachments: Vec<db::attachment::WithFile>,
    ) -> std::result::Result<(), ()> {
        if self.last_id.is_some_and(|last| entry.id <= last)
            || self.thread.is_some_and(|shown| entry.thread_id != shown)
        {
            return Ok(());
        }
        // Its place is somewhere down the page: the page reloads (it won't
        // need anything else from this stream, which ends with it).
        if self.newest.is_some_and(|newest| entry.date < newest) {
            let html = render(
                cx,
                view! { <span hx-on:htmx:load="location.reload()"></span> },
            )
            .await;
            return sender
                .send(html.map(|html| Event::new().event("reload").data(html)))
                .await
                .map_err(|_| ());
        }
        self.newest = Some(entry.date);

        let dates = context::<DateFormatter>(cx);
        let day = dates.local_day(&entry.date);
        if !self.last_day.is_some_and(|last| same_month(last, day)) {
            let name = dates.month(day);
            let html = render(cx, view! { month(day: day, name: &name) }).await;
            sender
                .send(html.map(|html| Event::new().event("new-month").data(html)))
                .await
                .map_err(|_| ())?;
        }
        if self.last_day != Some(day) {
            let html = render(cx, view! { day(day: day) }).await;
            sender
                .send(html.map(|html| Event::new().event("new-date").data(html)))
                .await
                .map_err(|_| ())?;
            self.last_day = Some(day);
        }

        // Taken out first: a method call inside `view!` would move `entry`
        // into it.
        let location = entry.location();
        let html = render(
            cx,
            view! {
                entry(
                    id: entry.id,
                    content: &entry.content,
                    date: &entry.date,
                    thread: &thread,
                    location: location,
                    attachments: &attachments,
                )
            },
        )
        .await;
        sender
            .send(html.map(|html| {
                Event::new()
                    .event("new-entry")
                    .id(entry.id.to_string())
                    .data(html)
            }))
            .await
            .map_err(|_| ())?;
        self.last_id = Some(entry.id);
        Ok(())
    }
}
