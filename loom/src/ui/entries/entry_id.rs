//! A single entry. This module maps to `/entries/{entry_id}`; `edit` serves
//! its edit form, and `delete` deletes it.

pub(in crate::ui) mod delete;
pub(in crate::ui) mod edit;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        HeaderName, HeaderValue, StatusCode,
        content::Form,
        error::{bad_request, internal_server_error, not_found},
        module_param,
        response::{IntoResponse, Response, response_headers},
        route,
    },
};

use crate::{
    db,
    ui::{attachments::attachment_ids, database, dates::DateFormatter},
};

module_param!(pub entry_id: i32 else bad_request);

/// Saves the edit form: the entry's date, thread, content, location and
/// attachments. Without a `location` field, the entry's location is
/// removed (see `edit`).
///
/// The entry may now belong to another day or thread, so the page is
/// reloaded (`HX-Refresh`) instead of updating its parts.
#[route(POST)]
pub(in crate::ui) async fn update_entry(
    cx: &Cx,
    Form(fields): Form<Vec<(String, String)>>,
) -> Result<Response> {
    let id = *entry_id(cx)?;
    let field = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    };
    let (Some(content), Some(thread), Some(date)) =
        (field("content"), field("thread"), field("date"))
    else {
        return Err(bad_request("missing `content`, `thread` or `date` field").into());
    };
    let Ok(thread) = thread.parse() else {
        return Err(bad_request("invalid `thread` field").into());
    };

    let entry = match db::entry::get(database(cx), id).await {
        Ok(Some(entry)) => entry,
        Ok(None) => return Err(not_found().into()),
        Err(error) => {
            tracing::error!(?error, "Failed to load the entry");
            return Err(internal_server_error(Error::msg("failed to load the entry")).into());
        }
    };
    // The input has no seconds: if the date wasn't changed, the stored one
    // (with its seconds) is kept, so entries saved in the same minute stay in
    // order.
    let dates = context::<DateFormatter>(cx);
    let date = if date == dates.input_value(&entry.date) {
        entry.date
    } else {
        match dates.parse_input(date) {
            Some(date) => date,
            None => return Err(bad_request("invalid date or time").into()),
        }
    };

    let attachments = attachment_ids(&fields)?;
    let location = match field("location") {
        Some(text) => match parse_location(text) {
            Ok(location) => Some(location),
            Err(error) => return Err(bad_request(error.to_string()).into()),
        },
        None => None,
    };

    match db::entry::update(
        database(cx),
        id,
        content,
        thread,
        date,
        location,
        &attachments,
    )
    .await
    {
        Ok(_) => {}
        Err(db::Error::EntryNotFound) => return Err(not_found().into()),
        Err(
            error @ (db::Error::EmptyEntry
            | db::Error::ThreadNotFound
            | db::Error::AttachmentNotFound
            | db::Error::InvalidLocation),
        ) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            tracing::error!(?error, "Failed to save the entry");
            return Err(internal_server_error(Error::msg("failed to save the entry")).into());
        }
    }

    response_headers(cx).append(
        HeaderName::from_static("hx-refresh"),
        HeaderValue::from_static("true"),
    );
    StatusCode::NO_CONTENT.into_response(cx)
}

/// A location written as "latitude, longitude" (as the edit form shows
/// it): two numbers, separated by a comma, spaces, or both.
fn parse_location(text: &str) -> Result<db::entry::Location, db::Error> {
    let mut numbers = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(str::parse::<f64>);
    match (numbers.next(), numbers.next(), numbers.next()) {
        (Some(Ok(latitude)), Some(Ok(longitude)), None) => {
            db::entry::Location::new(latitude, longitude)
        }
        _ => Err(db::Error::InvalidLocation),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_location;

    #[test]
    fn locations() {
        for text in [
            "-30.0346, -51.2177",
            "-30.0346,-51.2177",
            "-30.0346 -51.2177",
            "  -30.0346 ,  -51.2177  ",
        ] {
            let location = parse_location(text).unwrap();
            assert_eq!(
                (location.latitude(), location.longitude()),
                (-30.0346, -51.2177)
            );
        }
        for text in [
            "",
            "-30.0346",
            "-30.0346, -51.2177, 10",
            "north, west",
            "91, 0",
        ] {
            assert!(parse_location(text).is_err(), "{text:?}");
        }
    }
}
