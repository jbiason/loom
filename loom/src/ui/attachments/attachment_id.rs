//! A single attachment. This module maps to `/attachments/{attachment_id}`.

use std::{fmt::Write as _, io};

use tokio::fs;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        HeaderMap, HeaderName, HeaderValue,
        error::{internal_server_error, not_found},
        module_param,
        response::{IntoResponse, Response},
        route,
    },
};

use super::IMAGE_TYPES;
use crate::{db, storage::Storage, ui::database};

module_param!(pub attachment_id: i32 else bad_request);

/// The attachment's file, under the name it was uploaded with.
///
/// Anything can be uploaded, including HTML and SVG, which can run scripts
/// as Loom if a browser opens them from Loom's address. So every file is sent
/// with a `sandbox` content security policy (no scripts, even when opened
/// directly) and `nosniff` (the browser doesn't guess another type), and only
/// the image types in `IMAGE_TYPES` are shown in the browser; anything else
/// is downloaded.
///
/// An attachment never changes, so the browser may keep it.
#[route(GET)]
pub(in crate::ui) async fn download_attachment(cx: &Cx) -> Result<Response> {
    let id = *attachment_id(cx)?;
    let (attachment, file) = match db::attachment::get(database(cx), id).await {
        Ok(Some(found)) => found,
        Ok(None) => return Err(not_found().into()),
        Err(error) => {
            tracing::error!(?error, "Failed to load the attachment");
            return Err(internal_server_error(Error::msg("failed to load the attachment")).into());
        }
    };
    let content = match fs::read(context::<Storage>(cx).path(&file.sha256)).await {
        Ok(content) => content,
        Err(error) => {
            tracing::error!(?error, sha256 = %file.sha256, "Failed to read the file");
            if error.kind() == io::ErrorKind::NotFound {
                return Err(not_found().into());
            }
            return Err(internal_server_error(Error::msg("failed to read the file")).into());
        }
    };

    let shown = IMAGE_TYPES.contains(&file.content_type.as_str());
    let disposition = if shown { "inline" } else { "attachment" };
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_str(&file.content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        HeaderName::from_static("content-disposition"),
        HeaderValue::from_str(&format!(
            "{disposition}; filename*=UTF-8''{}",
            percent_encode(&attachment.name)
        ))
        .unwrap_or(HeaderValue::from_static("attachment")),
    );
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static("sandbox"),
    );
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    (headers, content).into_response(cx)
}

/// Percent-encodes a file name for `filename*=` in `Content-Disposition`
/// (RFC 8187): the bytes of its UTF-8, except letters, digits and a few
/// symbols, as `%XX`.
fn percent_encode(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::percent_encode;

    #[test]
    fn percent_encoding() {
        assert_eq!(percent_encode("beach.jpg"), "beach.jpg");
        assert_eq!(percent_encode("my photo.jpg"), "my%20photo.jpg");
        assert_eq!(percent_encode("a\"b;c.txt"), "a%22b%3Bc.txt");
        assert_eq!(percent_encode("praia-é.jpg"), "praia-%C3%A9.jpg");
    }
}
