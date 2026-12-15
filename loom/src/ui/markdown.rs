//! Entries are written in Markdown (CommonMark, plus strikethrough, task
//! lists and tables) and shown as HTML.
//!
//! The HTML goes into the page as is, so it must not be able to run anything
//! or load anything on its own. `to_html` changes the parsed Markdown before
//! rendering it:
//!
//! - Raw HTML in the text (`<script>`, `<img onerror=...>`) is shown as text,
//!   as typed.
//! - Links only keep `http:`, `https:` and `mailto:` addresses; any other
//!   (such as `javascript:`) leaves the link's text without a link.
//! - Images become links to the image, with its description as the text:
//!   images will be attachments, not part of the Markdown, and nothing is
//!   fetched from an address written in an entry.
//! - A link inside another one (an image inside a link) is left as text, since
//!   browsers don't nest links.
//!
//! It also wraps each table in a `<div class="table-scroll">`, so a wide
//! table scrolls sideways inside its card instead of widening the page.

use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};

/// The addresses a link may point to, in lowercase.
const SAFE_SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// Renders an entry's Markdown as HTML that is safe to put in the page.
pub(super) fn to_html(text: &str) -> String {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;

    // For each link (or image) open, whether it was kept: its end is kept
    // or dropped to match.
    let mut links: Vec<bool> = Vec::new();
    let mut events = Vec::new();
    for event in Parser::new_ext(text, options) {
        match event {
            // A block of raw HTML is shown as a paragraph of text.
            Event::Start(Tag::HtmlBlock) => events.push(Event::Start(Tag::Paragraph)),
            Event::End(TagEnd::HtmlBlock) => events.push(Event::End(TagEnd::Paragraph)),
            Event::Html(html) | Event::InlineHtml(html) => events.push(Event::Text(html)),

            Event::Start(
                Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                },
            ) => {
                let keep = is_safe(&dest_url) && !links.contains(&true);
                links.push(keep);
                if keep {
                    events.push(Event::Start(Tag::Link {
                        link_type: LinkType::Inline,
                        dest_url,
                        title,
                        id: CowStr::Borrowed(""),
                    }));
                }
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if links.pop() == Some(true) {
                    events.push(Event::End(TagEnd::Link));
                }
            }

            Event::Start(Tag::Table(alignments)) => {
                events.push(Event::Html(CowStr::Borrowed(
                    r#"<div class="table-scroll">"#,
                )));
                events.push(Event::Start(Tag::Table(alignments)));
            }
            Event::End(TagEnd::Table) => {
                events.push(Event::End(TagEnd::Table));
                events.push(Event::Html(CowStr::Borrowed("</div>")));
            }

            event => events.push(event),
        }
    }

    let mut output = String::with_capacity(text.len() * 3 / 2);
    html::push_html(&mut output, events.into_iter());
    output
}

/// Whether a link may point to this address.
fn is_safe(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    SAFE_SCHEMES.iter().any(|scheme| url.starts_with(scheme))
}

#[cfg(test)]
mod tests {
    use super::to_html;

    #[test]
    fn raw_html_is_text() {
        let html = to_html("<script>alert(1)</script>");
        assert!(!html.contains("<script"), "{html}");
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );

        let html = to_html("a <img src=x onerror=alert(1)> b");
        assert!(!html.contains("<img"), "{html}");
        assert!(
            html.contains("&lt;img src=x onerror=alert(1)&gt;"),
            "{html}"
        );
    }

    #[test]
    fn unsafe_links_keep_only_their_text() {
        for markdown in [
            "[click](javascript:alert(1))",
            "[click](JaVaScRiPt:alert(1))",
            "[click](data:text/html,hi)",
            "[click](/relative)",
        ] {
            let html = to_html(markdown);
            assert!(!html.contains("<a"), "{markdown}: {html}");
            assert!(html.contains("click"), "{markdown}: {html}");
        }

        let html = to_html("<javascript:alert(1)>");
        assert!(!html.contains("<a"), "{html}");
    }

    #[test]
    fn safe_links_are_kept() {
        assert_eq!(
            to_html("[site](https://example.com \"Title\")"),
            "<p><a href=\"https://example.com\" title=\"Title\">site</a></p>\n"
        );
        assert!(
            to_html("[me](mailto:me@example.com)").contains("<a href=\"mailto:me@example.com\">")
        );
        assert!(to_html("<HTTP://example.com>").contains("<a href=\"HTTP://example.com\">"));
    }

    #[test]
    fn images_become_links() {
        assert_eq!(
            to_html("![a cat](https://example.com/cat.png)"),
            "<p><a href=\"https://example.com/cat.png\">a cat</a></p>\n"
        );

        let html = to_html("![a cat](javascript:alert(1))");
        assert!(!html.contains("<a") && !html.contains("<img"), "{html}");
        assert!(html.contains("a cat"), "{html}");
    }

    #[test]
    fn links_inside_links_are_text() {
        let html = to_html("[![a cat](https://example.com/cat.png)](https://example.com)");
        assert_eq!(html.matches("<a ").count(), 1, "{html}");
        assert!(
            html.contains("<a href=\"https://example.com\">a cat</a>"),
            "{html}"
        );
    }

    #[test]
    fn tables_scroll() {
        assert_eq!(
            to_html("| a | b |\n|---|---|\n| 1 | 2 |"),
            "<div class=\"table-scroll\"><table><thead><tr><th>a</th><th>b</th></tr></thead>\
             <tbody>\n<tr><td>1</td><td>2</td></tr>\n</tbody></table>\n</div>"
        );
    }

    #[test]
    fn extensions() {
        assert!(to_html("~~gone~~").contains("<del>gone</del>"));
        let html = to_html("- [ ] todo\n- [x] done");
        assert!(
            html.contains("<input disabled=\"\" type=\"checkbox\"/>"),
            "{html}"
        );
        assert!(
            html.contains("<input disabled=\"\" type=\"checkbox\" checked=\"\"/>"),
            "{html}"
        );
    }

    #[test]
    fn single_line_breaks_join_lines() {
        assert_eq!(to_html("one\ntwo"), "<p>one\ntwo</p>\n");
    }
}
