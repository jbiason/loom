//! Deleting an entry. This module maps to `/entries/{entry_id}/delete`.

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        StatusCode,
        error::{internal_server_error, not_found},
        response::{IntoResponse, Response},
        route,
    },
};

use super::entry_id;
use crate::{
    db,
    ui::{
        database,
        events::{Update, Updates},
    },
};

/// Deletes the entry, from the edit panel's confirmation popover. Its card
/// is removed through the event stream, in every tab.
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

    // Fails only when no event stream is open, which is fine.
    let _ = context::<Updates>(cx).0.send(Update::EntryDeleted(id));

    StatusCode::NO_CONTENT.into_response(cx)
}
