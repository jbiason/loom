//! YouTube's public service with the names of a video and its channel (oEmbed,
//! <https://oembed.com>). It needs no key, and is only asked about the videos
//! of add-ons that use YouTube's ids, such as YouTubio.

use loom_client::reqwest::{StatusCode, Url, blocking::Client};
use serde::Deserialize;

use crate::stremio::reason;

const ADDRESS: &str = "https://www.youtube.com/oembed";

/// Why a request to YouTube failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach YouTube: {0}")]
    Unreachable(String),

    /// It answered with something this program doesn't know how to read.
    #[error("YouTube answered ({0}), but not as expected")]
    Unexpected(StatusCode),
}

pub struct YouTube {
    client: Client,
}

impl YouTube {
    /// Nothing is sent yet.
    pub fn new() -> Self {
        Self {
            client: loom_client::http_client()
                .build()
                .expect("the client's settings are valid"),
        }
    }

    /// The name of the channel of the title with this id in Stremio. `None` if
    /// it isn't a video from YouTube, or if YouTube doesn't tell, such as for
    /// one that is private or was deleted.
    pub fn channel(&self, title: &str) -> Result<Option<String>, Error> {
        let Some(link) = link(title) else {
            return Ok(None);
        };
        let url = Url::parse_with_params(ADDRESS, [("format", "json"), ("url", &link)])
            .expect("only the parameters vary, and they're encoded");
        let response = self
            .client
            .get(url)
            .send()
            .map_err(|error| Error::Unreachable(reason(&error)))?;
        let status = response.status();
        if matches!(
            status,
            StatusCode::BAD_REQUEST
                | StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
        ) {
            tracing::debug!(%status, title, "YouTube doesn't tell the channel");
            return Ok(None);
        }
        let body = response
            .text()
            .map_err(|error| Error::Unreachable(reason(&error)))?;
        let channel = read(&body).map_err(|error| {
            tracing::debug!(%status, %error, title, "Got an answer that can't be read");
            Error::Unexpected(status)
        })?;
        tracing::debug!(title, channel, "Got a video's channel");
        Ok(Some(channel))
    }
}

/// The page of the video on YouTube, if the title with this id in Stremio is
/// one.
pub fn link(title: &str) -> Option<String> {
    video(title).map(|id| format!("https://www.youtube.com/watch?v={id}"))
}

/// YouTube's id for the video, from the one of its title in Stremio
/// ("yt_id:dQw4w9WgXcQ"). Channels have the same prefix, but longer ids. It's
/// also safe to put in an address.
fn video(title: &str) -> Option<&str> {
    title.strip_prefix("yt_id:").filter(|id| {
        id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}

/// Reads the channel's name in an answer.
fn read(body: &str) -> serde_json::Result<String> {
    #[derive(Deserialize)]
    struct Answer {
        author_name: String,
    }
    Ok(serde_json::from_str::<Answer>(body)?.author_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_channel() {
        let body = r#"{"title":"Never Gonna Give You Up","author_name":"Rick Astley",
            "author_url":"https://www.youtube.com/@RickAstleyYT","type":"video"}"#;
        assert_eq!(read(body).unwrap(), "Rick Astley");
        assert!(read("Not Found").is_err());
    }

    #[test]
    fn links_only_to_videos() {
        assert_eq!(
            link("yt_id:dQw4w9WgXcQ").unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        for id in [
            "tt0903747",
            "dQw4w9WgXcQ",
            "yt_id:",
            "yt_id:UCuAXFkgsw1L7xaCfnd5JJOw",
            "yt_id:dQw4w9WgXcQ:1:1",
            "yt_id:dQw4w9W&XcQ",
            "ytvideo:dQw4w9WgXcQ",
        ] {
            assert_eq!(link(id), None, "{id}");
        }
    }
}
