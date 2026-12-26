//! A single attachment. This module maps to `/attachments/{attachment_id}`.

use std::{
    fmt::Write as _,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use tokio::fs;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        HeaderMap, HeaderName, HeaderValue, StatusCode,
        error::{internal_server_error, not_found},
        module_param,
        request::headers,
        response::{IntoResponse, Response},
        route,
    },
};

use super::IMAGE_TYPES;
use crate::{
    db,
    storage::Storage,
    ui::{database, range::Range},
};

pub(in crate::ui) mod kml;
pub(in crate::ui) mod thumbnail;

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
///
/// The request may ask for only a part of the file (see `Range`), which is
/// sent as a `206`; one past its end is a `416`.
#[route(GET)]
pub(in crate::ui) async fn download_attachment(cx: &Cx) -> Result<Response> {
    let (attachment, file) = find(cx).await?;
    let shown = IMAGE_TYPES.contains(&file.content_type.as_str());
    let mut sent = file_headers(&file.content_type, shown, &attachment.name);
    sent.insert(
        HeaderName::from_static("accept-ranges"),
        HeaderValue::from_static("bytes"),
    );

    let size = u64::try_from(file.size).unwrap_or_default();
    let (status, part, content) = match Range::asked(headers(cx), size) {
        Range::Whole => {
            let content = read(cx, &file.sha256).await?;
            return (sent, content).into_response(cx);
        }
        Range::Part { first, last } => (
            StatusCode::PARTIAL_CONTENT,
            format!("bytes {first}-{last}/{size}"),
            read_part(cx, &file.sha256, first, last).await?,
        ),
        Range::Outside => (
            StatusCode::RANGE_NOT_SATISFIABLE,
            format!("bytes */{size}"),
            Vec::new(),
        ),
    };
    sent.insert(
        HeaderName::from_static("content-range"),
        HeaderValue::from_str(&part).expect("it's only digits and symbols"),
    );
    (status, sent, content).into_response(cx)
}

/// The attachment in the address, with its file and the file's content.
async fn load(cx: &Cx) -> Result<(db::attachment::Model, db::file::Model, Vec<u8>)> {
    let (attachment, file) = find(cx).await?;
    let content = read(cx, &file.sha256).await?;
    Ok((attachment, file, content))
}

/// The attachment in the address, with its file.
async fn find(cx: &Cx) -> Result<(db::attachment::Model, db::file::Model)> {
    let id = *attachment_id(cx)?;
    match db::attachment::get(database(cx), id).await {
        Ok(Some(found)) => Ok(found),
        Ok(None) => Err(not_found().into()),
        Err(error) => {
            tracing::error!(?error, "Failed to load the attachment");
            Err(internal_server_error(Error::msg("failed to load the attachment")).into())
        }
    }
}

/// The content of the stored file at `path`, the file with this hash or one
/// of its thumbnails.
async fn read_path(path: &Path, sha256: &str) -> Result<Vec<u8>> {
    fs::read(path)
        .await
        .map_err(|error| read_failed(&error, sha256))
}

/// The bytes from `first` to `last` (included) of the file with this hash,
/// reading only those from the disk.
async fn read_part(cx: &Cx, sha256: &str, first: u64, last: u64) -> Result<Vec<u8>> {
    let path = context::<Storage>(cx).path(sha256);
    let read = move || -> io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(first))?;
        let length = last - first + 1;
        let mut content = Vec::new();
        file.take(length).read_to_end(&mut content)?;
        // The answer already says how much it has.
        if content.len() as u64 != length {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(content)
    };
    tokio::task::spawn_blocking(read)
        .await
        .unwrap_or_else(|error| Err(io::Error::other(error)))
        .map_err(|error| read_failed(&error, sha256))
}

/// The answer for a stored file that couldn't be read, logged: "not found"
/// if it's missing, or else a `500`.
fn read_failed(error: &io::Error, sha256: &str) -> Error {
    tracing::error!(?error, sha256 = %sha256, "Failed to read the file");
    if error.kind() == io::ErrorKind::NotFound {
        return not_found().into();
    }
    internal_server_error(Error::msg("failed to read the file")).into()
}

/// The content of the file with this hash.
async fn read(cx: &Cx, sha256: &str) -> Result<Vec<u8>> {
    read_path(&context::<Storage>(cx).path(sha256), sha256).await
}

/// The headers for sending a file (see `download_attachment`) of type
/// `content_type`, named `name`: shown in the browser if `shown`, or else
/// downloaded.
fn file_headers(content_type: &str, shown: bool, name: &str) -> HeaderMap {
    let disposition = if shown { "inline" } else { "attachment" };
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_str(content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        HeaderName::from_static("content-disposition"),
        HeaderValue::from_str(&format!(
            "{disposition}; filename*=UTF-8''{}",
            percent_encode(name)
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
    headers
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
