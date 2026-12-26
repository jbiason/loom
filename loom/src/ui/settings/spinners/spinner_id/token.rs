//! A spinner's token. This module maps to
//! `/settings/spinners/{spinner_id}/token`.

use topcoat::{
    Result,
    context::Cx,
    router::{error::not_found, response::Response, route},
};

use super::{
    super::{failed, row},
    spinner_id,
};
use crate::{db, ui::database};

/// Gives the spinner a new token, and answers with its row, with the token.
/// The old one stops working; a revoked spinner works again.
#[route(POST)]
pub(in crate::ui::settings) async fn new_token(cx: &Cx) -> Result<Response> {
    match db::spinner::new_token(database(cx), *spinner_id(cx)?).await {
        Ok((spinner, token)) => row(cx, &spinner, Some(&token)).await,
        Err(db::Error::SpinnerNotFound) => Err(not_found().into()),
        Err(error) => Err(failed(&error)),
    }
}
