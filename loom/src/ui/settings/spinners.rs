//! Managing spinners: their rows in the settings page, and the requests that
//! change them. This module maps to `/settings/spinners`; `spinner_id`
//! handles a single spinner.

mod spinner_id;

use std::collections::HashMap;

use topcoat::{
    Error, Result,
    context::{Cx, context},
    router::{
        content::{Form, Html},
        error::{bad_request, internal_server_error},
        href,
        response::{IntoResponse, Response},
        route,
    },
    view::{View, component, view},
};

use crate::{
    db,
    ui::{database, dates::DateFormatter, render},
};

/// A spinner in the list: its name, its source, when it was last seen, and
/// the buttons that replace its token or revoke it, which answer with the
/// row to put in its place. `token` is its token, only when it was just
/// made: Loom keeps only its hash, so it can't be shown again.
#[component]
pub async fn spinner_row(
    cx: &Cx,
    spinner: &db::spinner::Model,
    token: Option<&str>,
) -> Result<impl View> {
    let revoked = spinner.token_hash.is_none();
    let status = match &spinner.last_seen {
        _ if revoked => "Revoked".to_owned(),
        Some(date) => format!(
            "Last seen {}",
            context::<DateFormatter>(cx).day_and_time(date)
        ),
        None => "Never seen".to_owned(),
    };
    // Nothing stops working when a revoked spinner gets a token.
    let confirm_new = (!revoked).then(|| {
        format!(
            "Make a new token for \"{}\"? The one it uses now stops working.",
            spinner.name
        )
    });
    let confirm_revoke = format!(
        "Revoke \"{}\"? It can't send knots anymore; the ones it sent stay.",
        spinner.name
    );

    Ok(view! {
        <li>
            <span class="name">
                (&spinner.name)
                <small>(&spinner.source) " · " (status)</small>
            </span>
            <button
                type="button"
                hx-post=(href!(spinner_id::token::new_token, spinner_id: spinner.id))
                hx-target="closest li"
                hx-swap="outerHTML"
                hx-confirm=(confirm_new)
            >
                "New token"
            </button>
            if !revoked {
                <button
                    type="button"
                    hx-post=(href!(spinner_id::revoke::revoke, spinner_id: spinner.id))
                    hx-target="closest li"
                    hx-swap="outerHTML"
                    hx-confirm=(confirm_revoke)
                >
                    "Revoke"
                </button>
            }
            if let Some(token) = token {
                <label class="token">
                    "Its token. Copy it now: it's shown only this once."
                    <input readonly="" value=(token) hx-on:focus="this.select()" />
                </label>
            }
        </li>
    })
}

/// Adds a spinner named as in the form, and answers with its row, with its
/// token.
#[route(POST)]
pub(super) async fn add_spinner(
    cx: &Cx,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let Some(name) = form.get("name") else {
        return Err(bad_request("missing `name` field").into());
    };
    match db::spinner::add(database(cx), name).await {
        Ok((spinner, token)) => row(cx, &spinner, Some(&token)).await,
        Err(
            error @ (db::Error::EmptySpinnerName
            | db::Error::InvalidSpinnerName
            | db::Error::SourceTaken(_)),
        ) => Err(bad_request(error.to_string()).into()),
        Err(error) => Err(failed(&error)),
    }
}

/// Answers with a spinner's row (see `spinner_row`).
async fn row(cx: &Cx, spinner: &db::spinner::Model, token: Option<&str>) -> Result<Response> {
    Html(render(cx, view! { spinner_row(spinner: spinner, token: token) }).await?).into_response(cx)
}

/// A `500` for a spinner that couldn't be saved, logged.
fn failed(error: &db::Error) -> Error {
    tracing::error!(?error, "Failed to save the spinner");
    internal_server_error(Error::msg("failed to save the spinner")).into()
}
