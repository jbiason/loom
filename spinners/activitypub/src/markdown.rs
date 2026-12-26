//! Turning a post's HTML into Markdown for Loom.
//!
//! Posts have few tags: paragraphs, line breaks, links, and `<span>`s around
//! parts of the links. Other servers' formatting may bring lists and quotes,
//! which keep their lines; any other tag only leaves its text. The text is
//! escaped, so it shows in Loom as it did on the server, whatever it has
//! that Markdown would take as formatting.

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
    let mut writer = Writer {
        mentions,
        host,
        lines: Vec::new(),
        line: String::new(),
        text: String::new(),
        link: None,
        blank: false,
        item: false,
    };
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
        } else if let Some((tag, after)) = split_tag(rest) {
            writer.tag(tag);
            rest = after;
        } else {
            // Up to the next tag; a `<` that isn't one's start is text.
            let end = rest
                .char_indices()
                .skip(1)
                .find(|(_, c)| *c == '<')
                .map_or(rest.len(), |(at, _)| at);
            writer.text(&decode(&rest[..end]));
            rest = &rest[end..];
        }
    }
    writer.finish()
}

/// Plain text as one line of Markdown.
pub fn line(text: &str) -> String {
    escape_start(escape(&collapse(text), None).trim_matches(' '))
}

/// A link. What would end the address early is percent-encoded.
pub fn link(text: &str, url: &str) -> String {
    let url = url
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('\\', "%5C");
    format!(
        "[{}]({url})",
        escape(collapse(text).trim_matches(' '), None)
    )
}

/// The Markdown written so far.
struct Writer<'a> {
    mentions: &'a [Mention],
    host: &'a str,
    /// The finished lines.
    lines: Vec<String>,
    /// The current line, already Markdown.
    line: String,
    /// Text not in `line` yet: escaping needs all of it together.
    text: String,
    /// The link open, if any.
    link: Option<Link>,
    /// Whether the next line starts a paragraph.
    blank: bool,
    /// Whether the current line is a list's item.
    item: bool,
}

struct Link {
    href: String,
    text: String,
}

impl Writer<'_> {
    fn text(&mut self, text: &str) {
        match &mut self.link {
            Some(link) => link.text.push_str(text),
            None => self.text.push_str(text),
        }
    }

    /// Handles a tag, given without its `<` and `>`.
    fn tag(&mut self, tag: &str) {
        let (closing, tag) = match tag.strip_prefix('/') {
            Some(tag) => (true, tag),
            None => (false, tag),
        };
        let name = tag
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match name.as_str() {
            "a" => {
                self.end_link();
                if !closing {
                    self.link = Some(Link {
                        href: attribute(tag, "href").unwrap_or_default(),
                        text: String::new(),
                    });
                }
            }
            "br" => self.end_line(),
            "li" => {
                if !self.line.is_empty() || !self.text.trim().is_empty() {
                    self.end_line();
                }
                self.item = !closing;
            }
            "p" | "div" | "blockquote" | "pre" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5"
            | "h6" => {
                self.end_line();
                self.blank = true;
            }
            _ => {}
        }
    }

    /// Ends the current line. An empty one separates paragraphs.
    fn end_line(&mut self) {
        self.end_link();
        self.flush();
        let line = std::mem::take(&mut self.line);
        let line = line.trim_matches(' ');
        if line.is_empty() {
            self.blank = true;
            return;
        }
        if self.blank && !self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.blank = false;
        let marker = if self.item { "- " } else { "" };
        self.item = false;
        self.lines.push(format!("{marker}{}", escape_start(line)));
    }

    /// Moves the text waiting into the line, escaped.
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        let before = self.line.chars().next_back();
        self.line.push_str(&escape(&collapse(&text), before));
    }

    /// Writes the link open, if there's one.
    fn end_link(&mut self) {
        let Some(Link { href, text }) = self.link.take() else {
            return;
        };
        let shown = collapse(&text);
        let shown = shown.trim_matches(' ');
        let is_web = href.starts_with("https://") || href.starts_with("http://");
        if shown.starts_with('#') || !is_web {
            self.text.push_str(&text);
            return;
        }

        self.flush();
        let mention = self.mentions.iter().find(|mention| mention.url == href);
        let written = match mention {
            Some(mention) if shown.starts_with('@') => {
                let acct = mention.acct.trim_start_matches('@');
                if acct.contains('@') {
                    link(&format!("@{acct}"), &href)
                } else {
                    link(&format!("@{acct}@{}", self.host), &href)
                }
            }
            _ if shown.is_empty()
                || shown.starts_with("https://")
                || shown.starts_with("http://") =>
            {
                let href = href
                    .replace(' ', "%20")
                    .replace('<', "%3C")
                    .replace('>', "%3E");
                format!("<{href}>")
            }
            _ => link(shown, &href),
        };
        // `![` would be an image.
        if self.line.ends_with('!') && written.starts_with('[') {
            self.line.pop();
            self.line.push_str("\\!");
        }
        self.line.push_str(&written);
    }

    fn finish(mut self) -> String {
        self.end_line();
        self.lines.join("\n")
    }
}

/// Splits the tag `html` starts with, if it does, from what's after it. A
/// `>` inside an attribute's quotes doesn't end it.
fn split_tag(html: &str) -> Option<(&str, &str)> {
    let tag = html.strip_prefix('<')?;
    if !tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
        return None;
    }
    let mut quote = None;
    for (at, c) in tag.char_indices() {
        match (quote, c) {
            (None, '>') => return Some((&tag[..at], &tag[at + 1..])),
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            _ => {}
        }
    }
    None
}

/// The value of a tag's attribute, if it has it in quotes, as both servers
/// write them.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some((before, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let (value, next) = after[1..].split_once(quote)?;
        let found = before.split_ascii_whitespace().next_back()?;
        if found.eq_ignore_ascii_case(name) {
            return Some(decode(value));
        }
        rest = next;
    }
    None
}

/// Text with its character references (`&amp;`, `&#39;`) as characters.
/// Unknown ones stay as they are.
fn decode(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        decoded.push_str(&rest[..at]);
        rest = &rest[at..];
        let reference = rest.find(';').and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        let (c, length) = reference.unwrap_or(('&', 1));
        decoded.push(c);
        rest = &rest[length..];
    }
    decoded.push_str(rest);
    decoded
}

/// Text with each run of spaces and line breaks as one space, as HTML shows
/// them.
fn collapse(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_ascii_whitespace() {
            collapsed.push(c);
        } else if !collapsed.ends_with(' ') {
            collapsed.push(' ');
        }
    }
    collapsed
}

/// Escapes what Markdown would take as formatting anywhere in a line. Only
/// what needs it, so the text stays readable in Loom's editor: `<3`, `R&B`
/// and `snake_case` are fine as they are. `before` is what the line has right
/// before the text.
fn escape(text: &str, mut before: Option<char>) -> String {
    let mut escaped = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let after = &text[at + c.len_utf8()..];
        let next = after.chars().next();
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' => true,
            // Not inside a word.
            '_' => {
                !(before.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric))
            }
            // Only one after something can close a strikethrough.
            '~' => next == Some('~') || before.is_some_and(|c| !c.is_whitespace()),
            // A tag, or an email address, which would be a link.
            '<' => {
                next.is_some_and(|c| c.is_ascii_alphabetic() || "/!?".contains(c))
                    || after
                        .split([' ', '<', '>'])
                        .next()
                        .is_some_and(|word| word.contains('@'))
            }
            // The start of a character reference.
            '&' => after.split_once(';').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
            }),
            _ => false,
        };
        if special {
            escaped.push('\\');
        }
        escaped.push(c);
        before = Some(c);
    }
    escaped
}

/// Escapes what Markdown would take as formatting at the start of a line:
/// headings, quotes, lists, and the lines under a heading or in a table.
fn escape_start(line: &str) -> String {
    // Whether what's after a marker makes it one.
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(' ');

    let hashes = line.len() - line.trim_start_matches('#').len();
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rule = |marks: &str| !line.is_empty() && line.chars().all(|c| marks.contains(c));
    let at_start = line.starts_with('>')
        || ((1..=6).contains(&hashes) && ends(&line[hashes..]))
        || line.strip_prefix(['-', '+']).is_some_and(ends)
        || rule("= ")
        || (rule("|-: ") && line.contains('-'));
    if at_start {
        return format!("\\{line}");
    }
    if (1..=9).contains(&digits) && line[digits..].strip_prefix(['.', ')']).is_some_and(ends) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn keeps_paragraphs_and_lines() {
        assert_eq!(
            convert("<p>One<br>two<br />three</p><p>Four</p>"),
            "One\ntwo\nthree\n\nFour"
        );
        // Pixelfed's: no paragraphs, and a line break after each `<br />`.
        assert_eq!(
            convert("One<br />\ntwo<br />\n<br />\nthree"),
            "One\ntwo\n\nthree"
        );
        assert_eq!(convert("<p>a  \n b</p><p> </p><p>c</p>"), "a b\n\nc");
        assert_eq!(convert(""), "");
        assert_eq!(convert("<p></p>"), "");
    }

    #[test]
    fn writes_mastodon_links() {
        assert_eq!(
            convert(
                r#"<p>See <a href="https://example.com/a_long/path?x=1&amp;y=2" target="_blank" rel="nofollow noopener" translate="no"><span class="invisible">https://</span><span class="ellipsis">example.com/a_long/pa</span><span class="invisible">th?x=1&amp;y=2</span></a>!</p>"#
            ),
            "See <https://example.com/a_long/path?x=1&y=2>!"
        );
        assert_eq!(
            convert(
                r#"<p class="quote-inline">RE: <a href="https://b.example/@bob/1"><span class="invisible">https://</span><span class="">b.example/@bob/1</span><span class="invisible"></span></a></p><p>This!</p>"#
            ),
            "RE: <https://b.example/@bob/1>\n\nThis!"
        );
        assert_eq!(
            convert(r#"<a href="https://example.com/(a) b">a [site]</a>"#),
            r"[a \[site\]](https://example.com/%28a%29%20b)"
        );
        assert_eq!(convert(r#"<a href="javascript:x">y</a> <a>z</a>"#), "y z");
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

    #[test]
    fn escapes_formatting() {
        for (html, markdown) in [
            ("2 * 3 * 4 *x*", r"2 \* 3 \* 4 \*x\*"),
            (
                "snake_case _x_ ¯\\_(ツ)_/¯",
                r"snake_case \_x\_ ¯\\\_(ツ)\_/¯",
            ),
            ("I &lt;3 R&amp;B &lt;b&gt;", r"I <3 R&B \<b>"),
            ("&amp;copy; &amp;amp; a &amp; b;", r"\&copy; \&amp; a & b;"),
            ("~5 min, ~~no~~ ~x~", r"~5 min, \~\~no\~\~ ~x\~"),
            ("[x](y) `z`", r"\[x\](y) \`z\`"),
            ("&lt;1@me&gt; &lt;1 @me", r"\<1@me> <1 @me"),
            (
                r#"~<a href="https://x.example">x</a>~"#,
                r"~[x](https://x.example)\~",
            ),
        ] {
            assert_eq!(convert(html), markdown, "{html}");
        }
    }

    #[test]
    fn escapes_line_starts() {
        for (html, markdown) in [
            ("# a<br># <br>#a", "\\# a\n\\#\n#a"),
            ("&gt; a<br>&gt;b", "\\> a\n\\>b"),
            ("- a<br>+ b<br>-c<br>-", "\\- a\n\\+ b\n-c\n\\-"),
            (
                "1. a<br>2) b<br>2019.<br>1.5",
                "1\\. a\n2\\) b\n2019\\.\n1.5",
            ),
            ("a<br>---<br>b<br>===", "a\n\\---\nb\n\\==="),
            ("a | b<br>--- | ---", "a | b\n\\--- | ---"),
        ] {
            assert_eq!(convert(html), markdown, "{html}");
        }
        assert_eq!(line("1. # a\nb"), "1\\. # a b");
    }

    #[test]
    fn keeps_other_formatting_as_text() {
        assert_eq!(
            convert(
                "<h1>T</h1><p><strong>a</strong> <em>b</em></p><ul><li>x</li><li><p>1. y</p></li></ul><blockquote>q</blockquote>"
            ),
            "T\n\na b\n\n- x\n\n- 1\\. y\n\nq"
        );
        assert_eq!(convert("a<!-- <p> -->b"), "ab");
    }

    #[test]
    fn takes_broken_html() {
        for (html, markdown) in [
            ("a < b > c", "a < b > c"),
            ("a <b", r"a \<b"),
            ("&#39;&#x27;&bogus;&", r"''\&bogus;&"),
            (r#"<a href="https://x.example">x"#, "[x](https://x.example)"),
            (
                r#"<a title="a>b" href='https://x.example'>x</a>"#,
                "[x](https://x.example)",
            ),
            ("é<", "é<"),
            ("<é", "<é"),
        ] {
            assert_eq!(convert(html), markdown, "{html}");
        }
    }
}
