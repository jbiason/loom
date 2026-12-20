//! The first version of the API. This module maps to `/v1`; `health` checks
//! the address and the credentials, `attachments` takes uploads, and
//! `entries` takes the entries.

mod attachments;
mod entries;
mod health;
