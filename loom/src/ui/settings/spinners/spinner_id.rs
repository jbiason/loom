//! A single spinner. This module maps to
//! `/settings/spinners/{spinner_id}`; `token` gives it a new token, and
//! `revoke` takes it away.

pub(super) mod revoke;
pub(super) mod token;

use topcoat::router::module_param;

module_param!(pub spinner_id: i32 else bad_request);
