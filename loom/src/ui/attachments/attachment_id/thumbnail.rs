//! The thumbnail of an image attachment, for the cards' tiles. This module
//! maps to `/attachments/{attachment_id}/thumbnail`.

use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        error::not_found,
        response::{IntoResponse, Response},
        route,
    },
};

use super::{file_headers, find, read, read_path};
use crate::{
    storage::Storage,
    thumbnail,
    ui::attachments::{IMAGE_TYPES, add_thumbnail},
};

/// The image attachment's thumbnail (see `thumbnail`), sent like the
/// attachment (see `download_attachment`) and kept by the browser the same
/// way.
///
/// A thumbnail is made when an image is uploaded; one that's missing (an
/// image uploaded before thumbnails existed, or a failure then) is made
/// here. When there's none (a GIF or AVIF image, which get none, or an image
/// that can't be read), the image itself is sent, so the tile always shows
/// something. An attachment that isn't an image is "not found".
#[route(GET)]
pub(in crate::ui) async fn attachment_thumbnail(cx: &Cx) -> Result<Response> {
    let (attachment, file) = find(cx).await?;
    let content_type = file.content_type.as_str();
    if !IMAGE_TYPES.contains(&content_type) {
        return Err(not_found().into());
    }

    let storage = context::<Storage>(cx);
    // The image, once it's been read to make its thumbnail.
    let mut original = None;
    if thumbnail::TYPES.contains(&content_type) {
        let mut kind = storage.find_thumbnail(&file.sha256).await;
        if kind.is_none() {
            // A thumbnail is added like a file: no sweep may remove the
            // image meanwhile (and leave its thumbnail behind).
            let _adding = storage.lock_for_adding().await;
            let content = read(cx, &file.sha256).await?;
            add_thumbnail(storage, &file.sha256, content.clone()).await;
            kind = storage.find_thumbnail(&file.sha256).await;
            original = Some(content);
        }
        if let Some(kind) = kind {
            let path = storage.thumbnail_path(&file.sha256, kind);
            let content = read_path(&path, &file.sha256).await?;
            let headers = file_headers(kind.content_type(), true, &attachment.name);
            return (headers, content).into_response(cx);
        }
    }

    let content = match original {
        Some(content) => content,
        None => read(cx, &file.sha256).await?,
    };
    let headers = file_headers(content_type, true, &attachment.name);
    (headers, content).into_response(cx)
}
