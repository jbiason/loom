//! Logging out. This module maps to `/logout`.

use topcoat::{
    Result,
    context::{Cx, context},
    router::{href, response::Response, route},
    session,
};

use super::{login, navigate, sessions::Sessions};

/// Ends the session and goes to the login page.
#[route(POST)]
pub(super) async fn logout(cx: &Cx) -> Result<Response> {
    // Tells the browser to drop the cookie, and gives back the session to
    // forget.
    if let Some(hash) = session::stop(cx).await? {
        context::<Sessions>(cx).remove(&hash);
    }
    navigate(cx, href!(login::login).resolve(cx))
}
