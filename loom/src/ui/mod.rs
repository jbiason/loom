//! Web interface. This module maps to `/`.

mod attachments;

use attachments::{attachment_ids, attachments_field};
mod components;
pub mod dates;
mod entries;
mod events;
mod login;
mod logout;
mod markdown;
mod older;
mod on_this_day;
mod range;
mod search;
mod session_cookie;
mod sessions;
mod settings;
mod sources;
mod static_files;
mod theme_cookie;
mod threads;

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use topcoat::{
    Error, Result,
    context::{Cx, context, try_context},
    router::{
        Body, HeaderName, HeaderValue, LayerFn, LayerFuture, Next, Router, Slot, StatusCode,
        content::{Form, Html},
        error::{
            BadRequestError, bad_request, internal_server_error, not_found, see_other, unauthorized,
        },
        header, href, layer, layout, module_router, page, query_params,
        request::{headers, uri},
        response::{IntoResponse, Response, response_headers},
        route,
    },
    session::{self, SessionTokenStore},
    view::{Child, View, ViewExt, component, view},
};

use self::dates::DateFormatter;
use self::{
    components::{callout, entry_thread_select, timeline},
    events::{Update, Updates},
    session_cookie::CookieTokenStore,
    sessions::Sessions,
};
use crate::{
    config::{AccountConfig, Theme},
    db,
    storage::Storage,
    upload,
};

/// The web interface, with everything its pages use.
pub fn router(
    db: DatabaseConnection,
    account: AccountConfig,
    dates: DateFormatter,
    storage: Storage,
    updates: Updates,
    limit: upload::Limit,
    theme: Theme,
) -> Router {
    module_router!()
        .with(db)
        .with(account)
        .with(dates)
        .with(storage)
        .with(updates)
        .with(limit)
        .with(theme)
        .with(Sessions::default())
        .with(SessionTokenStore::new(CookieTokenStore))
        .layer(LayerFn::new(None::<&str>, turn_errors_into_callouts))
        .build()
}

/// Lets through only requests with a valid session, except to the pages and
/// files in `is_public`.
///
/// Without one, a browser opening a page is sent to the login page; any other
/// request gets a `401` (see `wants_page` for why).
#[layer]
async fn require_login(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    if is_public(cx) || logged_in(cx).await? {
        return next.run(cx, body).await;
    }

    if wants_page(cx) {
        see_other(href!(login::login).resolve(cx)).into_response(cx)
    } else {
        Err(unauthorized().into())
    }
}

/// Whether the request is for a page or file that works without logging in:
/// the login page, the static files (the login page uses htmx), and logging
/// out, which goes to the login page even when the session already ended.
fn is_public(cx: &Cx) -> bool {
    let path = uri(cx).path();
    path == href!(login::login).resolve(cx)
        || path == href!(logout::logout).resolve(cx)
        || path.starts_with("/static/")
}

/// Whether the request carries a session that is still valid.
async fn logged_in(cx: &Cx) -> Result<bool> {
    Ok(match session::token_hash(cx).await? {
        Some(hash) => context::<Sessions>(cx).is_valid(&hash),
        None => false,
    })
}

/// Whether the request is a browser opening a page, the only kind of request
/// a redirect to the login page helps.
///
/// Requests to protected addresses come in three kinds, told apart by the
/// `Accept` header:
///
/// - A browser opening a page asks for `text/html`. It follows the redirect
///   and shows the login page.
/// - htmx sends `*/*`. The browser would follow the redirect inside the
///   request, without changing the page, so htmx would get the login page
///   with a `200` and treat it as a success: the entry form would clear the
///   textarea without the entry being saved. A `401` makes the form show the
///   message and keep the text instead.
/// - The event stream sends `text/event-stream`. A redirect would end in HTML
///   instead of events, so the stream fails either way; a `401` just fails it
///   directly.
fn wants_page(cx: &Cx) -> bool {
    headers(cx)
        .get(header::ACCEPT)
        .and_then(|accept| accept.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"))
}

/// Sends the browser to `url` after a form post: an htmx request gets htmx's
/// `HX-Redirect` header, which makes htmx load `url` as a full page; a plain
/// form post gets a `303`.
fn navigate(cx: &Cx, url: String) -> Result<Response> {
    if headers(cx).contains_key("hx-request") {
        response_headers(cx).append(
            HeaderName::from_static("hx-redirect"),
            HeaderValue::from_str(&url)?,
        );
        StatusCode::NO_CONTENT.into_response(cx)
    } else {
        see_other(url).into_response(cx)
    }
}

/// Turns the error of a failed htmx request into a callout (see
/// `error_response`), whether it came from our handlers or from TopCoat
/// itself. Other requests get TopCoat's own error responses.
///
/// It is registered by hand in `router`, for every request, since TopCoat
/// allows only one `#[layer]` per path and `require_login` is `/`'s. A layer
/// registered this way takes a plain function, so it returns its future boxed.
fn turn_errors_into_callouts<'a>(cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
    Box::pin(async move {
        let error = match next.run(cx, body).await {
            Err(error) if headers(cx).contains_key("hx-request") => error,
            result => return result,
        };

        // A bad request's description is meant for the user; the other
        // errors carry no message, so their text depends on the status.
        let description = error
            .downcast_ref::<BadRequestError>()
            .map(|error| error.description().to_owned());
        // The response TopCoat itself would give, for its status.
        let response = error.into_response(cx)?;
        let status = response.status();
        if !(status.is_client_error() || status.is_server_error()) {
            return Ok(response);
        }

        let message = description.unwrap_or_else(|| match status {
            StatusCode::UNAUTHORIZED => "Not logged in, or wrong username or password.".to_owned(),
            // Only uploads come close to a body limit: the other forms are
            // a few fields of text, far below TopCoat's default 2 MiB.
            StatusCode::PAYLOAD_TOO_LARGE => format!(
                "This bead is too big (the limit is {}).",
                context::<upload::Limit>(cx)
            ),
            StatusCode::INTERNAL_SERVER_ERROR => "Something went wrong on the server.".to_owned(),
            _ => status
                .canonical_reason()
                .unwrap_or("Something went wrong.")
                .to_owned(),
        });
        error_response(cx, status, &message).await
    })
}

/// An error response showing `message` to the user as a rendered `callout`.
/// Where it appears is the page's decision (see `HTMX_CONFIG`).
async fn error_response(cx: &Cx, status: StatusCode, message: &str) -> Result<Response> {
    (
        status,
        Html(render(cx, view! { callout(message: message) }).await?),
    )
        .into_response(cx)
}

/// htmx's settings: its default `responseHandling`, except that the content
/// of error responses (`4xx`/`5xx`) is shown too, right before the element
/// that sent the request (for our forms, the form itself, even inside the new
/// entry popover). They still count as errors, so e.g. the entry form doesn't
/// clear its text.
const HTMX_CONFIG: &str = r#"{"responseHandling": [
    {"code": "204", "swap": false},
    {"code": "[23]..", "swap": true},
    {"code": "[45]..", "swap": true, "error": true, "swapOverride": "beforebegin"}
]}"#;

/// Renders a view to HTML.
async fn render(cx: &Cx, view: impl View) -> Result<String> {
    Ok(view.single().await?.render(cx))
}

/// The database connection given to `router`.
fn database(cx: &Cx) -> &DatabaseConnection {
    context(cx)
}

/// The theme chosen in this browser, or else the configuration's.
fn shown_theme(cx: &Cx) -> Theme {
    theme_cookie::read(cx).unwrap_or(*context::<Theme>(cx))
}

/// The page's title, for the layout's `<title>`. A page sets its own with
/// `#[page(with(Title("...")))]`; otherwise it is the layout's "Loom".
pub struct Title(pub &'static str);

/// Marks a journal page (`#[page(with(JournalPage))]`): its top bar has the
/// search box and the thread filter.
pub struct JournalPage;

/// The document around every page: the `<head>` with the metadata, styles
/// and scripts, the top bar, and the page's content.
#[layout(with(Title("Loom")))]
async fn document(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let Title(title) = context::<Title>(cx);
    let logged_in = logged_in(cx).await?;

    // Pico has the same names for the themes, except the system's, which it
    // follows without the attribute.
    let theme = match shown_theme(cx) {
        Theme::System => None,
        theme => Some(theme.name()),
    };

    // The journal pages load the threads too, for their panels; loading them
    // here again keeps the pages and the layout apart.
    let filter = if logged_in && try_context::<JournalPage>(cx).is_some() {
        let threads = load_threads(cx).await?;
        let shown = shown_thread(cx, &threads)?;
        Some((threads, shown, searched(cx)?))
    } else {
        None
    };

    Ok(view! {
        <!DOCTYPE html>
        <html data-theme=(theme)>
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <meta name="htmx-config" content=(HTMX_CONFIG) />
                <title>(title)</title>
                <link rel="icon" type="image/svg+xml" href=(href!(static_files::icon)) />
                <link rel="stylesheet" href=(href!(static_files::pico)) />
                <link rel="stylesheet" href=(href!(static_files::leaflet_css)) />
                <link rel="stylesheet" href=(href!(static_files::loom)) />
                <script src=(href!(static_files::htmx))></script>
                <script src=(href!(static_files::sse))></script>
                <script src=(href!(static_files::leaflet_js))></script>
                <script src=(href!(static_files::map))></script>
                <script src=(href!(static_files::loom_js))></script>
            </head>
            // N opens the "New knot" panel, when not typing in a field and
            // with nothing else open. Its default is prevented, so the "n"
            // isn't typed into the panel's text, which gets the focus.
            <body hx-on:keydown="
                if (event.key.toLowerCase() !== 'n' || event.shiftKey || event.ctrlKey
                    || event.metaKey || event.altKey || event.repeat) {
                    return;
                }
                if (event.target.closest('input, textarea, select, [contenteditable]')
                    || document.querySelector(':popover-open')) {
                    return;
                }
                const panel = document.getElementById('new-entry');
                if (panel) {
                    event.preventDefault();
                    panel.showPopover();
                }
            ">
                <header>
                    // Pico lays out a `<nav>` with two lists as a bar: the
                    // icon and name (a link to the timeline) on the left and, when
                    // logged in, the settings and the logout button on the
                    // right, after the search box and the thread filter on
                    // journal pages.
                    <nav>
                        <ul>
                            <li>
                                <strong>
                                    <a href=(href!(home))>
                                        // Without a description: the name follows.
                                        <img src=(href!(static_files::icon)) alt="" />
                                        <span>"Loom"</span>
                                    </a>
                                </strong>
                            </li>
                        </ul>
                        if logged_in {
                            <ul>
                                if let Some((threads, shown, text)) = &filter {
                                    <li>search_box(text: text, shown: *shown)</li>
                                    <li>
                                        thread_filter(threads: threads, shown: *shown, text: text)
                                    </li>
                                }
                                <li><a href=(href!(settings::settings))>"Settings"</a></li>
                                <li>
                                    <form
                                        method="post"
                                        action=(href!(logout::logout))
                                        hx-post=(href!(logout::logout))
                                        hx-swap="none"
                                    >
                                        <button type="submit">"Log out"</button>
                                    </form>
                                </li>
                            </ul>
                        }
                    </nav>
                </header>
                (slot)
            </body>
        </html>
    })
}

/// The "Current" tab: the whole timeline, or one thread's, newest first.
#[page(with(JournalPage))]
async fn home(cx: &Cx) -> Result<impl View> {
    let threads = load_threads(cx).await?;
    let shown = shown_thread(cx, &threads)?;
    Ok(view! {
        journal(
            threads: &threads,
            shown: shown,
            tabs(current: Some(Tab::Current), thread: shown)
            timeline(thread: shown)
        )
    })
}

/// The journal pages' query.
#[query_params(error = bad_request)]
struct JournalQuery {
    /// The id of the only thread to show, or empty (what the filter's "All
    /// threads" sends) for all of them.
    thread: Option<String>,

    /// The words to look for, on the search page.
    q: Option<String>,
}

/// The words searched for, from the page's query, without the spaces around
/// them; empty if there are none.
fn searched(cx: &Cx) -> Result<&str> {
    let query = query_params::<JournalQuery>(cx)?;
    Ok(query.q.as_deref().unwrap_or_default().trim())
}

/// The only thread to show, from the page's query, or `None` for all of
/// them. A thread that isn't one of `threads` (such as a deleted one, from
/// an old bookmark) is "not found".
fn shown_thread(cx: &Cx, threads: &[db::thread::Model]) -> Result<Option<i32>> {
    let query = query_params::<JournalQuery>(cx)?;
    let Some(thread) = query.thread.as_deref().filter(|thread| !thread.is_empty()) else {
        return Ok(None);
    };
    match thread.parse::<i32>() {
        Ok(id) if threads.iter().any(|thread| thread.id == id) => Ok(Some(id)),
        _ => Err(not_found().into()),
    }
}

/// The box in the top bar that searches the knots (see `search`), with the
/// `text` searched for. It looks only in the `shown` thread, if there's one.
///
/// `autocomplete="off"` keeps the browser from saving what's searched for in
/// the journal, and Firefox from putting back an older text after a reload.
#[component]
async fn search_box(cx: &Cx, text: &str, shown: Option<i32>) -> Result<impl View> {
    Ok(view! {
        <form class="search-box" method="get" action=(href!(search::search))>
            <input
                type="search"
                name="q"
                value=(text)
                placeholder="Search"
                aria-label="Search"
                autocomplete="off"
            />
            if let Some(id) = shown {
                <input type="hidden" name="thread" value=(id.to_string()) />
            }
        </form>
    })
}

/// The select in the top bar that picks which thread a journal page shows:
/// all of them, or only one. Picking one reloads the page with it in the
/// query (the form has no action, so it stays on the same tab). On the search
/// page, the `text` searched for stays in the query too.
///
/// Named `thread`, so the thread events update its options like the other
/// thread selects' (see `components::thread_option`). If the shown thread is
/// deleted elsewhere, its option goes away and the select falls back to "All
/// threads", while the page keeps the cards until it's reloaded.
#[component]
async fn thread_filter(
    cx: &Cx,
    threads: &[db::thread::Model],
    shown: Option<i32>,
    text: &str,
) -> Result<impl View> {
    Ok(view! {
        <form class="thread-filter" method="get" hx-on:change="this.requestSubmit()">
            if !text.is_empty() {
                <input type="hidden" name="q" value=(text) />
            }
            <select name="thread" aria-label="Threads shown">
                <option value="">"All threads"</option>
                for thread in threads {
                    if shown == Some(thread.id) {
                        <option value=(thread.id.to_string()) selected="">(&thread.name)</option>
                    } else {
                        <option value=(thread.id.to_string())>(&thread.name)</option>
                    }
                }
            </select>
        </form>
    })
}

/// The threads, for the panels' selects and the settings' list.
async fn load_threads(cx: &Cx) -> Result<Vec<db::thread::Model>> {
    match db::thread::list(database(cx)).await {
        Ok(threads) => Ok(threads),
        Err(error) => {
            tracing::error!(?error, "Failed to load the threads");
            Err(internal_server_error(Error::msg("failed to load the threads")).into())
        }
    }
}

/// The journal's pages ("Current", "On this day" and the search): their content, with
/// the panels and viewers around it ("New knot" and its edge tab, the entry
/// editor, and the image and map viewers), so cards work the same on every
/// tab. `shown` is the thread the page shows, if only one,
/// which "New knot" starts with.
#[component]
async fn journal(
    cx: &Cx,
    threads: &[db::thread::Model],
    shown: Option<i32>,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    Ok(view! {
        <main>
            // A tab on the window's left edge that opens the new entry panel,
            // without any script; clicking outside the panel or pressing Esc
            // closes it.
            <button
                type="button"
                class="edge-tab left"
                popovertarget="new-entry"
                aria-label="New knot"
            >
                // A pencil.
                <svg
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    aria-hidden="true"
                >
                    <path d="M4 20h4L19 9l-4-4L4 16v4z"></path>
                    <path d="M13.5 6.5l4 4"></path>
                </svg>
            </button>
            <div id="new-entry" class="side-panel left" popover="">
                <div class="panel-header">
                    <h3>"New knot"</h3>
                    // Clicking outside also closes the panel, but that isn't
                    // obvious.
                    <button
                        type="button"
                        class="panel-close"
                        popovertarget="new-entry"
                        popovertargetaction="hide"
                        aria-label="Close"
                    >
                        "×"
                    </button>
                </div>
                <form
                    method="post"
                    hx-post=(href!(add_entry))
                    hx-swap="none"
                    // The file input's uploads aren't part of the knot: only
                    // their ids, in the list's hidden fields, are.
                    hx-params="not file"
                    // Ctrl+Enter (Cmd+Enter on a Mac) sends the form, like the
                    // button: the browser's checks still run.
                    hx-on:keydown="
                        if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
                            event.preventDefault();
                            this.requestSubmit();
                        }
                    "
                    // Only for the form's own request: the uploads' events
                    // bubble up here too.
                    hx-on:htmx:after-request="
                        if (event.detail.elt === this && event.detail.successful) {
                            this.reset();
                            this.querySelector('.attachments').replaceChildren();
                            this.querySelector('.photo-taken').replaceChildren();
                            this.closest('[popover]').hidePopover();
                        }
                    "
                >
                    entry_thread_select(threads: &threads, selected: shown)
                    <textarea name="content" autofocus=""></textarea>
                    <small>"Markdown enabled."</small>
                    attachments_field(attachments: &[], ask_photo: true)
                    // A photo's time and place, when its question is
                    // answered with "Use" (see `attachments::photo_question`).
                    <div class="photo-taken"></div>
                    <button type="submit">"Add"</button>
                </form>
            </div>
            // Filled by the server with an entry's edit form when its card is
            // clicked (see `components::entry`).
            <div id="edit-entry" class="side-panel left" popover=""></div>
            // Shows an attached image over the page, when its thumbnail is
            // clicked (see `components::entry`). Clicking anywhere on it
            // closes it, like clicking outside or pressing Esc.
            <div id="image-viewer" popover="" hx-on:click="this.hidePopover()">
                <img alt="" />
                <div class="viewer-footer">
                    <span class="name"></span>
                    <button type="button" class="panel-close" aria-label="Close">"×"</button>
                </div>
            </div>
            // Shows a map over the page (see `static_files/vendor/map.js`).
            // Clicks on the map are for moving it, so only the close button,
            // clicking outside or pressing Esc close it.
            <div id="map-viewer" popover="">
                <div class="map-area">
                    <div class="map"></div>
                    // Loading, or why there's nothing to draw.
                    <p class="map-message" hidden=""></p>
                </div>
                <div class="viewer-footer">
                    <span class="name"></span>
                    <button
                        type="button"
                        class="panel-close"
                        aria-label="Close"
                        popovertarget="map-viewer"
                        popovertargetaction="hide"
                    >
                        "×"
                    </button>
                </div>
            </div>
            (child)
        </main>
    })
}

/// The journal's tabs.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Current,
    OnThisDay,
}

/// The bar of tabs above a journal page's content: links to each tab's page,
/// with the `current` one marked (`aria-current`), which is also what the CSS
/// highlights; none is on the search page. The links keep the `thread` shown, if only one.
#[component]
async fn tabs(cx: &Cx, current: Option<Tab>, thread: Option<i32>) -> Result<impl View> {
    let query = match thread {
        Some(id) => format!("?thread={id}"),
        None => String::new(),
    };
    let tabs = [
        (Tab::Current, href!(home).resolve(cx), "Current"),
        (
            Tab::OnThisDay,
            href!(on_this_day::on_this_day).resolve(cx),
            "On this day",
        ),
    ];
    Ok(view! {
        <nav class="tabs" aria-label="Views">
            for (tab, url, name) in &tabs {
                if Some(*tab) == current {
                    <a href=(format!("{url}{query}")) aria-current="page">(*name)</a>
                } else {
                    <a href=(format!("{url}{query}"))>(*name)</a>
                }
            }
        </nav>
    })
}

/// Receives the form on the home page: the knot's `content` and `thread`,
/// an `attachment` field for each uploaded file to attach, and optionally
/// its `date` (RFC 3339) and `location` ("latitude, longitude"), taken from
/// a photo. Without a date, the knot is dated now.
///
/// The new entry reaches the page through the event stream, so htmx requests
/// get an empty response. Without JavaScript, it redirects back to the home
/// page, so reloading it doesn't send the form again.
#[route(POST)]
async fn add_entry(cx: &Cx, Form(fields): Form<Vec<(String, String)>>) -> Result<Response> {
    let field = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    };
    let Some(content) = field("content") else {
        return Err(bad_request("missing `content` field").into());
    };
    let Some(thread) = field("thread").and_then(|id| id.parse().ok()) else {
        return Err(bad_request("missing or invalid `thread` field").into());
    };
    let attachments = attachment_ids(&fields)?;
    // Both optional, as a photo gives them (see `photo`): when the knot
    // happened, in UTC, and where.
    let date = match field("date") {
        Some(date) => match DateTime::parse_from_rfc3339(date) {
            Ok(date) => Some(date.with_timezone(&Utc)),
            Err(_) => return Err(bad_request("invalid `date` field").into()),
        },
        None => None,
    };
    let location = match field("location") {
        Some(location) => match location.parse::<db::entry::Location>() {
            Ok(location) => Some(location),
            Err(error) => return Err(bad_request(error.to_string()).into()),
        },
        None => None,
    };

    let (entry, thread, attachments) =
        match db::entry::add(database(cx), content, thread, date, location, &attachments).await {
            Ok(saved) => saved,
            Err(
                error @ (db::Error::EmptyEntry
                | db::Error::ThreadNotFound
                | db::Error::AttachmentNotFound
                | db::Error::InvalidLocation),
            ) => {
                return Err(bad_request(error.to_string()).into());
            }
            Err(error) => {
                tracing::error!(?error, "Failed to save the entry");
                return Err(internal_server_error(Error::msg("failed to save the entry")).into());
            }
        };
    // Fails only when no event stream is open, which is fine.
    let _ = context::<Updates>(cx)
        .0
        .send(Update::NewEntry(entry, thread, attachments));

    if headers(cx).contains_key("hx-request") {
        StatusCode::NO_CONTENT.into_response(cx)
    } else {
        see_other(href!(home).resolve(cx)).into_response(cx)
    }
}
