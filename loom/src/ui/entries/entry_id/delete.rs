//! Deleting an entry. This module maps to `/entries/{entry_id}/delete`.

use topcoat::{
    Error, Result,
    context::Cx,
    router::{
        HeaderName, HeaderValue, StatusCode,
        error::{internal_server_error, not_found},
        response::{IntoResponse, Response, response_headers},
        route,
    },
};

use super::entry_id;
use crate::{db, ui::database};

/// Deletes the entry, from the edit panel's confirmation popover. It
/// disappears from the timeline, so the page is reloaded (`HX-Refresh`), like
/// after saving.
#[route(POST)]
pub(in crate::ui) async fn delete_entry(cx: &Cx) -> Result<Response> {
    let id = *entry_id(cx)?;
    match db::entry::delete(database(cx), id).await {
        Ok(()) => {}
        Err(db::Error::EntryNotFound) => return Err(not_found().into()),
        Err(error) => {
            tracing::error!(?error, "Failed to delete the entry");
            return Err(internal_server_error(Error::msg("failed to delete the entry")).into());
        }
    }

    response_headers(cx).append(
        HeaderName::from_static("hx-refresh"),
        HeaderValue::from_static("true"),
    );
    StatusCode::NO_CONTENT.into_response(cx)
}
