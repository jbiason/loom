//! Web interface. This module maps to `/`.

mod components;
mod events;
mod login;
mod logout;
mod session_cookie;
mod sessions;
mod static_files;

use std::collections::HashMap;

use sea_orm::DatabaseConnection;
use tokio::sync::broadcast;
use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        Body, HeaderName, HeaderValue, Next, Router, Slot, StatusCode,
        content::Form,
        error::{bad_request, internal_server_error, see_other, unauthorized},
        header, href, layer, layout, module_router, page,
        request::{headers, uri},
        response::{IntoResponse, Response, response_headers},
        route,
    },
    session::{self, SessionTokenStore},
    view::{View, view},
};

use self::{
    components::timeline, events::NewEntries, session_cookie::CookieTokenStore, sessions::Sessions,
};
use crate::{config::Account, db};

pub fn router(db: DatabaseConnection, account: Account) -> Router {
    // Only the newest few entries wait for slow event streams; one that
    // falls further behind misses some.
    let (new_entries, _) = broadcast::channel(16);
    module_router!()
        .with(db)
        .with(account)
        .with(NewEntries(new_entries))
        .with(Sessions::default())
        .with(SessionTokenStore::new(CookieTokenStore))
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

/// The database connection given to `router`.
fn database(cx: &Cx) -> &DatabaseConnection {
    context(cx)
}

/// The page's title, for the layout's `<title>`. A page sets its own with
/// `#[page(with(Title("...")))]`; otherwise it is the layout's "Loom".
pub struct Title(pub &'static str);

/// The document around every page: the `<head>` with the metadata, styles
/// and scripts, the top bar, and the page's content.
#[layout(with(Title("Loom")))]
async fn document(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let Title(title) = context::<Title>(cx);
    let logged_in = logged_in(cx).await?;

    Ok(view! {
        <!DOCTYPE html>
        <html>
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <title>(title)</title>
                <link rel="stylesheet" href=(href!(static_files::pico)) />
                <link rel="stylesheet" href=(href!(static_files::loom)) />
                <script src=(href!(static_files::htmx))></script>
                <script src=(href!(static_files::sse))></script>
            </head>
            <body>
                <header>
                    // Pico lays out a `<nav>` with two lists as a bar: the
                    // first on the left, the second on the right.
                    <nav>
                        <ul>
                            <li><strong>"Loom"</strong></li>
                        </ul>
                        if logged_in {
                            <ul>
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

#[page]
async fn home(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <main>
            <form
                method="post"
                hx-post=(href!(add_entry))
                hx-swap="none"
                hx-on:htmx:after-request="
                    const error = this.querySelector('.error');
                    if (event.detail.successful) {
                        this.reset();
                        error.textContent = '';
                    } else {
                        error.textContent = event.detail.xhr.responseText || 'Could not reach Loom.';
                    }
                "
            >
                <textarea name="content" required=""></textarea>
                <button type="submit">"Add"</button>
                <p class="error"></p>
            </form>
            timeline()
        </main>
    })
}

/// Receives the form on the home page.
///
/// The new entry reaches the page through the event stream, so htmx requests
/// get an empty response. Without JavaScript, it redirects back to the home
/// page, so reloading it doesn't send the form again.
#[route(POST)]
async fn add_entry(cx: &Cx, Form(form): Form<HashMap<String, String>>) -> Result<Response> {
    let Some(content) = form.get("content") else {
        return Err(bad_request("missing `content` field").into());
    };

    let entry = match db::entry::add(database(cx), content).await {
        Ok(entry) => entry,
        Err(error @ db::Error::EmptyEntry) => {
            return Err(bad_request(error.to_string()).into());
        }
        Err(error) => {
            eprintln!("Failed to save the entry: {error:?}");
            return Err(internal_server_error(Error::msg("failed to save the entry")).into());
        }
    };
    // Fails only when no event stream is open, which is fine.
    let _ = context::<NewEntries>(cx).0.send(entry);

    if headers(cx).contains_key("hx-request") {
        StatusCode::NO_CONTENT.into_response(cx)
    } else {
        see_other(href!(home).resolve(cx)).into_response(cx)
    }
}
