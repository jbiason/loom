//! Adding an uploaded file: storing it, making its thumbnail, and saving its
//! row, the same way whether it comes from the web interface or the API.
//! The attachment belongs to no entry until one is saved with its id.

use std::{
    fmt,
    num::{NonZeroU32, ParseIntError},
    str::FromStr,
};

use serde::{Deserialize, Serialize};
use tokio_stream::StreamExt;
use topcoat::{
    Result as RouteResult,
    context::{Cx, context},
    router::{
        Body, BodyLimit, Next, error::content_too_large, request::headers, response::Response,
    },
};

use crate::{
    db::{self, attachment},
    storage::Storage,
    thumbnail,
};

/// The largest file that can be uploaded, in megabytes (see `--bead-limit`).
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Limit(NonZeroU32);

impl Default for Limit {
    fn default() -> Self {
        Self(const { NonZeroU32::new(30).unwrap() })
    }
}

impl Limit {
    /// In megabytes, as it's configured.
    pub fn megabytes(self) -> u32 {
        self.0.get()
    }

    /// In bytes, for comparing with a file's size.
    pub fn bytes(self) -> usize {
        usize::try_from(self.0.get())
            .unwrap_or(usize::MAX)
            .saturating_mul(1024 * 1024)
    }
}

impl FromStr for Limit {
    type Err = ParseIntError;

    fn from_str(megabytes: &str) -> Result<Self, ParseIntError> {
        megabytes.parse().map(Self)
    }
}

/// As "30 MB".
impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} MB", self.0)
    }
}

/// Runs an upload's route with the `Limit` in the context, for the layers of
/// the web interface's and the API's. It isn't in the routes' own attributes,
/// since the command line gives it.
///
/// A request that says it's over the limit is refused right away (`413`),
/// but what's still coming is read, and thrown away: if the connection were
/// closed on whoever is sending it, they would often see only that, and not
/// the answer.
pub async fn with_limit(cx: &Cx, body: Body, next: Next<'_>) -> RouteResult<Response> {
    let limit = context::<Limit>(cx).bytes();
    let size = headers(cx)
        .get("content-length")
        .and_then(|size| size.to_str().ok()?.parse::<usize>().ok());
    if size.is_some_and(|size| size > limit) {
        let mut rest = body.into_data_stream();
        tokio::spawn(async move { while let Some(Ok(_)) = rest.next().await {} });
        return Err(content_too_large().into());
    }
    next.run(&cx.with(BodyLimit::max(limit)), body).await
}

/// Why an upload couldn't be added.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the file is empty")]
    Empty,
    #[error("failed to store the file")]
    Store(#[source] std::io::Error),
    #[error("failed to save the attachment")]
    Save(#[source] db::Error),
}

/// Stores the file `content`, named `name` as sent (see `display_name`),
/// of the type `content_type` (`application/octet-stream` if none), and
/// returns its new attachment, with its file (which keeps the type it was
/// first uploaded with, if this content was stored before).
///
/// An image (of the types in `thumbnail::TYPES`) also gets its thumbnail,
/// before this returns, so a card has it right away. If it can't be made,
/// the upload still succeeds: the card then shows the image itself.
pub async fn add<C>(
    db: &sea_orm::DatabaseConnection,
    storage: &Storage,
    name: Option<&str>,
    content_type: Option<&str>,
    content: C,
) -> Result<attachment::WithFile, Error>
where
    C: AsRef<[u8]> + Clone + Send + 'static,
{
    if content.as_ref().is_empty() {
        return Err(Error::Empty);
    }
    let name = display_name(name);
    let content_type = content_type
        .unwrap_or("application/octet-stream")
        .trim()
        .to_ascii_lowercase();

    // The read side of the lock, although this writes: uploads can run
    // together, only a sweep (which removes files) can't run meanwhile. See
    // `Storage::lock_for_adding`.
    let _adding = storage.lock_for_adding().await;
    let sha256 = storage
        .store(content.as_ref())
        .await
        .inspect_err(|error| tracing::error!(?error, "Failed to store the file"))
        .map_err(Error::Store)?;
    if thumbnail::TYPES.contains(&content_type.as_str()) {
        add_thumbnail(storage, &sha256, content.clone()).await;
    }
    let size = i64::try_from(content.as_ref().len()).unwrap_or(i64::MAX);
    attachment::add(db, &sha256, &content_type, size, &name)
        .await
        .inspect_err(|error| tracing::error!(?error, "Failed to save the attachment"))
        .map_err(Error::Save)
}

/// Makes the thumbnail of the image `content`, with this hash, and stores
/// it, unless it's stored already. Failures are logged, not returned: the
/// image itself can stand in for its thumbnail.
///
/// The caller holds the storage's lock for adding.
pub async fn add_thumbnail(
    storage: &Storage,
    sha256: &str,
    content: impl AsRef<[u8]> + Send + 'static,
) {
    if storage.find_thumbnail(sha256).await.is_some() {
        return;
    }
    // Decoding a big photo takes a while: away from the tasks serving
    // requests.
    let made = tokio::task::spawn_blocking(move || thumbnail::make(content.as_ref())).await;
    let (thumbnail, kind) = match made {
        Ok(Ok(made)) => made,
        Ok(Err(error)) => {
            tracing::warn!(%error, sha256 = %sha256, "Failed to make a thumbnail");
            return;
        }
        Err(error) => {
            tracing::error!(?error, sha256 = %sha256, "Failed to make a thumbnail");
            return;
        }
    };
    if let Err(error) = storage.store_thumbnail(sha256, kind, &thumbnail).await {
        tracing::error!(?error, sha256 = %sha256, "Failed to store a thumbnail");
    }
}

/// The name to show for an uploaded file: the file name as sent, without any
/// directories or control characters, or "file" if nothing is left.
fn display_name(sent: Option<&str>) -> String {
    let name = sent.unwrap_or_default();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    match name.trim() {
        "" => "file".to_owned(),
        name => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Limit, display_name};

    #[test]
    fn display_names() {
        assert_eq!(display_name(Some("beach.jpg")), "beach.jpg");
        assert_eq!(display_name(Some("../../etc/passwd")), "passwd");
        assert_eq!(display_name(Some("C:\\Photos\\beach.jpg")), "beach.jpg");
        assert_eq!(display_name(Some(" a\u{0}b\n.txt ")), "ab.txt");
        assert_eq!(display_name(Some("photos/")), "file");
        assert_eq!(display_name(None), "file");
    }

    #[test]
    fn reads_limits_in_megabytes() {
        let limit: Limit = "30".parse().unwrap();
        assert_eq!(limit.bytes(), 30 * 1024 * 1024);
        assert_eq!(limit.to_string(), "30 MB");
        for wrong in ["0", "-1", "1.5", "30MB", ""] {
            assert!(wrong.parse::<Limit>().is_err(), "{wrong:?}");
        }
    }
}
