//! Attachments: uploading files, and serving them. This module maps to
//! `/attachments`; `attachment_id` serves a single one.
//!
//! A file is uploaded as soon as it's picked in a panel, before the knot is
//! saved: the answer is a row for the panel's list, carrying the new
//! attachment's id in a hidden field, and saving the knot attaches the ids
//! it sends.
//!
//! In the New knot panel, a photo that says where or when it was taken
//! (see `photo`) gets a question under its row: whether to use that for the
//! knot.

pub(super) mod attachment_id;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        Body, Next,
        content::{Html, multipart::Multipart},
        error::{bad_request, internal_server_error},
        href, layer, query_params,
        response::{IntoResponse, Response},
        route,
    },
    view::{View, component, view},
};

use super::{database, dates::DateFormatter, render};
use crate::{db, photo, storage::Storage, upload};

/// The content types shown in the page as images. Everything else (SVG
/// included, since it can contain scripts) is only offered as a download.
pub(super) const IMAGE_TYPES: [&str; 5] = [
    "image/avif",
    "image/gif",
    "image/jpeg",
    "image/png",
    "image/webp",
];

/// The types of the files shown on a map: GPX (tracks, routes and
/// waypoints) and KML (points, lines and areas).
const TRACK_TYPES: [&str; 2] = [
    "application/gpx+xml",
    "application/vnd.google-earth.kml+xml",
];

/// The extensions of the files shown on a map, lowercase.
const TRACK_EXTENSIONS: [&str; 2] = [".gpx", ".kml"];

/// Whether an attachment is a GPX or KML file, shown on a map. Browsers
/// rarely know these files' types, and send them as
/// `application/octet-stream` (or a generic XML type), so the name's
/// extension counts too.
pub(super) fn is_track(name: &str, content_type: &str) -> bool {
    let name = name.to_ascii_lowercase();
    TRACK_TYPES.contains(&content_type)
        || TRACK_EXTENSIONS
            .iter()
            .any(|extension| name.ends_with(extension))
}

/// Whether an attachment is a KMZ file (a ZIP archive with a KML file in
/// it), also shown on a map, through the KML the server extracts from it
/// (see `attachment_id::kml`). Like GPX and KML, it's often sent as
/// `application/octet-stream`.
pub(super) fn is_kmz(name: &str, content_type: &str) -> bool {
    content_type == "application/vnd.google-earth.kmz"
        || name.to_ascii_lowercase().ends_with(".kmz")
}

/// A knot's attachments in a panel's form: the list of uploaded files (see
/// `attachment_row`), starting with `attachments`, and below it the file
/// input. The input uploads a file as soon as it's picked, adds its row to
/// the list, and then empties itself for the next one.
///
/// The form must leave the input's file out of its own request
/// (`hx-params="not file"`): saving the knot sends only the ids in the
/// list's hidden fields.
#[component]
pub async fn attachments_field(
    cx: &Cx,
    attachments: &[db::attachment::Model],
    ask_photo: bool,
) -> Result<impl View> {
    let upload = href!(add_attachment).resolve(cx);
    let upload = if ask_photo {
        format!("{upload}?ask=photo")
    } else {
        upload
    };
    Ok(view! {
        <ul class="attachments">
            for attachment in attachments {
                attachment_row(attachment: attachment, question: None)
            }
        </ul>
        <label class="add-attachment">
            "String a bead "
            <small>"(attach a file)"</small>
            <input
                type="file"
                name="file"
                hx-post=(upload)
                hx-encoding="multipart/form-data"
                hx-params="file"
                hx-trigger="change"
                hx-target="previous .attachments"
                hx-swap="beforeend"
                hx-on:htmx:after-request="this.value = ''"
            />
        </label>
    })
}

/// The ids in a knot form's `attachment` fields, one per file in its list.
pub(super) fn attachment_ids(fields: &[(String, String)]) -> Result<Vec<i32>> {
    let mut ids = Vec::new();
    for (_, id) in fields.iter().filter(|(field, _)| field == "attachment") {
        let Ok(id) = id.parse() else {
            return Err(bad_request("invalid `attachment` field").into());
        };
        ids.push(id);
    }
    Ok(ids)
}

/// An uploaded attachment in a panel's list: its name, its id in a hidden
/// field (sent when the knot is saved), and a button that takes it out of
/// the list.
#[component]
pub async fn attachment_row(
    cx: &Cx,
    attachment: &db::attachment::Model,
    question: Option<&PhotoQuestion>,
) -> Result<impl View> {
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
            if let Some(question) = question {
                photo_question(question: question)
            }
        </li>
    })
}

/// What a photo says about where and when it was taken, as a question for
/// the New knot panel. Time and place come together: both are used, or
/// neither.
pub struct PhotoQuestion {
    /// When, in UTC, as RFC 3339 (the `date` field of `add_entry`).
    date: Option<String>,

    /// Where, as "latitude, longitude" (its `location` field).
    location: Option<db::entry::Location>,

    /// When, as shown, in the configured timezone.
    shown_date: Option<String>,
}

impl PhotoQuestion {
    /// The question for a photo, if it says where or when it was taken.
    fn new(info: photo::Info, dates: &DateFormatter) -> Option<Self> {
        let date = info.taken.and_then(|taken| taken.to_utc(dates.timezone()));
        if date.is_none() && info.location.is_none() {
            return None;
        }
        Some(Self {
            date: date.map(|date| date.to_rfc3339()),
            location: info.location,
            shown_date: date.map(|date| dates.day_and_time(&date)),
        })
    }

    /// The question, the text of the row its answer adds to the form, that
    /// row's label, and its remove button's label.
    fn texts(&self) -> (String, String, &'static str, &'static str) {
        match (&self.shown_date, self.location) {
            (Some(date), Some(location)) => (
                format!("Taken on {date}, at {location}. Use both for this knot?"),
                format!("{date} · {location}"),
                "Time and place",
                "Remove the time and place",
            ),
            (None, Some(location)) => (
                format!("Taken at {location}. Use its location for this knot?"),
                location.to_string(),
                "Location",
                "Remove the location",
            ),
            (Some(date), None) => (
                format!("Taken on {date}. Use its time for this knot?"),
                date.clone(),
                "Time",
                "Remove the time",
            ),
            (None, None) => unreachable!("`PhotoQuestion::new` needs one of them"),
        }
    }
}

/// The question under a photo's row in the New knot panel. "Use" puts its
/// answer in the form, in the `.photo-taken` place above the button
/// (replacing another photo's), as a read-only row with hidden `date` and
/// `location` fields and a button removing them all; "No" removes the
/// question.
///
/// The row waits in a `template`: its fields aren't sent until it's used,
/// and htmx sets up its button once it's in the form.
#[component]
pub async fn photo_question(cx: &Cx, question: &PhotoQuestion) -> Result<impl View> {
    let (text, shown, label, remove) = question.texts();
    let location = question.location.map(|location| location.to_string());
    Ok(view! {
        <div class="photo-question">
            <span>(text)</span>
            <button
                type="button"
                hx-on:click="
                    const question = this.closest('.photo-question');
                    const place = this.closest('form').querySelector('.photo-taken');
                    place.replaceChildren(question.querySelector('template').content.cloneNode(true));
                    htmx.process(place);
                    question.remove();
                "
            >
                "Use"
            </button>
            <button type="button" hx-on:click="this.closest('.photo-question').remove()">
                "No"
            </button>
            <template>
                <div class="location-field">
                    <input type="text" value=(shown) readonly="" aria-label=(label) />
                    if let Some(date) = &question.date {
                        <input type="hidden" name="date" value=(date) />
                    }
                    if let Some(location) = &location {
                        <input type="hidden" name="location" value=(location) />
                    }
                    <button
                        type="button"
                        aria-label=(remove)
                        hx-on:click="this.closest('.location-field').remove()"
                    >
                        "×"
                    </button>
                </div>
            </template>
        </div>
    })
}

#[query_params(error = bad_request)]
struct UploadQuery {
    /// "photo" from the New knot panel: ask about a photo's time and place.
    ask: Option<String>,
}

/// Limits how large an upload can be (see `upload::with_limit`).
#[layer]
async fn limit_uploads(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    upload::with_limit(cx, body, next).await
}

/// Stores the file sent in the `file` field (see `upload::add`), and
/// answers with its row (see `attachment_row`). The attachment belongs to no
/// knot until a knot is saved with its id.
///
/// With `ask=photo` in the query, an image that says where or when it was
/// taken gets a question under its row (see `photo_question`).
#[route(POST)]
pub(super) async fn add_attachment(cx: &Cx, mut multipart: Multipart) -> Result<Response> {
    let ask_photo = query_params::<UploadQuery>(cx)?.ask.as_deref() == Some("photo");
    let mut upload = None;
    while let Some(field) = multipart.next_field().await? {
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().map(str::to_owned);
        let content_type = field.content_type().map(str::to_owned);
        upload = Some((name, content_type, field.bytes().await?));
        break;
    }
    let Some((name, content_type, content)) = upload else {
        return Err(bad_request("missing `file` field").into());
    };

    let (attachment, file) = match upload::add(
        database(cx),
        context::<Storage>(cx),
        name.as_deref(),
        content_type.as_deref(),
        content.clone(),
    )
    .await
    {
        Ok(attachment) => attachment,
        Err(upload::Error::Empty) => return Err(bad_request("the file is empty").into()),
        Err(error) => return Err(internal_server_error(Error::msg(error.to_string())).into()),
    };
    let question = if ask_photo && file.content_type.starts_with("image/") {
        PhotoQuestion::new(photo::read(&content), context::<DateFormatter>(cx))
    } else {
        None
    };

    Html(
        render(
            cx,
            view! { attachment_row(attachment: &attachment, question: question.as_ref()) },
        )
        .await?,
    )
    .into_response(cx)
}

#[cfg(test)]
mod tests {
    use super::{is_kmz, is_track};

    #[test]
    fn tracks() {
        assert!(is_track("walk.gpx", "application/octet-stream"));
        assert!(is_track("WALK.GPX", "application/octet-stream"));
        assert!(is_track("walk", "application/gpx+xml"));
        assert!(!is_track("walk.gpx.txt", "text/plain"));
        assert!(!is_track("gpx", "application/octet-stream"));
        assert!(is_track("park.kml", "application/octet-stream"));
        assert!(is_track("PARK.KML", "text/xml"));
        assert!(is_track("park", "application/vnd.google-earth.kml+xml"));
        assert!(!is_track("park.kmz", "application/vnd.google-earth.kmz"));
        assert!(!is_track("kml", "application/octet-stream"));
    }

    #[test]
    fn kmz_files() {
        assert!(is_kmz("park.kmz", "application/octet-stream"));
        assert!(is_kmz("PARK.KMZ", "application/zip"));
        assert!(is_kmz("park", "application/vnd.google-earth.kmz"));
        assert!(!is_kmz("park.kml", "application/vnd.google-earth.kml+xml"));
        assert!(!is_kmz("park.zip", "application/zip"));
    }
}
