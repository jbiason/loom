//! The KML inside a KMZ attachment. This module maps to
//! `/attachments/{attachment_id}/kml`.

use topcoat::{
    Error, Result,
    context::Cx,
    router::{
        error::{bad_request, internal_server_error, not_found},
        response::{IntoResponse, Response},
        route,
    },
};

use super::{file_headers, load};
use crate::{kmz, ui::attachments::is_kmz};

/// The most a KMZ's KML may grow to once extracted. Way above any real
/// track, but it stops a small archive from filling the memory.
const MAX_KML: usize = 50 * 1024 * 1024;

/// The KMZ attachment's KML, extracted, for the map viewer: the browser then
/// handles KML and KMZ files the same. The attachment itself stays a KMZ, so
/// downloading it gives back the file that was attached.
///
/// Sent like the attachment (see `download_attachment`), and kept by the
/// browser the same way. An attachment that isn't a KMZ is "not found"; a
/// KMZ whose KML can't be read is a bad request.
#[route(GET)]
pub(in crate::ui) async fn kmz_kml(cx: &Cx) -> Result<Response> {
    let (attachment, file, content) = load(cx).await?;
    if !is_kmz(&attachment.name, &file.content_type) {
        return Err(not_found().into());
    }

    // Inflating takes a while for big files: away from the tasks serving
    // requests.
    let extracted = tokio::task::spawn_blocking(move || kmz::root_kml(&content, MAX_KML)).await;
    let kml = match extracted {
        Ok(Ok(kml)) => kml,
        Ok(Err(error)) => {
            tracing::warn!(%error, sha256 = %file.sha256, "Failed to read a KMZ");
            return Err(bad_request(format!("this KMZ can't be read: {error}")).into());
        }
        Err(error) => {
            tracing::error!(?error, "Failed to read a KMZ");
            return Err(internal_server_error(Error::msg("failed to read the KMZ")).into());
        }
    };

    let name = match attachment.name.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.kml"),
        None => format!("{}.kml", attachment.name),
    };
    let headers = file_headers("application/vnd.google-earth.kml+xml", false, &name);
    (headers, kml).into_response(cx)
}
