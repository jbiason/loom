//! Reading emails.

use chrono::{DateTime, FixedOffset};
use mail_parser::{AddressList, MessageParser};

/// What tells whether to bring an email, and to which thread. All addresses
/// are in lowercase.
#[derive(Debug, Default, PartialEq)]
pub struct Email {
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
    pub fn read(headers: &[u8]) -> Self {
        let Some(message) = MessageParser::default().parse_headers(headers) else {
            return Self::default();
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
            from: addresses(headers.all_from()),
            to,
            subject: message.subject().unwrap_or_default().trim().to_owned(),
            date: message
                .date()
                .and_then(|date| DateTime::parse_from_rfc3339(&date.to_rfc3339()).ok()),
        }
    }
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
            b"From: Me <Me@Example.com>\r\n\
              To: \"Doe, J\" <me+mtae@example.com>, other@example.com\r\n\
              Cc: Third <third@example.com>\r\n\
              Delivered-To: me+bcc@example.com\r\n\
              Subject: =?utf-8?q?=40mtae_Caf=C3=A9_em?=\r\n =?utf-8?q?_Lisboa?=\r\n\
              Date: Sat, 26 Dec 2026 23:30:00 -0300\r\n\r\n",
        );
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
        let email = Email::read(b"From: me@example.com\r\nFrom: other@example.com\r\n\r\n");
        assert_eq!(email.from, ["me@example.com", "other@example.com"]);
    }

    #[test]
    fn takes_what_is_missing() {
        assert_eq!(Email::read(b""), Email::default());
        assert_eq!(Email::read(b"X: y\r\n\r\n"), Email::default());
    }
}
