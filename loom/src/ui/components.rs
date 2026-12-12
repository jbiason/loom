//! Reusable pieces of the web interface.

use topcoat::{
    Error, Result,
    context::Cx,
    router::error::internal_server_error,
    view::{Child, View, component, view},
};

use super::database;
use crate::db;

/// All entries, grouped by day, newest first.
#[component]
pub async fn timeline(cx: &Cx) -> Result<impl View> {
    let entries = match db::entry::list(database(cx)).await {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("Failed to load the entries: {error:?}");
            return Err(internal_server_error(Error::msg("failed to load the entries")).into());
        }
    };

    // Group the entries by day (in UTC). They come newest first, so each
    // day's entries are next to each other.
    let mut days: Vec<(String, Vec<db::entry::Model>)> = Vec::new();
    for entry in entries {
        let date = entry.date.date_naive().to_string();
        match days.last_mut() {
            Some((last, entries)) if *last == date => entries.push(entry),
            _ => days.push((date, vec![entry])),
        }
    }

    Ok(view! {
        <div id="timeline">
            for (date, entries) in &days {
                day(
                    date: date,
                    for item in entries {
                        entry(content: &item.content)
                    }
                )
            }
        </div>
    })
}

/// A single journal entry.
#[component]
pub async fn entry(cx: &Cx, content: &str) -> Result<impl View> {
    Ok(view! {
        <div class="entry">
            (content)
        </div>
    })
}

/// A day in the timeline: the date followed by that day's entries.
#[component]
pub async fn day(cx: &Cx, date: &str, #[default] child: Child<'_>) -> Result<impl View> {
    Ok(view! {
        <section class="day">
            <h2>(date)</h2>
            (child)
        </section>
    })
}
