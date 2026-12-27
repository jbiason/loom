//! Logged-in sessions, kept in memory, so restarting Loom logs everyone out.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use topcoat::session::{Session, TokenHash};

/// The sessions started with `topcoat::session::start`, by token hash, with
/// when each one expires.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<TokenHash, SystemTime>>);

impl Sessions {
    /// Records a new session.
    pub fn add(&self, session: Session) {
        self.lock().insert(session.token_hash, session.expires_at);
    }

    /// Whether the session exists and hasn't expired. An expired session is
    /// removed.
    pub fn is_valid(&self, hash: &TokenHash) -> bool {
        let mut sessions = self.lock();
        match sessions.get(hash) {
            Some(expires_at) if *expires_at > SystemTime::now() => true,
            Some(_) => {
                sessions.remove(hash);
                false
            }
            None => false,
        }
    }

    /// Forgets a session, e.g. on logout.
    pub fn remove(&self, hash: &TokenHash) {
        self.lock().remove(hash);
    }

    /// The sessions, locked.
    fn lock(&self) -> MutexGuard<'_, HashMap<TokenHash, SystemTime>> {
        // A panic while holding the lock can't leave the map half-changed,
        // so it's safe to keep using it.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
