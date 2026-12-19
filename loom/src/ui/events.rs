//! Live timeline updates as server-sent events. This module maps to
//! `/events`.
//!
//! Each saved entry is sent as a `new-entry` event, carrying the rendered
//! entry and the entry id as the event id. When an entry starts a new day, a
//! `new-date` event with an empty day is sent before it, and when it also
//! starts a new month, a `new-month` event with an empty month before that.
//!
//! A renamed or recolored thread is sent as a `thread-update` event, carrying
//! its label marked for an out-of-band swap, so htmx updates the thread's
//! labels on every card. It has no event id: the ids mark the last entry
//! sent, for resuming after a reconnect. A thread update sent while a browser
//! is disconnected is lost; the labels are right again on the next reload.

use chrono::NaiveDate;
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
    components::{day, entry, month, same_month, thread_label},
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
    /// A thread was renamed or recolored; it holds the thread as saved.
    ThreadChanged(db::thread::Model),
}

#[query_params(error = bad_request)]
struct EventsQuery {
    /// The id of the newest entry on the page.
    after: Option<i32>,
}

#[route(GET)]
pub(super) async fn events(cx: &Cx) -> Result<Sse<impl Stream<Item = Result<Event>> + use<>>> {
    // Where the browser left off: on a reconnect, the browser sends the id of
    // the last event it got; on the first connection, the page passes the
    // newest entry it shows.
    let after = match last_event_id(cx).and_then(|id| id.parse().ok()) {
        Some(id) => Some(id),
        None => query_params::<EventsQuery>(cx)?.after,
    };

    // Subscribe before loading the missed entries, so an entry saved in
    // between isn't lost. It may arrive twice; `Progress` skips it.
    let mut updates = context::<Updates>(cx).0.subscribe();

    let mut progress = Progress {
        last_id: after,
        last_day: None,
    };
    let mut missed = Vec::new();
    if let Some(id) = after {
        let loaded = match db::entry::get(database(cx), id).await {
            Ok(last) => db::entry::after(database(cx), id)
                .await
                .map(|missed| (last, missed)),
            Err(error) => Err(error),
        };
        match loaded {
            Ok((last, entries)) => {
                progress.last_day =
                    last.map(|entry| context::<DateFormatter>(cx).local_day(&entry.date));
                missed = entries;
            }
            Err(error) => {
                eprintln!("Failed to load the entries: {error:?}");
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

/// Sends a renamed or recolored thread as a `thread-update` event, with its
/// label marked for an out-of-band swap. Fails when the browser is gone.
async fn send_thread(
    cx: &Cx,
    sender: &mpsc::Sender<Result<Event>>,
    thread: &db::thread::Model,
) -> std::result::Result<(), ()> {
    let html = render(cx, view! { thread_label(thread: thread, oob: true) }).await;
    sender
        .send(html.map(|html| Event::new().event("thread-update").data(html)))
        .await
        .map_err(|_| ())
}

/// How far one browser has got: what it has been sent so far.
struct Progress {
    /// The id of the last entry sent.
    last_id: Option<i32>,
    /// The day of the last entry sent.
    last_day: Option<NaiveDate>,
}

impl Progress {
    /// Sends `entry` (in `thread`, with `attachments`), preceded by a
    /// `new-date` event if it starts a new day, itself preceded by a
    /// `new-month` event if it also starts a new month. Fails when the
    /// browser is gone.
    async fn send(
        &mut self,
        cx: &Cx,
        sender: &mpsc::Sender<Result<Event>>,
        entry: db::entry::Model,
        thread: db::thread::Model,
        attachments: Vec<db::attachment::WithFile>,
    ) -> std::result::Result<(), ()> {
        if self.last_id.is_some_and(|last| entry.id <= last) {
            return Ok(());
        }

        let dates = context::<DateFormatter>(cx);
        let day = dates.local_day(&entry.date);
        if !self.last_day.is_some_and(|last| same_month(last, day)) {
            let name = dates.month(day);
            let html = render(cx, view! { month(name: &name) }).await;
            sender
                .send(html.map(|html| Event::new().event("new-month").data(html)))
                .await
                .map_err(|_| ())?;
        }
        if self.last_day != Some(day) {
            let html = render(cx, view! { day() }).await;
            sender
                .send(html.map(|html| Event::new().event("new-date").data(html)))
                .await
                .map_err(|_| ())?;
            self.last_day = Some(day);
        }

        let html = render(
            cx,
            view! {
                entry(
                    id: entry.id,
                    content: &entry.content,
                    date: &entry.date,
                    thread: &thread,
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
