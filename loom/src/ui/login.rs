//! The login page. This module maps to `/login`.

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        HeaderName, HeaderValue, StatusCode,
        content::Form,
        error::{internal_server_error, see_other},
        href, page,
        request::headers,
        response::{IntoResponse, Response, response_headers},
        route,
    },
    session,
    view::{View, view},
};

use super::{sessions::Sessions, static_files};
use crate::config::Account;

#[page]
pub(super) async fn login(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html>
            <head>
                <title>"Loom: Log in"</title>
                <script src=(href!(static_files::htmx))></script>
            </head>
            <body>
                <h1>"Loom"</h1>
                <form
                    method="post"
                    action=(href!(log_in))
                    hx-post=(href!(log_in))
                    hx-swap="none"
                    hx-on:htmx:after-request="
                        if (!event.detail.successful) {
                            this.querySelector('.error').textContent =
                                event.detail.xhr.responseText || 'Could not reach Loom.';
                        }
                    "
                >
                    <label>
                        "Username"
                        <input name="username" autocomplete="username" required="" />
                    </label>
                    <label>
                        "Password"
                        <input
                            name="password"
                            type="password"
                            autocomplete="current-password"
                            required=""
                        />
                    </label>
                    <button type="submit">"Log in"</button>
                    <p class="error"></p>
                </form>
            </body>
        </html>
    })
}

/// Checks the login form against the account and starts a session.
#[route(POST)]
async fn log_in(cx: &Cx, Form(form): Form<HashMap<String, String>>) -> Result<Response> {
    let account = context::<Account>(cx);
    let username = form.get("username").map(String::as_str).unwrap_or_default();
    let password = form.get("password").map(String::as_str).unwrap_or_default();

    // The password is checked even when the username is wrong, so a wrong
    // username doesn't answer faster and give it away.
    let password_matches = match account.verify(password) {
        Ok(matches) => matches,
        Err(error) => {
            eprintln!("Failed to check the password: {error}");
            return Err(internal_server_error(Error::msg("failed to check the password")).into());
        }
    };
    if !password_matches || username != account.username {
        // The message is shown on the page as is.
        return (StatusCode::UNAUTHORIZED, "Wrong username or password.").into_response(cx);
    }

    let session = session::start(cx).await?;
    context::<Sessions>(cx).add(session);

    let home = href!(super::home).resolve(cx);
    if headers(cx).contains_key("hx-request") {
        // htmx loads this page as a full page, leaving the login page.
        response_headers(cx).append(
            HeaderName::from_static("hx-redirect"),
            HeaderValue::from_str(&home)?,
        );
        StatusCode::NO_CONTENT.into_response(cx)
    } else {
        see_other(home).into_response(cx)
    }
}
