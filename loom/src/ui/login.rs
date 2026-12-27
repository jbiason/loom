//! The login page. This module maps to `/login`.

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::Form,
        error::{internal_server_error, unauthorized},
        href, page,
        response::Response,
        route,
    },
    session,
    view::{View, view},
};

use super::{Title, navigate, sessions::Sessions};
use crate::config::AccountConfig;

/// The login page.
#[page(with(Title("Loom: Log in")))]
pub(super) async fn login(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <main>
            <h1>"Log in"</h1>
            <form
                method="post"
                action=(href!(log_in))
                hx-post=(href!(log_in))
                hx-swap="none"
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
            </form>
        </main>
    })
}

/// Checks the login form against the account and starts a session.
#[route(POST)]
async fn log_in(cx: &Cx, Form(form): Form<HashMap<String, String>>) -> Result<Response> {
    let account = context::<AccountConfig>(cx);
    let username = form.get("username").map(String::as_str).unwrap_or_default();
    let password = form.get("password").map(String::as_str).unwrap_or_default();

    // The password is checked even when the username is wrong, so a wrong
    // username doesn't answer faster and give it away.
    let password_matches = match account.verify(password) {
        Ok(matches) => matches,
        Err(error) => {
            tracing::error!(%error, "Failed to check the password");
            return Err(internal_server_error(Error::msg("failed to check the password")).into());
        }
    };
    if !password_matches || username != account.username {
        return Err(unauthorized().into());
    }

    let session = session::start(cx).await?;
    context::<Sessions>(cx).add(session);

    navigate(cx, href!(super::home).resolve(cx))
}
