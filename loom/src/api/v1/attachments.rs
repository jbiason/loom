//! Uploading files. This module maps to `/v1/attachments`.

use sea_orm::DatabaseConnection;
use serde::Serialize;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        BodyLimit, HeaderMap, StatusCode,
        content::Json,
        query_params,
        request::{Bytes, headers},
        response::{IntoResponse, Response},
        route,
    },
};

use crate::{
    api::error_response,
    storage::Storage,
    upload::{self, MAX_UPLOAD},
};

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
}

/// Stores the request's body as a file (see `upload::add`), of the type in
/// its `Content-Type`, named by the `name` query parameter, and answers
/// with the new attachment (`201`). It belongs to no entry until one is sent
/// with its id; unattached uploads are deleted after a day.
///
/// An empty body is a `400`, one larger than `MAX_UPLOAD` a `413`.
#[route(POST, with(BodyLimit::max(MAX_UPLOAD)))]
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
        content,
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
    (
        StatusCode::CREATED,
        HeaderMap::new(),
        Json(Uploaded {
            id: attachment.id,
            sha256: file.sha256,
            content_type: file.content_type,
        }),
    )
        .into_response(cx)
}
