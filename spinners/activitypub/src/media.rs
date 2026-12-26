//! The files attached to a post, and downloading them.

use std::io::Read;

use loom_client::{
    MAX_UPLOAD,
    reqwest::{
        self, Url,
        blocking::{Client, Response},
    },
};
use serde::Deserialize;

use crate::{markdown, server};

/// A file attached to a post.
#[derive(Debug, Deserialize)]
pub struct Media {
    /// `image`, `video`, `gifv`, `audio` or `unknown`.
    #[serde(rename = "type")]
    kind: String,
    /// Empty while the server still works on it.
    pub url: Option<String>,
}

/// A downloaded file.
#[derive(Debug)]
pub struct File {
    pub content_type: String,
    pub content: Vec<u8>,
}

/// Why a file couldn't be downloaded.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server has a problem, or didn't answer: it may work later.
    #[error("{0}")]
    Temporary(String),
    /// It would fail again: the file is too large, gone, or not one.
    #[error("{0}")]
    Permanent(String),
}

impl Media {
    /// What it is, for the user.
    fn label(&self) -> &'static str {
        match self.kind.as_str() {
            "image" => "Image",
            "video" | "gifv" => "Video",
            "audio" => "Audio",
            _ => "File",
        }
    }

    /// The name to give the file in Loom ("Image 2.jpg"), numbered if there
    /// are others. The servers only have random names for them.
    pub fn file_name(&self, number: Option<usize>) -> String {
        let mut name = self.label().to_owned();
        if let Some(number) = number {
            name.push_str(&format!(" {number}"));
        }
        if let Some(extension) = self.url.as_deref().and_then(extension) {
            name.push_str(&format!(".{extension}"));
        }
        name
    }

    /// A link to it in Markdown, if it has an address.
    pub fn link(&self) -> Option<String> {
        Some(markdown::link(self.label(), self.url.as_deref()?))
    }
}

/// Downloads files. It's apart from `Server`, since they may be on another
/// host, which must not get the login; and redirects are followed.
pub struct Downloader {
    client: Client,
}

impl Downloader {
    /// For the files of the server at `server_url`: only from `https://`
    /// addresses, unless the server itself isn't on one (for testing).
    pub fn new(server_url: &str) -> Self {
        let client = loom_client::http_client()
            .https_only(server_url.starts_with("https://"))
            .build()
            .expect("the client's settings are valid");
        Self { client }
    }

    /// Downloads the file at `url`, if Loom would take it.
    pub fn download(&self, url: &str) -> Result<File, Error> {
        let response = server::send_waiting(self.client.get(url)).map_err(|error| {
            let reason = server::reason(&error);
            // A bad address, or one that leads to another that's bad.
            if error.is_builder() || error.is_redirect() {
                Error::Permanent(reason)
            } else {
                Error::Temporary(reason)
            }
        })?;

        let status = response.status();
        if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::Temporary(format!("the server answered {status}")));
        }
        if !status.is_success() {
            return Err(Error::Permanent(format!("the server answered {status}")));
        }
        let content_type = content_type(&response, url);
        if !["image/", "video/", "audio/"]
            .iter()
            .any(|kind| content_type.starts_with(kind))
        {
            return Err(Error::Permanent(format!(
                "it isn't a media file, but {content_type}"
            )));
        }
        let content = read(response)?;
        Ok(File {
            content_type,
            content,
        })
    }
}

/// Reads the file, up to what Loom takes. The size the server gives is only
/// to stop early: it may give none.
fn read(response: Response) -> Result<Vec<u8>, Error> {
    let too_large = || {
        Error::Permanent(format!(
            "it's over {} MB, the most Loom takes",
            MAX_UPLOAD / (1024 * 1024)
        ))
    };
    let max = MAX_UPLOAD as u64;
    if response.content_length().is_some_and(|size| size > max) {
        return Err(too_large());
    }
    // Read in pieces, each with its own time limit: a slow download is fine,
    // one that stops isn't.
    let mut content = Vec::new();
    response
        .take(max + 1)
        .read_to_end(&mut content)
        .map_err(|error| Error::Temporary(format!("the download stopped: {error}")))?;
    if content.len() > MAX_UPLOAD {
        return Err(too_large());
    }
    Ok(content)
}

/// The type the server gives the file, or the one its extension says if the
/// server doesn't know.
fn content_type(response: &Response, url: &str) -> String {
    let sent = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match sent.as_str() {
        "" | "application/octet-stream" | "binary/octet-stream" | "application/ogg" => {
            loom_client::content_type(&extension(url).unwrap_or_default()).to_owned()
        }
        // Not a real type, but Pixelfed takes it.
        "image/jpg" => "image/jpeg".to_owned(),
        _ => sent,
    }
}

/// The extension of the file at `url`, in lowercase, if it has one.
fn extension(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let (name, extension) = url.path().rsplit('/').next()?.rsplit_once('.')?;
    let valid = !name.is_empty()
        && (1..=5).contains(&extension.len())
        && extension.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| extension.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files() {
        let name = |kind: &str, url: &str, number| {
            Media {
                kind: kind.to_owned(),
                url: Some(url.to_owned()),
            }
            .file_name(number)
        };
        assert_eq!(
            name("image", "https://a.example/1f/3b.JPG?v=1.2", None),
            "Image.jpg"
        );
        assert_eq!(
            name("gifv", "https://a.example/x.mp4", Some(2)),
            "Video 2.mp4"
        );
        for url in ["https://a.example/x", "https://a.example/.hidden", "", "x"] {
            assert_eq!(name("unknown", url, None), "File", "{url}");
        }
    }
}
