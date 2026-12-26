//! Revoking a spinner. This module maps to
//! `/settings/spinners/{spinner_id}/revoke`.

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

/// Revokes the spinner's token, and answers with its row. The spinner stays
/// in the list, and its entries in the timeline.
#[route(POST)]
pub(in crate::ui::settings) async fn revoke(cx: &Cx) -> Result<Response> {
    match db::spinner::revoke(database(cx), *spinner_id(cx)?).await {
        Ok(spinner) => row(cx, &spinner, None).await,
        Err(db::Error::SpinnerNotFound) => Err(not_found().into()),
        Err(error) => Err(failed(&error)),
    }
}
