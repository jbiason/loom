//! Live timeline updates as server-sent events. This module maps to
//! `/events`.
//!
//! Each saved entry is sent as a `new-entry` event, carrying the rendered
//! entry and the entry id as the event id. When an entry starts a new day, a
//! `new-date` event with an empty day section is sent before it.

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
    components::{day, entry},
    database,
    dates::DateFormatter,
    render,
};
use crate::db;

/// Every entry saved, for the open event streams to pick up.
pub struct NewEntries(pub broadcast::Sender<(db::entry::Model, db::thread::Model)>);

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
    let mut new_entries = context::<NewEntries>(cx).0.subscribe();

    let mut progress = Progress {
        last_id: after,
        last_date: None,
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
                progress.last_date =
                    last.map(|entry| context::<DateFormatter>(cx).day(&entry.date));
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
        for (entry, thread) in missed {
            if progress.send(&cx, &sender, entry, thread).await.is_err() {
                return;
            }
        }
        loop {
            match new_entries.recv().await {
                Ok((entry, thread)) => {
                    if progress.send(&cx, &sender, entry, thread).await.is_err() {
                        return;
                    }
                }
                // This connection fell behind and some entries were dropped.
                // Not handled for now.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });

    Ok(Sse::new(ReceiverStream::new(receiver)).keep_alive(KeepAlive::new()))
}

/// How far one browser has got: what it has been sent so far.
struct Progress {
    /// The id of the last entry sent.
    last_id: Option<i32>,
    /// The day of the last entry sent.
    last_date: Option<String>,
}

impl Progress {
    /// Sends `entry` (in `thread`), preceded by a `new-date` event if it
    /// starts a new day. Fails when the browser is gone.
    async fn send(
        &mut self,
        cx: &Cx,
        sender: &mpsc::Sender<Result<Event>>,
        entry: db::entry::Model,
        thread: db::thread::Model,
    ) -> std::result::Result<(), ()> {
        if self.last_id.is_some_and(|last| entry.id <= last) {
            return Ok(());
        }

        let date = context::<DateFormatter>(cx).day(&entry.date);
        if self.last_date.as_ref() != Some(&date) {
            let shown = date.clone();
            let html = render(cx, view! { day(date: &shown) }).await;
            sender
                .send(html.map(|html| Event::new().event("new-date").data(html)))
                .await
                .map_err(|_| ())?;
            self.last_date = Some(date);
        }

        let html = render(
            cx,
            view! {
                entry(id: entry.id, content: &entry.content, date: &entry.date, thread: &thread)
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
