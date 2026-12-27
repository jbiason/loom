//! Where the spinners keep how far they got,
//! `$XDG_STATE_HOME/loom/spinners/<name>/state.toml`, and the lock that lets
//! only one process at a time run for a name.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::PathBuf,
};

use etcetera::base_strategy::{BaseStrategy, Xdg};

/// Where the state of `name` is.
pub fn path(name: &str) -> PathBuf {
    directory(name).join("state.toml")
}

/// What `lock` answers.
pub enum Lock {
    /// Locked, for as long as the file is open.
    Held(File),

    /// Another process has it.
    Taken,
}

/// Locks `name`. The system lets go of the lock when the process ends,
/// however it ends, so a crash never leaves it locked.
pub fn lock(name: &str) -> io::Result<Lock> {
    let directory = directory(name);
    fs::create_dir_all(&directory)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock::Held(file)),
        Err(TryLockError::WouldBlock) => Ok(Lock::Taken),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// The directory of the state of `name`.
///
/// # Panics
///
/// If the home directory can't be found.
fn directory(name: &str) -> PathBuf {
    Xdg::new()
        .expect("could not find the home directory")
        .state_dir()
        .expect("XDG always has a state directory")
        .join("loom/spinners")
        .join(name)
}
