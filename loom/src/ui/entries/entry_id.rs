//! A single entry. This module maps to `/entries/{entry_id}`; `edit` serves
//! its edit form, and `delete` deletes it.

pub(in crate::ui) mod delete;
pub(in crate::ui) mod edit;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        StatusCode,
        content::Form,
        error::{bad_request, internal_server_error, not_found},
        module_param,
        response::{IntoResponse, Response},
        route,
    },
};

use crate::{
    db,
    ui::{
        attachments::attachment_ids,
        database,
        dates::DateFormatter,
        events::{Update, Updates},
    },
};

module_param!(pub entry_id: i32 else bad_request);

/// Saves the edit form: the entry's date, thread, content, location and
/// attachments. Without a `location` field, the entry's location is
/// removed (see `edit`).
///
/// The entry may now belong to another day or thread, so its card is sent
/// again through the event stream (`entry-changed`), in every tab, which
/// places it where it now belongs.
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
        Some(text) => match text.parse::<db::entry::Location>() {
            Ok(location) => Some(location),
            Err(error) => return Err(bad_request(error.to_string()).into()),
        },
        None => None,
    };

    let saved = match db::entry::update(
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
        Ok(saved) => saved,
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
    };
    // The card changes through the event stream, in every tab; fails only
    // when no stream is open, which is fine.
    let (entry, thread, attachments) = saved;
    let _ = context::<Updates>(cx)
        .0
        .send(Update::EntryChanged(entry, thread, attachments));

    StatusCode::NO_CONTENT.into_response(cx)
}
