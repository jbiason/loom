//! The "On this day" tab: entries from today's day and month in earlier
//! years. This module maps to `/on-this-day`.

use chrono::{Datelike, NaiveDate};
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{error::internal_server_error, page, segment},
    view::{View, view},
};

use super::{
    JournalPage, Tab, Title,
    components::{day, entry, month},
    database,
    dates::DateFormatter,
    journal, load_threads, shown_thread,
    sources::Sources,
    tabs,
};
use crate::db;

segment!(rename: "on-this-day");

/// Today's day and month in every earlier year, from the oldest entry's year,
/// newest first: a heading per year (the year and how long ago it was) followed by
/// its entries, from all threads or only one (see `shown_thread`). Unlike in
/// the timeline, a year's entries go from oldest to newest, so the day reads
/// as it happened. A February 29 only matches February 29.
///
/// It doesn't listen for updates: new entries happen today, never in an
/// earlier year. Changes to threads show after a reload.
#[page(with(Title("Loom: On this day")), with(JournalPage))]
pub(super) async fn on_this_day(cx: &Cx) -> Result<impl View> {
    let threads = load_threads(cx).await?;
    let shown = shown_thread(cx, &threads)?;
    let entries = match load(cx, shown).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::error!(?error, "Failed to load the entries");
            return Err(internal_server_error(Error::msg("failed to load the entries")).into());
        }
    };

    // Group the entries by year. They come newest first, so each year's
    // entries are next to each other.
    type Row = (
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    );
    let dates = context::<DateFormatter>(cx);
    let this_year = dates.today().year();
    // Each year's day, and its entries.
    let mut years: Vec<(NaiveDate, Vec<Row>)> = Vec::new();
    for row in entries {
        let day = dates.local_day(&row.0.date);
        match years.last_mut() {
            Some((last, entries)) if last.year() == day.year() => entries.push(row),
            _ => years.push((day, vec![row])),
        }
    }
    let years: Vec<(NaiveDate, String, Vec<Row>)> = years
        .into_iter()
        .map(|(day, mut entries)| {
            // The years stay newest first, but each day starts in its morning.
            entries.reverse();
            let year = day.year();
            let ago = this_year - year;
            let ago = if ago == 1 {
                "1 year ago".to_owned()
            } else {
                format!("{ago} years ago")
            };
            (day, format!("{year} · {ago}"), entries)
        })
        .collect();

    let sources = Sources::load(cx).await;
    Ok(view! {
        journal(
            threads: &threads,
            shown: shown,
            tabs(current: Some(Tab::OnThisDay), thread: shown)
            if years.is_empty() {
                <div class="empty-tapestry">
                    <h2>"Nothing on this day in earlier years."</h2>
                </div>
            }
            // Each year is a single day, so it has a single day group.
            for (day, name, entries) in &years {
                month(
                    day: *day,
                    name: name,
                    day(
                        day: *day,
                        for (item, thread, attachments) in entries {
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
                )
            }
        )
    })
}

/// The entries from today's day and month in earlier years, all of them or
/// only the thread `thread`'s, newest first.
async fn load(
    cx: &Cx,
    thread: Option<i32>,
) -> Result<
    Vec<(
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    )>,
    db::Error,
> {
    let Some(oldest) = db::entry::oldest_date(database(cx)).await? else {
        return Ok(Vec::new());
    };
    let dates = context::<DateFormatter>(cx);
    let today = dates.today();
    let ranges: Vec<_> = (dates.local_day(&oldest).year()..today.year())
        .filter_map(|year| dates.day_range(today.with_year(year)?))
        .collect();
    db::entry::within(database(cx), &ranges, thread).await
}
