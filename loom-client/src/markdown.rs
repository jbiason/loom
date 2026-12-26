//! Writing text from elsewhere as Markdown for Loom, escaped so that it shows
//! as it is, whatever it has that Markdown would take as formatting.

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

/// Text with each run of spaces and line breaks as one space, as HTML shows
/// them.
pub fn collapse(text: &str) -> String {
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
pub fn escape(text: &str, mut before: Option<char>) -> String {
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
pub fn escape_start(line: &str) -> String {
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

    #[test]
    fn escapes_formatting() {
        for (text, markdown) in [
            ("2 * 3 * 4 *x*", r"2 \* 3 \* 4 \*x\*"),
            (
                "snake_case _x_ ¯\\_(ツ)_/¯",
                r"snake_case \_x\_ ¯\\\_(ツ)\_/¯",
            ),
            ("I <3 R&B <b>", r"I <3 R&B \<b>"),
            ("&copy; &amp; a & b;", r"\&copy; \&amp; a & b;"),
            ("~5 min, ~~no~~ ~x~", r"~5 min, \~\~no\~\~ ~x\~"),
            ("[x](y) `z`", r"\[x\](y) \`z\`"),
            ("<1@me> <1 @me", r"\<1@me> <1 @me"),
        ] {
            assert_eq!(escape(text, None), markdown, "{text}");
        }
        // What's before the text counts too.
        assert_eq!(escape("~", Some('x')), r"\~");
        assert_eq!(escape("_x", Some('x')), "_x");
    }

    #[test]
    fn escapes_line_starts() {
        for (line, markdown) in [
            ("# a", r"\# a"),
            ("#", r"\#"),
            ("#a", "#a"),
            ("> a", r"\> a"),
            (">b", r"\>b"),
            ("- a", r"\- a"),
            ("+ b", r"\+ b"),
            ("-c", "-c"),
            ("-", r"\-"),
            ("1. a", r"1\. a"),
            ("2) b", r"2\) b"),
            ("2019.", r"2019\."),
            ("1.5", "1.5"),
            ("---", r"\---"),
            ("===", r"\==="),
            ("a | b", "a | b"),
            ("--- | ---", r"\--- | ---"),
        ] {
            assert_eq!(escape_start(line), markdown, "{line}");
        }
    }

    #[test]
    fn writes_lines_and_links() {
        assert_eq!(line("1. # a\nb"), "1\\. # a b");
        assert_eq!(
            link("a [site]", "https://example.com/(a) b"),
            r"[a \[site\]](https://example.com/%28a%29%20b)"
        );
    }
}
