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
//! Thumbnails of images (see `thumbnail`) are kept in a tree of their own,
//! laid out the same way, named after their image's hash with an extension
//! for their type (`ab/cd/abcd....jpg`). They can always be made again, so
//! that tree can be deleted at any time.
//!
//! Files nothing uses anymore are removed by `cleanup::sweep`, with their
//! thumbnails. Adding and
//! removing files are kept apart by a read-write lock (see
//! `lock_for_adding`), so a sweep can't remove a file an upload just found
//! already stored, before the upload adds its rows.

use std::{
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
    process,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};

use crate::thumbnail::Kind;
use tokio::{
    fs,
    io::AsyncWriteExt,
    sync::{RwLock, RwLockReadGuard, RwLockWriteGuard},
};

/// Where the files are stored. Clones share the lock, so the web interface
/// and the API can each have one.
#[derive(Clone)]
pub struct Storage {
    root: PathBuf,

    /// Where the thumbnails are stored.
    thumbnails: PathBuf,

    /// Shared by uploads, exclusive for sweeps (see `lock_for_adding`).
    lock: Arc<RwLock<()>>,
}

impl Storage {
    /// Stores the files in `root`, and their thumbnails in `thumbnails`.
    pub fn new(root: PathBuf, thumbnails: PathBuf) -> Self {
        Self {
            root,
            thumbnails,
            lock: Arc::new(RwLock::new(())),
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
        split(&self.root, sha256).join(sha256)
    }

    /// Where the thumbnail of the image with this hash is (or would be)
    /// stored, if it's of this kind.
    pub fn thumbnail_path(&self, sha256: &str, kind: Kind) -> PathBuf {
        split(&self.thumbnails, sha256).join(format!("{sha256}.{}", kind.extension()))
    }

    /// Stores `content`, if it isn't stored already, and returns its SHA-256
    /// in lowercase hex.
    ///
    /// The content is written to a temporary file in the same directory and
    /// then renamed, so a file under its final name is always complete.
    pub async fn store(&self, content: &[u8]) -> io::Result<String> {
        let sha256 = hex(&Sha256::digest(content));
        let path = self.path(&sha256);
        if !fs::try_exists(&path).await? {
            write_new(&path, &sha256, content).await?;
        }
        Ok(sha256)
    }

    /// The kind of the stored thumbnail of the image with this hash, if
    /// there is one. A failure to check counts as none.
    pub async fn find_thumbnail(&self, sha256: &str) -> Option<Kind> {
        for kind in [Kind::Jpeg, Kind::Png] {
            if fs::try_exists(self.thumbnail_path(sha256, kind))
                .await
                .unwrap_or(false)
            {
                return Some(kind);
            }
        }
        None
    }

    /// Stores the thumbnail `content`, of this kind, of the image with this
    /// hash, if there isn't one already. Written like the files (see
    /// `store`), so a thumbnail under its final name is always complete.
    pub async fn store_thumbnail(
        &self,
        sha256: &str,
        kind: Kind,
        content: &[u8],
    ) -> io::Result<()> {
        let path = self.thumbnail_path(sha256, kind);
        if !fs::try_exists(&path).await? {
            write_new(&path, sha256, content).await?;
        }
        Ok(())
    }

    /// Removes the file with this hash, and its thumbnail if it has one. One
    /// that is already gone counts as removed.
    pub async fn remove(&self, sha256: &str) -> io::Result<()> {
        for path in [
            self.thumbnail_path(sha256, Kind::Jpeg),
            self.thumbnail_path(sha256, Kind::Png),
            self.path(sha256),
        ] {
            match fs::remove_file(path).await {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
        Ok(())
    }
}

/// The directory under `root` for the file named after `sha256`: two levels,
/// from its first four characters.
fn split(root: &Path, sha256: &str) -> PathBuf {
    root.join(&sha256[0..2]).join(&sha256[2..4])
}

/// Writes `content` to `path`, through a temporary file in the same
/// directory that is then renamed, so `path` only ever holds the whole
/// content. `sha256` names the temporary file.
async fn write_new(path: &Path, sha256: &str, content: &[u8]) -> io::Result<()> {
    let dir = path.parent().expect("a stored file is inside a directory");
    fs::create_dir_all(dir).await?;
    let temporary = temporary_path(dir, sha256);
    let written = write(&temporary, content).await;
    let renamed = match written {
        Ok(()) => fs::rename(&temporary, path).await,
        Err(error) => Err(error),
    };
    if let Err(error) = renamed {
        let _ = fs::remove_file(&temporary).await;
        return Err(error);
    }
    Ok(())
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
pub(crate) fn hex(bytes: &[u8]) -> String {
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
    use crate::thumbnail::Kind;

    /// An empty directory for one test.
    async fn root(test: &str) -> std::path::PathBuf {
        let root = env::temp_dir().join(format!("loom-storage-{test}-{}", process::id()));
        let _ = fs::remove_dir_all(&root).await;
        root
    }

    #[tokio::test]
    async fn stores_by_hash() {
        let root = root("stores_by_hash").await;
        let storage = Storage::new(root.clone(), root.join("thumbnails"));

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
        let storage = Storage::new(root.clone(), root.join("thumbnails"));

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

    #[tokio::test]
    async fn removes_thumbnails_with_their_file() {
        let root = root("removes_thumbnails_with_their_file").await;
        let thumbnails = root.join("thumbnails");
        let storage = Storage::new(root.join("files"), thumbnails.clone());

        let sha256 = storage.store(b"hello").await.unwrap();
        storage
            .store_thumbnail(&sha256, Kind::Jpeg, b"small hello")
            .await
            .unwrap();
        let thumbnail = storage.thumbnail_path(&sha256, Kind::Jpeg);
        assert_eq!(
            thumbnail,
            thumbnails
                .join("2c")
                .join("f2")
                .join(format!("{sha256}.jpg"))
        );
        assert_eq!(fs::read(&thumbnail).await.unwrap(), b"small hello");

        // The PNG thumbnail doesn't exist; that's fine.
        storage.remove(&sha256).await.unwrap();
        assert!(!fs::try_exists(&thumbnail).await.unwrap());
        assert!(!fs::try_exists(storage.path(&sha256)).await.unwrap());

        fs::remove_dir_all(&root).await.unwrap();
    }
}
