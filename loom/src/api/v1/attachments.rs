//! Uploading files. This module maps to `/v1/attachments`.

use sea_orm::DatabaseConnection;
use serde::Serialize;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        Body, HeaderMap, Next, StatusCode,
        content::Json,
        layer, query_params,
        request::{Bytes, headers},
        response::{IntoResponse, Response},
        route,
    },
};

use super::LocationBody;
use crate::{api::error_response, photo, storage::Storage, upload};

#[query_params(error = bad_request)]
struct UploadQuery {
    /// The file's name, shown on its bead; "file" if none.
    name: Option<String>,
}

/// What `add_attachment` answers.
#[derive(Serialize)]
struct Uploaded {
    /// What to list in an entry's `attachments` to attach it.
    id: i32,
    sha256: String,

    /// The type it's stored with: the one sent, or, for content stored
    /// before, the one it was first uploaded with.
    content_type: String,

    /// Where it was taken, if it's a photo that says it. Loom doesn't use it by
    /// itself: whoever sends the entry may give it that location.
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<LocationBody>,
}

/// Limits how large an upload can be (see `upload::with_limit`).
#[layer]
async fn limit_uploads(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    upload::with_limit(cx, body, next).await
}

/// Stores the request's body as a file (see `upload::add`), of the type in
/// its `Content-Type`, named by the `name` query parameter, and answers
/// with the new attachment (`201`). It belongs to no entry until one is sent
/// with its id; unattached uploads are deleted after a day.
///
/// An empty body is a `400`, one over the limit (`upload::Limit`) a `413`.
#[route(POST)]
pub(super) async fn add_attachment(cx: &Cx, content: Bytes) -> Result<Response> {
    let name = query_params::<UploadQuery>(cx)?.name.clone();
    let content_type = headers(cx)
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    let added = upload::add(
        context::<DatabaseConnection>(cx),
        context::<Storage>(cx),
        name.as_deref(),
        content_type.as_deref(),
        content.clone(),
    )
    .await;
    let (attachment, file) = match added {
        Ok(added) => added,
        Err(upload::Error::Empty) => {
            return error_response(cx, StatusCode::BAD_REQUEST, "the file is empty");
        }
        Err(error) => {
            return error_response(cx, StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
        }
    };
    let location = if file.content_type.starts_with("image/") {
        photo::read(&content).location
    } else {
        None
    };
    (
        StatusCode::CREATED,
        HeaderMap::new(),
        Json(Uploaded {
            id: attachment.id,
            sha256: file.sha256,
            content_type: file.content_type,
            location: location.map(|location| LocationBody {
                lat: location.latitude(),
                lon: location.longitude(),
            }),
        }),
    )
        .into_response(cx)
}
