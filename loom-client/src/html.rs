//! Turning HTML from elsewhere into Markdown for Loom.
//!
//! It keeps paragraphs, line breaks, links, quotes, and the lines of lists and
//! tables; any other tag only leaves its text, unless it's asked for more (see
//! `Text`).

use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};

use crate::markdown::{collapse, escape, escape_start, link};

/// How to write a link.
#[derive(Debug, PartialEq)]
pub enum LinkAs {
    /// As it is, or just the address if that's also its text.
    Link,

    /// With another text.
    Named(String),

    /// Only its text, without the link.
    Text,
}

/// The spaces a line may have: usual ones, which HTML joins, and non-breaking
/// ones, with which email programs keep the others.
const SPACES: [char; 2] = [' ', '\u{a0}'];

/// How to write the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Text {
    /// As it showed where it came from: what Markdown would take as formatting
    /// is escaped. Bold and italic are lost.
    Literal,

    /// As something typed for Loom, such as an email: it may have Markdown, so
    /// it isn't escaped, and bold and italic are written as Markdown too. A
    /// `<div>` is a line, not a paragraph, as in email programs, and the spaces
    /// at the start of a line and what's in a `<pre>` stay as they were typed.
    Markdown,
}

/// The HTML as Markdown. `text` tells how to write its text, and `link_as` how
/// to write each link, given its address and its text; it isn't asked about the
/// ones that don't go to a web page, which are always only their text.
pub fn to_markdown(html: &str, text: Text, link_as: impl Fn(&str, &str) -> LinkAs) -> String {
    let mut writer = Writer {
        text_as: text,
        link_as: &link_as,
        lines: Vec::new(),
        line: String::new(),
        text: String::new(),
        marks: Vec::new(),
        link: None,
        hidden: false,
        pre: false,
        blank: false,
        item: false,
        quotes: 0,
        quotes_kept: 0,
    };
    // So that what's inside a `<style>` or `<script>` isn't read as tags. The
    // tags this is about are the ones `Writer::tag` hides.
    let mut emitter = DefaultEmitter::default();
    emitter.naively_switch_states(true);
    for Ok(token) in Tokenizer::new_with_emitter(html, emitter) {
        match token {
            Token::String(text) => writer.text(&String::from_utf8_lossy(&text)),
            Token::StartTag(tag) => writer.tag(&tag.name, Some(&tag)),
            Token::EndTag(tag) => writer.tag(&tag.name, None),
            _ => {}
        }
    }
    writer.finish()
}

/// The Markdown written so far.
struct Writer<'a> {
    text_as: Text,
    link_as: &'a dyn Fn(&str, &str) -> LinkAs,

    /// The finished lines.
    lines: Vec<String>,

    /// The current line, already Markdown.
    line: String,

    /// Text not in `line` yet: escaping needs all of it together.
    text: String,

    /// The marks of the bold and italic open, and whether each is in `line`:
    /// it's written with the first text that comes after it.
    marks: Vec<(&'static str, bool)>,

    /// The link open, if any.
    link: Option<Link>,

    /// Whether it's inside a tag whose text isn't shown.
    hidden: bool,

    /// Whether it's inside a `<pre>` whose lines and spaces are kept.
    pre: bool,

    /// Whether the next line starts a paragraph.
    blank: bool,

    /// Whether the current line is a list's item.
    item: bool,

    /// How many quotes the current line is inside of.
    quotes: usize,

    /// How many of the quotes the last finished line is in are still open. The
    /// empty line after it is only in these, or two quotes in a row would be
    /// one.
    quotes_kept: usize,
}

struct Link {
    href: String,
    text: String,
}

impl Writer<'_> {
    /// Adds text, unless it's inside a tag whose text isn't shown. A link's
    /// text is kept apart until the link ends.
    fn text(&mut self, text: &str) {
        if self.hidden {
            return;
        }
        if let Some(link) = &mut self.link {
            link.text.push_str(text);
        } else if self.pre {
            for (at, line) in text.split('\n').enumerate() {
                if at > 0 {
                    self.end_line();
                }
                let line = line.replace('\t', "    ").replace(' ', "\u{a0}");
                self.text.push_str(&line);
            }
        } else {
            self.text.push_str(text);
        }
    }

    /// Handles a tag; `start` is `None` for a closing one.
    fn tag(&mut self, name: &[u8], start: Option<&StartTag<()>>) {
        let opening = start.is_some();
        let is_markdown = self.text_as == Text::Markdown;
        match name {
            b"style" | b"script" | b"title" | b"noscript" | b"iframe" => self.hidden = opening,
            b"a" => {
                self.end_link();
                self.link = start.map(|tag| Link {
                    href: attribute(tag, b"href"),
                    text: String::new(),
                });
            }
            b"b" | b"strong" if is_markdown => self.mark("**", opening),
            b"i" | b"em" if is_markdown => self.mark("*", opening),
            b"br" => self.end_line(),
            b"li" => {
                self.break_line();
                self.item = opening;
            }
            b"tr" => self.break_line(),
            b"td" | b"th" => self.text(" "),
            b"div" if is_markdown => self.break_line(),
            b"blockquote" => {
                self.end_line();
                self.blank = true;
                if opening {
                    self.quotes += 1;
                } else {
                    self.quotes = self.quotes.saturating_sub(1);
                    self.quotes_kept = self.quotes_kept.min(self.quotes);
                }
            }
            b"p" | b"div" | b"ul" | b"ol" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                self.end_line();
                self.blank = true;
            }
            b"pre" => {
                self.end_line();
                self.blank = true;
                self.pre = opening && is_markdown;
            }
            _ => {}
        }
    }

    /// Starts or ends bold or italic.
    fn mark(&mut self, mark: &'static str, opening: bool) {
        self.flush();
        if opening {
            self.marks.push((mark, false));
        } else if let Some(at) = self.marks.iter().rposition(|(open, _)| *open == mark)
            && let (_, true) = self.marks.remove(at)
        {
            self.end_mark(mark);
        }
    }

    /// Writes a closing mark. The spaces go after it: `**a **` isn't bold.
    fn end_mark(&mut self, mark: &str) {
        let end = self.line.trim_end_matches(SPACES).len();
        self.line.insert_str(end, mark);
    }

    /// Ends the current line, if it has anything. Non-breaking spaces count:
    /// alone, they're how some email programs write an empty line.
    fn break_line(&mut self) {
        let has_text = self.text.contains(|c: char| !c.is_ascii_whitespace());
        if !self.line.is_empty() || has_text || self.link.is_some() {
            self.end_line();
        }
    }

    /// Ends the current line. An empty one separates paragraphs.
    fn end_line(&mut self) {
        self.end_link();
        self.flush();
        // Bold and italic go on in the next line, but the marks can't.
        for at in (0..self.marks.len()).rev() {
            if std::mem::take(&mut self.marks[at].1) {
                self.end_mark(self.marks[at].0);
            }
        }
        let line = std::mem::take(&mut self.line);
        let mut line = line.trim_matches(' ').to_owned();
        if self.text_as == Text::Markdown {
            line = line.replace('\u{a0}', " ").trim_end().to_owned();
        }
        if line.is_empty() {
            self.blank = true;
            return;
        }
        if self.blank && !self.lines.is_empty() {
            let quotes = "> ".repeat(self.quotes_kept);
            self.lines.push(quotes.trim_end().to_owned());
        }
        self.blank = false;
        self.quotes_kept = self.quotes;
        let quotes = "> ".repeat(self.quotes);
        let marker = if self.item { "- " } else { "" };
        self.item = false;
        let line = match self.text_as {
            Text::Literal => escape_start(&line),
            Text::Markdown => line,
        };
        self.lines.push(format!("{quotes}{marker}{line}"));
    }

    /// Moves the text waiting into the line, as Markdown.
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        let text = match self.text_as {
            Text::Literal => escape(&collapse(&text), self.line.chars().next_back()),
            Text::Markdown => collapse(&text),
        };
        self.push(&text);
    }

    /// Adds Markdown to the line, after the marks that weren't written yet.
    fn push(&mut self, markdown: &str) {
        let shown = markdown.trim_start_matches(SPACES);
        let spaces = &markdown[..markdown.len() - shown.len()];
        if spaces != " " || !self.line.ends_with(' ') {
            self.line.push_str(spaces);
        }
        if shown.is_empty() {
            return;
        }
        for (mark, written) in &mut self.marks {
            if !std::mem::replace(written, true) {
                self.line.push_str(mark);
            }
        }
        self.line.push_str(shown);
    }

    /// Writes the link open, if there's one.
    fn end_link(&mut self) {
        let Some(Link { href, text }) = self.link.take() else {
            return;
        };
        let shown = collapse(&text);
        let shown = shown.trim_matches(' ');
        let is_web = href.starts_with("https://") || href.starts_with("http://");
        // Someone typed `[this](https://…)`, and the email program made the
        // address a link.
        if is_web && self.text_as == Text::Markdown && self.text.ends_with("](") {
            self.text(&href.replace(' ', "%20"));
            return;
        }
        let link_as = if is_web {
            (self.link_as)(&href, shown)
        } else {
            LinkAs::Text
        };
        let written = match link_as {
            LinkAs::Text => {
                self.text(&text);
                return;
            }
            LinkAs::Named(name) => link(&name, &href),
            LinkAs::Link
                if shown.is_empty()
                    || shown.starts_with("https://")
                    || shown.starts_with("http://") =>
            {
                let href = href
                    .replace(' ', "%20")
                    .replace('<', "%3C")
                    .replace('>', "%3E");
                format!("<{href}>")
            }
            LinkAs::Link => link(shown, &href),
        };

        self.flush();
        // `![` would be an image.
        if self.line.ends_with('!') && written.starts_with('[') {
            self.line.pop();
            self.line.push_str("\\!");
        }
        self.push(&written);
    }

    /// Ends the last line, and returns all of them.
    fn finish(mut self) -> String {
        self.end_line();
        self.lines.join("\n")
    }
}

/// The value of a tag's attribute; empty if it has none.
fn attribute(tag: &StartTag<()>, name: &[u8]) -> String {
    let value = tag.attributes.get(name);
    value.map_or_else(String::new, |value| {
        String::from_utf8_lossy(value).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTML as Markdown, with its text as it showed.
    fn convert(html: &str) -> String {
        to_markdown(html, Text::Literal, |_, _| LinkAs::Link)
    }

    /// The HTML as Markdown, with its text as something typed for Loom.
    fn convert_typed(html: &str) -> String {
        to_markdown(html, Text::Markdown, |_, _| LinkAs::Link)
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
    fn asks_how_to_write_links() {
        let html = r#"<a href="https://a.example">a <b>b</b></a>, <a href="mailto:me">me</a>"#;
        let convert = |link_as: fn(&str, &str) -> LinkAs| to_markdown(html, Text::Literal, link_as);
        assert_eq!(convert(|_, _| LinkAs::Text), "a b, me");
        assert_eq!(
            convert(|href, text| LinkAs::Named(format!("{text} at {href}"))),
            "[a b at https://a.example](https://a.example), me"
        );
    }

    #[test]
    fn escapes_text() {
        for (html, markdown) in [
            ("I &lt;3 R&amp;B &lt;b&gt;", r"I <3 R&B \<b>"),
            ("&amp;copy; &amp;amp; a &amp; b;", r"\&copy; \&amp; a & b;"),
            (
                r#"~<a href="https://x.example">x</a>~"#,
                r"~[x](https://x.example)\~",
            ),
            ("# a<br># <br>#a", "\\# a\n\\#\n#a"),
            ("&gt; a<br>&gt;b", "\\> a\n\\>b"),
            ("a<br>---<br>b<br>===", "a\n\\---\nb\n\\==="),
        ] {
            assert_eq!(convert(html), markdown, "{html}");
        }
    }

    #[test]
    fn keeps_other_formatting_as_text() {
        assert_eq!(
            convert(
                "<h1>T</h1><p><strong>a</strong> <em>b</em></p><ul><li>x</li><li><p>1. y</p></li></ul><blockquote>q</blockquote>"
            ),
            "T\n\na b\n\n- x\n\n- 1\\. y\n\n> q"
        );
        assert_eq!(convert("a<!-- <p> -->b"), "ab");
    }

    #[test]
    fn writes_quotes() {
        for (html, markdown) in [
            (
                "a<blockquote><p>b<br>c</p><p>d</p></blockquote>e",
                "a\n\n> b\n> c\n>\n> d\n\ne",
            ),
            (
                "<blockquote>a<blockquote>b</blockquote>c</blockquote>",
                "> a\n>\n> > b\n>\n> c",
            ),
            (
                "<blockquote>a</blockquote>\n<blockquote>b</blockquote>",
                "> a\n\n> b",
            ),
            (
                "<blockquote><ul><li>a</li><li># b</li></ul></blockquote>",
                "> - a\n> - \\# b",
            ),
            ("a<blockquote> </blockquote>b", "a\n\nb"),
            ("a</blockquote>b<blockquote>c", "a\n\nb\n\n> c"),
        ] {
            assert_eq!(convert(html), markdown, "{html}");
        }
        assert_eq!(
            convert_typed(
                "<div>a</div><blockquote><div><b>b</b></div><div><br></div><pre>c\n  d</pre></blockquote><div>e</div>"
            ),
            "a\n\n> **b**\n>\n> c\n>   d\n\ne"
        );
    }

    #[test]
    fn keeps_typed_markdown() {
        assert_eq!(
            convert_typed("<p># Title</p><p>- a_b<br>- *c* [d](https://d.example)</p>"),
            "# Title\n\n- a_b\n- *c* [d](https://d.example)"
        );
    }

    #[test]
    fn keeps_typed_spaces() {
        for (html, markdown) in [
            (
                "<div>- a</div>\n <div>&nbsp; &nbsp; - b</div><div>- c&nbsp;</div>",
                "- a\n    - b\n- c",
            ),
            ("<div>&nbsp;&nbsp;<b>a&nbsp;</b>b</div>", "  **a** b"),
            ("a<div>&nbsp; </div>b", "a\n\nb"),
            (
                "<pre># A\n\n- b\n\t- c\n```\n  d &lt;  <b>e</b>\n```\n</pre>f\n  g",
                "# A\n\n- b\n    - c\n```\n  d <  **e**\n```\n\nf g",
            ),
        ] {
            assert_eq!(convert_typed(html), markdown, "{html}");
        }
        assert_eq!(convert("<pre>a\n  b</pre>"), "a b");
    }

    #[test]
    fn keeps_typed_links() {
        for (html, markdown) in [
            (
                r#"[a](<a href="https://x.example/a">https://x.example/a</a>)."#,
                "[a](https://x.example/a).",
            ),
            (
                r#"[<b>a</b>](<a href="https://x.example/a)">https://x.example/a)</a>"#,
                "[**a**](https://x.example/a)",
            ),
            (
                r#"[a](<a href="http://x.example">x.example</a>)"#,
                "[a](http://x.example)",
            ),
        ] {
            assert_eq!(convert_typed(html), markdown, "{html}");
        }
    }

    #[test]
    fn writes_bold_and_italic() {
        for (html, markdown) in [
            ("a <b>b </b>c <i>d</i>", "a **b** c *d*"),
            ("a<b> b</b><strong> c</strong>", "a **b** **c**"),
            ("<b>a <i>b</i></b> c", "**a *b*** c"),
            ("<b>a<br>b</b>", "**a**\n**b**"),
            ("<b> </b>a</b> <i></i>b", "a b"),
            (
                r#"<b>a <a href="https://x.example">x</a></b>"#,
                "**a [x](https://x.example)**",
            ),
        ] {
            assert_eq!(convert_typed(html), markdown, "{html}");
        }
    }

    #[test]
    fn keeps_lines_of_emails() {
        // As Gmail and Proton Mail write them.
        assert_eq!(
            convert_typed(
                "<div>One</div><div>two&nbsp; <br></div><div><br></div><div><div>three</div></div>"
            ),
            "One\ntwo\n\nthree"
        );
        // As Outlook does.
        assert_eq!(
            convert_typed(
                "<html><head><title>T</title><STYLE>p > a {}</STYLE></head><body>\n<p>One</p>\n<p>&nbsp;</p>\n<p>two</p></body></html>"
            ),
            "One\n\ntwo"
        );
    }

    #[test]
    fn writes_a_line_for_each_row() {
        assert_eq!(
            convert(
                "<table><tr><td>Flight</td> <td>TP 88</td></tr>\n<tr><td>Seat</td><td>12A</td></tr></table>Bye"
            ),
            "Flight TP 88\nSeat 12A\nBye"
        );
    }

    #[test]
    fn reads_named_characters() {
        assert_eq!(
            convert("Informa&ccedil;&atilde;o &ndash; &Agrave;s 9h &yuml;&deg;&euro;"),
            "Informação – Às 9h ÿ°€"
        );
    }

    #[test]
    fn takes_broken_html() {
        for (html, markdown) in [
            ("a < b > c", "a < b > c"),
            ("a <b", "a"),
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

    #[test]
    fn reads_loose_html() {
        assert_eq!(
            convert("a < b &amp; &ccedil <a href=https://x.example>x</a><!-- <p> -->!"),
            "a < b & ç [x](https://x.example)!"
        );
    }

    #[test]
    fn closes_marks_at_the_end_of_a_line() {
        assert_eq!(
            convert_typed("<b><p>a</p><p>b</p></b> <i><b>c</i></b> d"),
            "**a**\n\n**b**\n\n***c*** d"
        );
    }

    #[test]
    fn leaves_out_what_is_not_shown() {
        for tag in ["style", "script", "title", "noscript", "iframe"] {
            let html = format!("a<{tag}>if (a<b) {{ '</p>' }}</{tag}>b");
            assert_eq!(convert(&html), "ab", "{tag}");
        }
    }
}
