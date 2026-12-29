//! The search: the knots with some words in their text. This module maps to
//! `/search`.

use chrono::{DateTime, Utc};
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        error::{internal_server_error, see_other},
        href, page,
    },
    view::{View, view},
};

use super::{
    JournalPage, Title,
    components::{PART_SIZE, timeline_part},
    database,
    dates::DateFormatter,
    home, journal, load_threads, searched, shown_thread, tabs,
};
use crate::db;

/// The entries with all the words searched for (see `db::entry::search`),
/// from all threads or only one (see `shown_thread`), like in the timeline,
/// after a line saying how many there are. Older ones load as it scrolls, also
/// like in the timeline (see `timeline_part`).
///
/// Without any words, it goes to the timeline, still with only the shown
/// thread: emptying the box and sending it clears the search.
///
/// Like "On this day", it doesn't listen for updates: changes show after a
/// reload.
#[page(with(Title("Loom: Search")), with(JournalPage))]
pub(super) async fn search(cx: &Cx) -> Result<impl View> {
    let threads = load_threads(cx).await?;
    let shown = shown_thread(cx, &threads)?;
    let text = searched(cx)?;
    if text.is_empty() {
        let mut url = href!(home).resolve(cx);
        if let Some(id) = shown {
            url.push_str(&format!("?thread={id}"));
        }
        return Err(see_other(url).into());
    }
    let results = load(cx, text, shown, None).await?;
    let thread = threads
        .iter()
        .find(|thread| shown == Some(thread.id))
        .map(|thread| thread.name.as_str());
    let summary = summary(results.found, thread);

    Ok(view! {
        journal(
            threads: &threads,
            shown: shown,
            tabs(current: None, thread: shown)
            <p class="search-summary">(summary)</p>
            timeline_part(
                entries: &results.entries,
                thread: shown,
                text: text,
                older: results.older,
            )
        )
    })
}

/// A part of what a search found.
pub(super) struct Results {
    /// How many entries it found, in all the parts.
    found: usize,

    /// This part's entries, newest first.
    pub(super) entries: Vec<db::entry::Saved>,

    /// Where the next part ends (this part's start), if there's one.
    pub(super) older: Option<DateTime<Utc>>,
}

/// Searches for the entries with the words in `text`, in all threads or only
/// the thread `thread`, and loads a part of them: the newest before `before`
/// (or the newest of all, if `None`), as `part` splits them.
///
/// Each part searches again, so nothing has to be kept between requests.
pub(super) async fn load(
    cx: &Cx,
    text: &str,
    thread: Option<i32>,
    before: Option<DateTime<Utc>>,
) -> Result<Results> {
    let db = database(cx);
    let loaded = async {
        let found = db::entry::search(db, text, thread).await?;
        let (ids, older) = part(&found, before, context::<DateFormatter>(cx));
        Ok::<_, db::Error>(Results {
            found: found.len(),
            entries: db::entry::with_ids(db, &ids).await?,
            older,
        })
    };
    loaded.await.map_err(|error| {
        tracing::error!(?error, "Failed to search the entries");
        internal_server_error(Error::msg("failed to search the entries")).into()
    })
}

/// The ids of a part of the entries `found` (ids and dates, newest first): at
/// least `PART_SIZE` of those before `before`, from the start of a month, so a
/// month is never split between two parts. Also gives where the next part ends
/// (this part's start), if there are older ones.
fn part(
    found: &[(i32, DateTime<Utc>)],
    before: Option<DateTime<Utc>>,
    dates: &DateFormatter,
) -> (Vec<i32>, Option<DateTime<Utc>>) {
    let first = before.map_or(0, |before| {
        found.partition_point(|(_, date)| *date >= before)
    });
    let found = &found[first..];
    // From the start of the month of the `PART_SIZE`th entry, or all that's
    // left if there are fewer.
    let start = found
        .get(PART_SIZE as usize - 1)
        .map(|(_, date)| dates.month_start(date).unwrap_or(*date));
    let end = start.map_or(found.len(), |start| {
        found.partition_point(|(_, date)| *date >= start)
    });
    let ids = found[..end].iter().map(|(id, _)| *id).collect();
    (ids, start.filter(|_| end < found.len()))
}

/// The line saying how many entries were `found`, in the thread named
/// `thread` if only one is shown.
fn summary(found: usize, thread: Option<&str>) -> String {
    let mut summary = match found {
        0 => "No knots found".to_owned(),
        1 => "1 knot".to_owned(),
        _ => format!("{found} knots"),
    };
    if let Some(thread) = thread {
        summary.push_str(&format!(" in {thread}"));
    }
    summary
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::{part, summary};
    use crate::{config::DisplayConfig, ui::dates::DateFormatter};

    /// A time, from RFC 3339.
    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn parts_never_split_a_month() {
        let dates = DateFormatter::try_from(DisplayConfig {
            timezone: "America/Sao_Paulo".to_owned(),
            ..DisplayConfig::default()
        })
        .unwrap();
        // 40 in December, 20 in November (the last at the very start of it,
        // in the timezone), and 5 in October (the first right before that).
        let mut found = Vec::new();
        for (count, date) in [
            (40, "2026-12-15T12:00:00Z"),
            (19, "2026-11-15T12:00:00Z"),
            (1, "2026-11-01T03:00:00Z"),
            (1, "2026-11-01T02:59:59Z"),
            (4, "2026-10-15T12:00:00Z"),
        ] {
            for _ in 0..count {
                found.push((i32::try_from(found.len()).unwrap(), time(date)));
            }
        }

        // The 50th is in November, so all of November comes with it.
        let (ids, older) = part(&found, None, &dates);
        assert_eq!(ids, (0..60).collect::<Vec<_>>());
        assert_eq!(older, Some(time("2026-11-01T03:00:00Z")));
        // The rest, with nothing after it.
        let (ids, older) = part(&found, older, &dates);
        assert_eq!(ids, (60..65).collect::<Vec<_>>());
        assert_eq!(older, None);

        // Exactly a whole part.
        let (ids, older) = part(&found[..50], None, &dates);
        assert_eq!((ids.len(), older), (50, None));
        assert_eq!(part(&[], None, &dates), (Vec::new(), None));
    }

    #[test]
    fn summaries() {
        for (found, thread, expected) in [
            (0, None, "No knots found"),
            (0, Some("Games"), "No knots found in Games"),
            (1, None, "1 knot"),
            (1318, Some("Games"), "1318 knots in Games"),
        ] {
            assert_eq!(summary(found, thread), expected);
        }
    }
}
