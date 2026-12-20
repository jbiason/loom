//! Entries sent through the API. This module maps to `/v1/entries`; an
//! entry is known by the spool or spinner that sent it (`source`) and its id
//! there (`source::external_id`).

mod source;
