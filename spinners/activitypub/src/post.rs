//! A post: what the spinner uses of it, which ones it brings, and its text
//! as Loom shows it.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};

use crate::{
    markdown::{self, Mention},
    server::Account,
};

/// A post, as both servers give it. A field with something unexpected is
/// taken as empty, so one odd post doesn't stop the others.
#[derive(Debug, Deserialize)]
pub struct Post {
    pub id: String,
    /// When it was posted, in RFC 3339.
    pub created_at: String,
    pub account: Account,
    /// Its page.
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
    /// In HTML.
    #[serde(default, deserialize_with = "lenient")]
    content: String,
    /// The content warning, as plain text.
    #[serde(default, deserialize_with = "lenient")]
    spoiler_text: String,
    #[serde(default, deserialize_with = "lenient")]
    visibility: String,
    #[serde(default, deserialize_with = "lenient")]
    in_reply_to_id: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    in_reply_to_account_id: Option<String>,
    /// The post it boosts; only whether there's one matters.
    #[serde(default, deserialize_with = "lenient")]
    reblog: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "lenient")]
    mentions: Vec<Mention>,
    #[serde(default, deserialize_with = "lenient")]
    media_attachments: Vec<Media>,
    #[serde(default, deserialize_with = "lenient")]
    poll: Option<Poll>,
}

/// A file attached to a post.
#[derive(Debug, Deserialize)]
struct Media {
    /// `image`, `video`, `gifv`, `audio` or `unknown`.
    #[serde(rename = "type")]
    kind: String,
    /// Empty while the server still works on it.
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Poll {
    options: Vec<PollOption>,
}

#[derive(Debug, Deserialize)]
struct PollOption {
    title: String,
}

impl Post {
    /// Whether the spinner brings it: a post of `me` that isn't a boost nor
    /// a direct message. Replies to others only if `replies`; the ones to
    /// oneself (a thread) always.
    ///
    /// The servers can leave some of these out themselves, but not the same
    /// ones: Mastodon lists the direct messages, and Pixelfed takes replies
    /// to oneself as any other.
    pub fn is_wanted(&self, me: &Account, replies: bool) -> bool {
        let mine = self.account.id == me.id && self.reblog.is_none();
        // Named, so an unknown kind of visibility is left out.
        let visible = matches!(self.visibility.as_str(), "public" | "unlisted" | "private");
        let answers_other =
            self.in_reply_to_id.is_some() && self.in_reply_to_account_id.as_ref() != Some(&me.id);
        mine && visible && (replies || !answers_other)
    }

    /// Its text in Markdown: the content warning in bold, the text, the
    /// poll's options, and links to the files. `host` is its server's name.
    pub fn content(&self, host: &str) -> String {
        let mut parts = Vec::new();
        if !self.spoiler_text.trim().is_empty() {
            parts.push(format!("**CW: {}**", markdown::line(&self.spoiler_text)));
        }
        parts.push(markdown::from_html(&self.content, &self.mentions, host));
        if let Some(poll) = &self.poll {
            let options: Vec<String> = poll
                .options
                .iter()
                .map(|option| format!("- {}", markdown::line(&option.title)))
                .collect();
            parts.push(options.join("\n"));
        }
        let media: Vec<String> = self
            .media_attachments
            .iter()
            .filter_map(Media::link)
            .collect();
        parts.push(media.join("\n"));
        parts.retain(|part| !part.is_empty());
        parts.join("\n\n")
    }
}

impl Media {
    /// A link to the file, named after what it is.
    fn link(&self) -> Option<String> {
        let name = match self.kind.as_str() {
            "image" => "Image",
            "video" | "gifv" => "Video",
            "audio" => "Audio",
            _ => "File",
        };
        Some(markdown::link(name, self.url.as_deref()?))
    }
}

/// Reads a field, taking one that isn't as expected (or `null`) as its
/// default.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A public post of the account 1, with `fields` changed.
    fn post(fields: serde_json::Value) -> Post {
        let mut post = json!({
            "id": "10",
            "created_at": "2026-12-26T10:00:00.000Z",
            "account": { "id": "1", "username": "me" },
            "visibility": "public",
            "content": "<p>Hi</p>",
        });
        for (name, value) in fields.as_object().unwrap() {
            post[name] = value.clone();
        }
        serde_json::from_value(post).unwrap()
    }

    #[test]
    fn picks_posts() {
        let me = Account {
            id: "1".to_owned(),
            username: "me".to_owned(),
        };
        let wanted = |fields, replies| post(fields).is_wanted(&me, replies);
        for visibility in ["public", "unlisted", "private"] {
            assert!(wanted(json!({ "visibility": visibility }), false));
        }
        for visibility in [json!("direct"), json!("other"), json!(null)] {
            assert!(!wanted(json!({ "visibility": visibility }), true));
        }
        assert!(!wanted(json!({ "reblog": { "id": "5" } }), true));
        assert!(!wanted(
            json!({ "account": { "id": "2", "username": "x" } }),
            true
        ));

        let thread = json!({ "in_reply_to_id": "9", "in_reply_to_account_id": "1" });
        assert!(wanted(thread, false));
        for account in [json!("2"), json!(null)] {
            let reply = json!({ "in_reply_to_id": "9", "in_reply_to_account_id": account });
            assert!(!wanted(reply.clone(), false));
            assert!(wanted(reply, true));
        }
    }

    #[test]
    fn writes_every_part() {
        let post = post(json!({
            "spoiler_text": "food *",
            "poll": { "options": [{ "title": "1. yes" }, { "title": "no" }] },
            "media_attachments": [
                { "type": "image", "url": "https://a.example/1.jpg" },
                { "type": "gifv", "url": "https://a.example/2.mp4" },
                { "type": "image", "url": null },
            ],
        }));
        assert_eq!(
            post.content("a.example"),
            "**CW: food \\***\n\nHi\n\n- 1\\. yes\n- no\n\n\
             [Image](https://a.example/1.jpg)\n[Video](https://a.example/2.mp4)"
        );
    }

    #[test]
    fn takes_odd_fields_as_empty() {
        let post = post(json!({
            "content": null,
            "mentions": null,
            "media_attachments": "none",
            "poll": [],
            "url": 5,
        }));
        assert_eq!(post.content("a.example"), "");
        assert_eq!(post.url, None);
    }
}
