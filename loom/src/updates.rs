//! The changes to entries and threads, sent to every open event stream
//! (see `ui::events`), whether they were made in the web interface or
//! through the API.

use tokio::sync::broadcast;

use crate::db;

/// Every change the open event streams need to know about. Clones send on
/// the same channel, so the web interface and the API can each have one.
#[derive(Clone)]
pub struct Updates(pub broadcast::Sender<Update>);

impl Updates {
    /// A new channel. Only the newest few updates wait for slow event
    /// streams; one that falls further behind misses some.
    pub fn new() -> Self {
        Self(broadcast::channel(16).0)
    }
}

/// A change sent through `Updates`.
#[derive(Clone)]
pub enum Update {
    /// An entry was saved, in this thread, with these attachments.
    NewEntry(
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    ),

    /// An entry was edited; it holds the entry as saved, its thread and
    /// attachments.
    EntryChanged(
        db::entry::Model,
        db::thread::Model,
        Vec<db::attachment::WithFile>,
    ),

    /// The entry with this id was deleted.
    EntryDeleted(i32),

    /// A thread was added.
    ThreadAdded(db::thread::Model),

    /// A thread was renamed or recolored; it holds the thread as saved.
    ThreadChanged(db::thread::Model),

    /// The thread with this id was deleted, after moving its entries to
    /// `moved_to`, or with them if there's none.
    ThreadDeleted {
        id: i32,
        moved_to: Option<db::thread::Model>,
    },
}
