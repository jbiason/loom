//! Removing attachments and files nothing uses anymore.
//!
//! Removing a bead, deleting a knot or deleting a thread only deletes rows:
//! files are left on disk, possibly still used by another attachment. A
//! sweep removes what's left over (and the files' thumbnails), once, when
//! Loom starts.

use std::time::{Duration, SystemTime};

use sea_orm::{DatabaseConnection, TransactionTrait, prelude::DateTimeUtc};
use tracing::{error, info, warn};

use crate::{db, storage::Storage};

/// How long an upload may wait for its knot to be saved.
const UNATTACHED_UPLOADS_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// Deletes the uploads left without a knot for longer than
/// `UNATTACHED_UPLOADS_KEPT`, then the files no attachment uses: their rows,
/// and then their files on disk.
///
/// Failures are reported, not returned: whatever is left is removed by the
/// next sweep.
pub async fn sweep(db: &DatabaseConnection, storage: &Storage) {
    let _removing = storage.lock_for_removing().await;

    let before = DateTimeUtc::from(SystemTime::now() - UNATTACHED_UPLOADS_KEPT);
    let deleted = async {
        let txn = db.begin().await.map_err(db::Error::DeleteAttachments)?;
        let uploads = db::attachment::delete_unattached(&txn, before).await?;
        let files = db::file::delete_unused(&txn).await?;
        txn.commit().await.map_err(db::Error::DeleteAttachments)?;
        Ok::<_, db::Error>((uploads, files))
    };
    let (uploads, files) = match deleted.await {
        Ok(deleted) => deleted,
        Err(error) => {
            error!(?error, "Failed to delete unused attachments");
            return;
        }
    };

    // The rows are gone first: a file left behind by a failure here is
    // harmless, and the next sweep doesn't see it anymore (a full check of
    // the disk would).
    for sha256 in &files {
        if let Err(error) = storage.remove(sha256).await {
            warn!(%error, sha256, "Failed to remove the file");
        }
    }
    if uploads > 0 || !files.is_empty() {
        info!(
            "Removed {uploads} unattached uploads and {} unused files",
            files.len()
        );
    }
}
