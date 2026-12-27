//! Turning a post's HTML into Markdown for Loom, with its mentions and
//! hashtags written as Loom should show them.

use loom_client::html::{self, LinkAs, Text};
pub use loom_client::markdown::{line, link};
use serde::Deserialize;

/// An account mentioned in a post.
#[derive(Debug, Deserialize)]
pub struct Mention {
    /// The account's page, which the mention links to.
    pub url: String,

    /// `me` on the post's own server, `me@other.example` elsewhere.
    pub acct: String,
}

/// The post's HTML as Markdown. `mentions` are the post's, and `host` its
/// server's name, for the full handles of the accounts there.
///
/// Mentions become links with the full handle, hashtags only text, and
/// links whose text is their own address (which Mastodon cuts in parts)
/// just the address.
pub fn from_html(html: &str, mentions: &[Mention], host: &str) -> String {
    html::to_markdown(html, Text::Literal, |href, text| {
        if text.starts_with('#') {
            return LinkAs::Text;
        }
        let mention = mentions.iter().find(|mention| mention.url == href);
        match mention {
            Some(mention) if text.starts_with('@') => {
                let acct = mention.acct.trim_start_matches('@');
                LinkAs::Named(if acct.contains('@') {
                    format!("@{acct}")
                } else {
                    format!("@{acct}@{host}")
                })
            }
            _ => LinkAs::Link,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTML of a post on `a.example` as Markdown, with a mention of someone
    /// there and one of someone on another server.
    fn convert(html: &str) -> String {
        let mentions = [
            Mention {
                url: "https://a.example/@ana".to_owned(),
                acct: "ana".to_owned(),
            },
            Mention {
                url: "https://b.example/@bob".to_owned(),
                acct: "bob@b.example".to_owned(),
            },
        ];
        from_html(html, &mentions, "a.example")
    }

    #[test]
    fn writes_mentions_and_hashtags() {
        assert_eq!(
            convert(
                r#"<p>Hi!<span class="h-card" translate="no"><a href="https://a.example/@ana" class="u-url mention">@<span>ana</span></a></span> and <a href="https://b.example/@bob" class="u-url mention">@<span>bob</span></a> <a href="https://a.example/tags/Rust" class="mention hashtag" rel="tag">#<span>Rust</span></a></p>"#
            ),
            r"Hi\![@ana@a.example](https://a.example/@ana) and [@bob@b.example](https://b.example/@bob) #Rust"
        );
        assert_eq!(
            convert(
                r##"<a class="u-url hashtag" href="https://p.example/discover/tags/x_y?src=hash" title="#x_y">#x_y</a>"##
            ),
            "#x_y"
        );
        // One the post doesn't list keeps its text.
        assert_eq!(
            convert(r#"<a href="https://c.example/@c" class="mention">@c</a>"#),
            "[@c](https://c.example/@c)"
        );
    }
}
