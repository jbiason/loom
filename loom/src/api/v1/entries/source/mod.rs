//! The entries one spool or spinner sent. This module maps to
//! `/v1/entries/{source}`, where `source` is its name (such as "dayone").

mod external_id;

use topcoat::router::module_param;

module_param!(pub source: String else bad_request);
