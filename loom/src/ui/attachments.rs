//! Attachments: uploading files, and serving them. This module maps to
//! `/attachments`; `attachment_id` serves a single one.
//!
//! A file is uploaded as soon as it's picked in a panel, before the knot is
//! saved: the answer is a row for the panel's list, carrying the new
//! attachment's id in a hidden field, and saving the knot attaches the ids
//! it sends.

mod attachment_id;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        BodyLimit,
        content::{Html, multipart::Multipart},
        error::{bad_request, internal_server_error},
        response::{IntoResponse, Response},
        route,
    },
    view::{View, component, view},
};

use super::{database, render};
use crate::{db, storage::Storage};

/// The largest upload accepted, in bytes. One file per request, so this is
/// also the largest file.
const MAX_UPLOAD: usize = 25 * 1024 * 1024;

/// The content types shown in the page as images. Everything else (SVG
/// included, since it can contain scripts) is only offered as a download.
pub(super) const IMAGE_TYPES: [&str; 5] = [
    "image/avif",
    "image/gif",
    "image/jpeg",
    "image/png",
    "image/webp",
];

/// An uploaded attachment in a panel's list: its name, its id in a hidden
/// field (sent when the knot is saved), and a button that takes it out of
/// the list.
#[component]
pub async fn attachment_row(cx: &Cx, attachment: &db::attachment::Model) -> Result<impl View> {
    Ok(view! {
        <li class="attachment">
            <span class="name">(&attachment.name)</span>
            <input type="hidden" name="attachment" value=(attachment.id.to_string()) />
            <button
                type="button"
                aria-label=(format!("Remove {}", attachment.name))
                hx-on:click="this.closest('li').remove()"
            >
                "×"
            </button>
        </li>
    })
}

/// Stores the file sent in the `file` field, and answers with its row (see
/// `attachment_row`). The attachment belongs to no knot until a knot is
/// saved with its id.
#[route(POST, with(BodyLimit::max(MAX_UPLOAD)))]
pub(super) async fn add_attachment(cx: &Cx, mut multipart: Multipart) -> Result<Response> {
    let mut upload = None;
    while let Some(field) = multipart.next_field().await? {
        if field.name() != Some("file") {
            continue;
        }
        let name = display_name(field.file_name());
        let content_type = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .trim()
            .to_ascii_lowercase();
        upload = Some((name, content_type, field.bytes().await?));
        break;
    }
    let Some((name, content_type, content)) = upload else {
        return Err(bad_request("missing `file` field").into());
    };
    if content.is_empty() {
        return Err(bad_request("the file is empty").into());
    }

    let sha256 = match context::<Storage>(cx).store(&content).await {
        Ok(sha256) => sha256,
        Err(error) => {
            eprintln!("Failed to store the file: {error:?}");
            return Err(internal_server_error(Error::msg("failed to store the file")).into());
        }
    };
    let size = i64::try_from(content.len()).unwrap_or(i64::MAX);
    let attachment = match db::attachment::add(database(cx), &sha256, &content_type, size, &name)
        .await
    {
        Ok(attachment) => attachment,
        Err(error) => {
            eprintln!("Failed to save the attachment: {error:?}");
            return Err(internal_server_error(Error::msg("failed to save the attachment")).into());
        }
    };

    Html(render(cx, view! { attachment_row(attachment: &attachment) }).await?).into_response(cx)
}

/// The name to show for an uploaded file: the file name as sent, without any
/// directories or control characters, or "file" if nothing is left.
fn display_name(sent: Option<&str>) -> String {
    let name = sent.unwrap_or_default();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    match name.trim() {
        "" => "file".to_owned(),
        name => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::display_name;

    #[test]
    fn display_names() {
        assert_eq!(display_name(Some("beach.jpg")), "beach.jpg");
        assert_eq!(display_name(Some("../../etc/passwd")), "passwd");
        assert_eq!(display_name(Some("C:\\Photos\\beach.jpg")), "beach.jpg");
        assert_eq!(display_name(Some(" a\u{0}b\n.txt ")), "ab.txt");
        assert_eq!(display_name(Some("photos/")), "file");
        assert_eq!(display_name(None), "file");
    }
}
