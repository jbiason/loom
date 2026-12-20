//! One entry sent through the API. This module maps to
//! `/v1/entries/{source}/{external_id}`, where `external_id` is the entry's
//! id in its source (such as a Day One entry's UUID).

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        HeaderMap, StatusCode,
        content::Json,
        module_param,
        response::{IntoResponse, Response},
        route,
    },
};
use tracing::error;

use super::source;
use crate::{
    api::{error_response, invalid},
    db::{
        self,
        entry::{Location, Origin},
    },
    updates::{Update, Updates},
};

module_param!(pub external_id: String else bad_request);

/// What `put_entry` takes.
#[derive(Deserialize)]
struct EntryBody {
    /// When it happened, in RFC 3339 (such as "2026-08-02T13:15:30Z").
    occurred_at: String,
    /// The thread's name; a thread that doesn't exist is created.
    thread: String,
    /// Markdown.
    content: String,
    /// The ids of uploads (see `attachments`); the full list, replacing
    /// what an entry sent before had.
    #[serde(default)]
    attachments: Vec<i32>,
    location: Option<LocationBody>,
    /// A link to the original.
    source_url: Option<String>,
}

#[derive(Deserialize)]
struct LocationBody {
    lat: f64,
    lon: f64,
}

/// What `put_entry` answers.
#[derive(Serialize)]
struct Saved {
    /// Loom's own id for the entry.
    id: i32,
}

/// Saves the entry: a new one (`201`), or a replacement for the one this
/// source sent before with the same id (`200`), which keeps its Loom id.
/// Either way, every open tab shows it right away.
///
/// A thread named like `thread` (ignoring case and surrounding spaces) is
/// used, or else created, with the color new threads start with.
///
/// Fields that make no sense are a `422`, naming the field: an empty
/// `content` or `thread`, an `occurred_at` that isn't RFC 3339, a
/// `location` off the map, or an attachment that doesn't exist or belongs
/// to another entry. Nothing is saved then (except a new thread).
#[route(PUT)]
pub(super) async fn put_entry(cx: &Cx, Json(body): Json<EntryBody>) -> Result<Response> {
    let source = source(cx)?;
    let external_id = external_id(cx)?;
    let Ok(date) = DateTime::parse_from_rfc3339(&body.occurred_at) else {
        return invalid(cx, "occurred_at", "expected an RFC 3339 date and time");
    };
    let location = match body.location {
        Some(LocationBody { lat, lon }) => match Location::new(lat, lon) {
            Ok(location) => Some(location),
            Err(error) => return invalid(cx, "location", &error.to_string()),
        },
        None => None,
    };

    let db = context::<DatabaseConnection>(cx);
    let updates = context::<Updates>(cx);
    let thread = match db::thread::find_or_add(db, &body.thread).await {
        Ok((thread, created)) => {
            if created {
                let _ = updates.0.send(Update::ThreadAdded(thread.clone()));
            }
            thread
        }
        Err(db::Error::EmptyThreadName) => {
            return invalid(cx, "thread", "the thread name is empty");
        }
        Err(error) => return failed(cx, &error),
    };

    let origin = Origin {
        source,
        external_id,
        url: body.source_url.as_deref(),
    };
    let saved = db::entry::put(
        db,
        &origin,
        &body.content,
        thread.id,
        date.with_timezone(&Utc),
        location,
        &body.attachments,
    )
    .await;
    let ((entry, thread, attachments), created) = match saved {
        Ok(saved) => saved,
        Err(db::Error::EmptyEntry) => {
            return invalid(
                cx,
                "content",
                "the content is empty, and there are no attachments",
            );
        }
        Err(db::Error::AttachmentNotFound) => {
            return invalid(
                cx,
                "attachments",
                "an attachment doesn't exist, or belongs to another entry",
            );
        }
        Err(error) => return failed(cx, &error),
    };

    let id = entry.id;
    let (status, update) = if created {
        (
            StatusCode::CREATED,
            Update::NewEntry(entry, thread, attachments),
        )
    } else {
        (
            StatusCode::OK,
            Update::EntryChanged(entry, thread, attachments),
        )
    };
    let _ = updates.0.send(update);
    (status, HeaderMap::new(), Json(Saved { id })).into_response(cx)
}

/// Deletes the entry this source sent with this id (`204`), and its card in
/// every open tab; `404` if there's none.
#[route(DELETE)]
pub(super) async fn delete_entry(cx: &Cx) -> Result<Response> {
    let db = context::<DatabaseConnection>(cx);
    match db::entry::delete_external(db, source(cx)?, external_id(cx)?).await {
        Ok(id) => {
            let _ = context::<Updates>(cx).0.send(Update::EntryDeleted(id));
            StatusCode::NO_CONTENT.into_response(cx)
        }
        Err(db::Error::EntryNotFound) => {
            error_response(cx, StatusCode::NOT_FOUND, "the entry doesn't exist")
        }
        Err(error) => failed(cx, &error),
    }
}

/// A `500` for a database failure, logged.
fn failed(cx: &Cx, error: &db::Error) -> Result<Response> {
    error!(?error, "Failed to save an entry sent through the API");
    error_response(cx, StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
}
