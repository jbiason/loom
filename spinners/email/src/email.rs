//! Reading emails.

use chrono::{DateTime, FixedOffset};
use loom_client::{
    html::{self, LinkAs, Text},
    markdown,
};
use mail_parser::{AddressList, MessageParser, MessagePart, PartKind, PartRole};

/// The most lines a signature may have. More than that is something else,
/// which came after a line that only looks like the start of one, or after
/// the signature itself, such as a forwarded email.
const SIGNATURE_LINES: usize = 10;

/// The types of the files that email programs add by themselves, to prove who
/// sent the email or to let others encrypt theirs.
const KEY_TYPES: [&str; 4] = [
    "application/pgp-signature",
    "application/pgp-keys",
    "application/pkcs7-signature",
    "application/x-pkcs7-signature",
];

/// What tells whether to bring an email, and to which thread. All addresses
/// are in lowercase.
#[derive(Debug, Default, PartialEq)]
pub struct Email {
    /// Its number in the folder.
    pub uid: u32,

    /// Its `Message-ID`, which it keeps in any folder.
    pub id: Option<String>,

    /// Who it says it's from: usually one.
    pub from: Vec<String>,

    /// Who it was sent to, or delivered to.
    pub to: Vec<String>,
    pub subject: String,

    /// When it was sent, if it says so.
    pub date: Option<DateTime<FixedOffset>>,
}

impl Email {
    /// Reads an email's headers. What can't be read is left empty.
    pub fn read(uid: u32, headers: &[u8]) -> Self {
        let Some(message) = MessageParser::default().parse_headers(headers) else {
            return Self {
                uid,
                ..Self::default()
            };
        };
        let headers = message.headers();
        let mut to = addresses(headers.all_to().chain(headers.all_cc()));
        // Where a server notes the address of an email that came as Bcc.
        for name in ["Delivered-To", "X-Original-To"] {
            to.extend(headers.all(name).map(|header| {
                String::from_utf8_lossy(header.raw_value())
                    .trim()
                    .to_lowercase()
            }));
        }
        Self {
            uid,
            id: message
                .message_id()
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            from: addresses(headers.all_from()),
            to,
            subject: message.subject().unwrap_or_default().trim().to_owned(),
            date: message
                .date()
                .and_then(|date| DateTime::parse_from_rfc3339(&date.to_rfc3339()).ok()),
        }
    }
}

/// What an email has for its entry.
#[derive(Debug, Default, PartialEq)]
pub struct Body {
    /// As Markdown, without the signature.
    pub text: String,

    /// In the order they have in the email, signatures and keys left out.
    pub files: Vec<File>,
}

/// A file in an email.
#[derive(Debug, PartialEq)]
pub struct File {
    /// Empty if it has none.
    pub name: String,
    pub content_type: String,
    pub content: Vec<u8>,
}

impl Body {
    /// Reads a whole email.
    ///
    /// The HTML is used if there is any: the plain text next to it often has
    /// its lines cut at some width, and Loom keeps every line break.
    pub fn read(email: &[u8]) -> Self {
        let Some(message) = MessageParser::default().parse(email) else {
            return Self::default();
        };
        let has_html = message.html_body().any(|part| is_html(&part));
        let parts: Vec<_> = if has_html {
            message.html_body().collect()
        } else {
            message.text_body().collect()
        };
        // Usually one, but files in the middle of the text split it.
        let texts: Vec<_> = parts
            .iter()
            .filter_map(|part| {
                let text = part.text()?;
                Some(if is_html(part) {
                    html::to_markdown(&text, Text::Markdown, |_, _| LinkAs::Link)
                } else {
                    plain(&text, is_flowed(part))
                })
            })
            .map(|text| text.trim_matches('\n').to_owned())
            .filter(|text| !text.trim().is_empty())
            .collect();
        Self {
            text: without_signature(&texts.join("\n\n")).to_owned(),
            // Not `attachments`: it leaves out images in the middle of the text.
            files: message
                .root()
                .parts()
                .filter(|part| matches!(part.role(), PartRole::Attachment | PartRole::MediaBody))
                .map(|part| File::read(&part))
                .filter(|file| !KEY_TYPES.contains(&file.content_type.as_str()))
                .collect(),
        }
    }
}

impl File {
    /// Reads a file of an email. If the email doesn't tell its type, the name's
    /// extension does.
    fn read(part: &MessagePart<'_>) -> Self {
        let is_email = matches!(part.kind(), PartKind::Message(_));
        let name = match part.attachment_name() {
            Some(name) => name.trim().to_owned(),
            None if is_email => "message.eml".to_owned(),
            None => String::new(),
        };
        let sent_as = part
            .content_type()
            .and_then(|sent| Some(format!("{}/{}", sent.ctype(), sent.subtype()?)))
            .map(|sent| sent.to_ascii_lowercase())
            // Anything else can't be sent to Loom as a type.
            .filter(|sent| sent.chars().all(|c| c.is_ascii_graphic()))
            .filter(|sent| sent != "application/octet-stream");
        Self {
            // Some programs don't say what a file is.
            content_type: sent_as.unwrap_or_else(|| {
                let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
                loom_client::content_type(extension).to_owned()
            }),
            content: part.decoded().into_owned(),
            name,
        }
    }
}

/// An entry's text: the subject as a heading, if there's one, and the
/// email's text.
pub fn content(subject: &str, text: &str) -> String {
    let subject = markdown::escape(&markdown::collapse(subject), None);
    match (subject.trim(), text) {
        ("", text) => text.to_owned(),
        (subject, "") => format!("# {subject}"),
        (subject, text) => format!("# {subject}\n\n{text}"),
    }
}

/// Whether a part of an email is HTML.
fn is_html(part: &MessagePart<'_>) -> bool {
    part.is_content_type("text", "html")
}

/// Whether the lines of a plain text part that end in a space go on in the
/// next one (RFC 3676).
fn is_flowed(part: &MessagePart<'_>) -> bool {
    part.content_type()
        .and_then(|content_type| content_type.attribute("format"))
        .is_some_and(|format| format.eq_ignore_ascii_case("flowed"))
}

/// Plain text, with its lines whole.
fn plain(text: &str, is_flowed: bool) -> String {
    let mut plain = String::with_capacity(text.len());
    for line in text.lines() {
        // A space is added before what could be taken for something else.
        let line = match line.strip_prefix(' ') {
            Some(line) if is_flowed => line,
            _ => line,
        };
        plain.push_str(line);
        // The signature's line ends in a space too.
        if !is_flowed || !line.ends_with(' ') || line == "-- " {
            plain.push('\n');
        }
    }
    plain
}

/// The text without its signature, which comes after a line with `-- `. HTML
/// loses the space.
fn without_signature(text: &str) -> &str {
    let mut end = text.len();
    let mut below = 0;
    for line in text.lines().rev() {
        // Lines are part of `text`, so this is where the line starts.
        let start = line.as_ptr() as usize - text.as_ptr() as usize;
        if line.trim_end() == "--" {
            end = start;
            break;
        }
        below += 1;
        if below > SIGNATURE_LINES {
            break;
        }
    }
    text[..end].trim_matches(['\n', '\r']).trim_end()
}

/// The addresses in some headers, which should be one, but nothing stops an
/// email from having more.
fn addresses<'a>(headers: impl Iterator<Item = AddressList<'a>>) -> Vec<String> {
    headers
        .flat_map(|list| list.mailboxes())
        .filter_map(|mailbox| mailbox.address())
        .map(str::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_headers() {
        let email = Email::read(
            7,
            b"From: Me <Me@Example.com>\r\n\
              To: \"Doe, J\" <me+mtae@example.com>, other@example.com\r\n\
              Cc: Third <third@example.com>\r\n\
              Delivered-To: me+bcc@example.com\r\n\
              Subject: =?utf-8?q?=40mtae_Caf=C3=A9_em?=\r\n =?utf-8?q?_Lisboa?=\r\n\
              Message-ID: <a/b@example.com>\r\n\
              Date: Sat, 26 Dec 2026 23:30:00 -0300\r\n\r\n",
        );
        assert_eq!(email.uid, 7);
        assert_eq!(email.id.as_deref(), Some("a/b@example.com"));
        assert_eq!(email.from, ["me@example.com"]);
        assert_eq!(
            email.to,
            [
                "me+mtae@example.com",
                "other@example.com",
                "third@example.com",
                "me+bcc@example.com"
            ]
        );
        assert_eq!(email.subject, "@mtae Café em Lisboa");
        assert_eq!(
            email.date.unwrap().to_rfc3339(),
            "2026-12-26T23:30:00-03:00"
        );
    }

    #[test]
    fn reads_every_sender() {
        let email = Email::read(
            1,
            b"From: me@example.com\r\nFrom: other@example.com\r\n\r\n",
        );
        assert_eq!(email.from, ["me@example.com", "other@example.com"]);
    }

    #[test]
    fn takes_what_is_missing() {
        assert_eq!(Email::read(0, b""), Email::default());
        assert_eq!(Email::read(0, b"X: y\r\n\r\n"), Email::default());
        assert_eq!(Body::read(b""), Body::default());
    }

    #[test]
    fn prefers_html() {
        let body = Body::read(
            b"Content-Type: multipart/mixed; boundary=x\r\n\r\n\
              --x\r\nContent-Type: multipart/alternative; boundary=y\r\n\r\n\
              --y\r\nContent-Type: text/plain\r\n\r\nThe tram\r\nwas full\r\n\
              --y\r\nContent-Type: text/html; charset=iso-8859-1\r\n\
              Content-Transfer-Encoding: quoted-printable\r\n\r\n\
              <div>The <b>tram</b> was full, *n=E3o*?</div><div>-- <br>Me</div>\r\n--y--\r\n\
              --x\r\nContent-Type: image/jpeg; name=a.jpg\r\n\
              Content-Disposition: attachment\r\n\r\nabc\r\n--x--\r\n",
        );
        assert_eq!(body.text, "The **tram** was full, *não*?");
        assert_eq!(
            body.files,
            [File {
                name: "a.jpg".to_owned(),
                content_type: "image/jpeg".to_owned(),
                content: b"abc".to_vec(),
            }]
        );
    }

    #[test]
    fn reads_files() {
        let part = |headers: &str, content: &str| format!("--x\r\n{headers}\r\n\r\n{content}\r\n");
        let email = [
            "Content-Type: multipart/mixed; boundary=x\r\n\r\n".to_owned(),
            part("Content-Type: text/plain", "Before"),
            // In the middle of the text, as Apple Mail does.
            part(
                "Content-Type: IMAGE/PNG; name=\"=?utf-8?q?S=C3=A3o.png?=\"\r\n\
                 Content-Disposition: inline\r\nContent-Transfer-Encoding: base64",
                "AP8K",
            ),
            part("Content-Type: text/plain", "After"),
            part(
                "Content-Type: application/octet-stream\r\n\
                 Content-Disposition: attachment; filename*=utf-8''caf%C3%A9.PDF",
                "pdf",
            ),
            part(
                "Content-Type: text/plain\r\n\
                 Content-Disposition: attachment; filename=notes.txt",
                "notes",
            ),
            part("Content-Type: message/rfc822", "Subject: Hi\r\n\r\nInner"),
            part(
                "Content-Type: caf\u{e9}/x\r\nContent-Disposition: attachment",
                "?",
            ),
            part(
                "Content-Type: application/pgp-keys; name=publickey.asc\r\n\
                 Content-Disposition: attachment",
                "key",
            ),
            part("Content-Type: application/pgp-signature", "signature"),
            "--x--\r\n".to_owned(),
        ];
        let body = Body::read(email.concat().as_bytes());
        assert_eq!(body.text, "Before\n\nAfter");
        let files: Vec<_> = body
            .files
            .iter()
            .map(|file| (&*file.name, &*file.content_type, &*file.content))
            .collect();
        assert_eq!(
            files,
            [
                ("São.png", "image/png", &b"\x00\xff\n"[..]),
                ("café.PDF", "application/pdf", b"pdf"),
                ("notes.txt", "text/plain", b"notes"),
                ("message.eml", "message/rfc822", b"Subject: Hi\r\n\r\nInner"),
                ("", "application/octet-stream", b"?"),
            ]
        );
    }

    #[test]
    fn reads_plain_text() {
        let read = |headers: &str, text: &str| {
            Body::read(format!("Content-Type: text/plain{headers}\r\n\r\n{text}").as_bytes()).text
        };
        assert_eq!(
            read("", "One\r\n two \r\n\r\n- *x*\r\n"),
            "One\n two \n\n- *x*"
        );
        assert_eq!(
            read(
                "; format=flowed",
                "The tram \r\nwas full.\r\n From here\r\n-- \r\nMe\r\n"
            ),
            "The tram was full.\nFrom here"
        );
    }

    #[test]
    fn leaves_signatures_out() {
        assert_eq!(without_signature("Hi\n\n-- \nMe\nLoom Inc."), "Hi");
        assert_eq!(without_signature("-- \nMe"), "");
        assert_eq!(without_signature("a -- b\n---\nc"), "a -- b\n---\nc");
        // What comes after a longer one isn't lost.
        let forwarded = format!("Hi\n-- \nMe\n{}", "line\n".repeat(SIGNATURE_LINES));
        assert_eq!(without_signature(&forwarded), forwarded.trim_end());
    }

    #[test]
    fn joins_subject_and_text() {
        assert_eq!(content("A *b*  c", "Text"), "# A \\*b\\* c\n\nText");
        assert_eq!(content("", "Text"), "Text");
        assert_eq!(content("A", ""), "# A");
        assert_eq!(content("", ""), "");
    }
}
