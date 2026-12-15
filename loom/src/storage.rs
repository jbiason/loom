//! Attached files on disk.
//!
//! Each file is named after the SHA-256 of its content, so the same content
//! is stored once however many times it's attached, and a file never changes
//! once written. The names are split into two levels of directories
//! (`ab/cd/abcd...`), so no directory gets too large.
//!
//! A file is written before its database row (see `db::attachment::add`), so
//! a crash can leave a file without a row, which is harmless, but never a row
//! without its file.
//!
//! Files nothing uses anymore are removed by `cleanup::sweep`. Adding and
//! removing files are kept apart by a read-write lock (see
//! `lock_for_adding`), so a sweep can't remove a file an upload just found
//! already stored, before the upload adds its rows.

use std::{
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};
use tokio::{
    fs,
    io::AsyncWriteExt,
    sync::{RwLock, RwLockReadGuard, RwLockWriteGuard},
};

/// Where the files are stored.
pub struct Storage {
    root: PathBuf,
    /// Shared by uploads, exclusive for sweeps (see `lock_for_adding`).
    lock: RwLock<()>,
}

impl Storage {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            lock: RwLock::new(()),
        }
    }

    /// To hold while adding a file: from storing it to adding its rows.
    ///
    /// It's the lock's *read* side, although adding writes to the disk:
    /// what matters is who can go at the same time. Any number of uploads
    /// can (they never remove anything), so they share it; a sweep can't,
    /// so it takes the write side (`lock_for_removing`), and uploads wait
    /// only while one runs.
    pub async fn lock_for_adding(&self) -> RwLockReadGuard<'_, ()> {
        self.lock.read().await
    }

    /// To hold while removing files: no upload runs meanwhile.
    pub async fn lock_for_removing(&self) -> RwLockWriteGuard<'_, ()> {
        self.lock.write().await
    }

    /// Where the file with this hash is (or would be) stored.
    pub fn path(&self, sha256: &str) -> PathBuf {
        self.root
            .join(&sha256[0..2])
            .join(&sha256[2..4])
            .join(sha256)
    }

    /// Stores `content`, if it isn't stored already, and returns its SHA-256
    /// in lowercase hex.
    ///
    /// The content is written to a temporary file in the same directory and
    /// then renamed, so a file under its final name is always complete.
    pub async fn store(&self, content: &[u8]) -> io::Result<String> {
        let sha256 = hex(&Sha256::digest(content));
        let path = self.path(&sha256);
        if fs::try_exists(&path).await? {
            return Ok(sha256);
        }

        let dir = path.parent().expect("a stored file is inside a directory");
        fs::create_dir_all(dir).await?;
        let temporary = temporary_path(dir, &sha256);
        let written = write(&temporary, content).await;
        let renamed = match written {
            Ok(()) => fs::rename(&temporary, &path).await,
            Err(error) => Err(error),
        };
        if let Err(error) = renamed {
            let _ = fs::remove_file(&temporary).await;
            return Err(error);
        }
        Ok(sha256)
    }

    /// Removes the file with this hash. One that is already gone counts as
    /// removed.
    pub async fn remove(&self, sha256: &str) -> io::Result<()> {
        match fs::remove_file(self.path(sha256)).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

/// Writes `content` to a new file, and waits until it's on the disk.
async fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create_new(path).await?;
    file.write_all(content).await?;
    file.sync_all().await
}

/// A name for a temporary file, unique to this upload, so two uploads of the
/// same content at once don't write to the same file.
fn temporary_path(dir: &Path, sha256: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{sha256}.{}.{count}.tmp", process::id()))
}

/// Bytes as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use tokio::fs;

    use super::Storage;

    /// An empty directory for one test.
    async fn root(test: &str) -> std::path::PathBuf {
        let root = env::temp_dir().join(format!("loom-storage-{test}-{}", process::id()));
        let _ = fs::remove_dir_all(&root).await;
        root
    }

    #[tokio::test]
    async fn stores_by_hash() {
        let root = root("stores_by_hash").await;
        let storage = Storage::new(root.clone());

        let sha256 = storage.store(b"hello").await.unwrap();
        assert_eq!(
            sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(
            storage.path(&sha256),
            root.join("2c").join("f2").join(&sha256)
        );
        assert_eq!(fs::read(storage.path(&sha256)).await.unwrap(), b"hello");

        fs::remove_dir_all(&root).await.unwrap();
    }

    #[tokio::test]
    async fn same_content_is_stored_once() {
        let root = root("same_content_is_stored_once").await;
        let storage = Storage::new(root.clone());

        let first = storage.store(b"hello").await.unwrap();
        let second = storage.store(b"hello").await.unwrap();
        assert_eq!(first, second);

        // Only the file itself: no temporary file left behind.
        let dir = storage.path(&first).parent().unwrap().to_owned();
        let mut entries = fs::read_dir(&dir).await.unwrap();
        let mut names = Vec::new();
        while let Some(entry) = entries.next_entry().await.unwrap() {
            names.push(entry.file_name());
        }
        assert_eq!(names, [first.as_str()]);

        fs::remove_dir_all(&root).await.unwrap();
    }
}
