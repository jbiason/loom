//! Which thread an email goes to, if any.

use std::fmt;

use chrono::NaiveDate;

use crate::{
    config::{Config, Filter, Since},
    email::Email,
    mailbox::INBOX,
};

/// Where an email goes.
#[derive(Debug, PartialEq)]
pub enum Route<'a> {
    /// To the thread of this filter.
    Thread(&'a Filter, By),

    /// Nowhere.
    Ignored(Reason),
}

/// What of a filter an email matched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    Folder,
    Address,
    Subject,
}

/// Why an email is ignored.
#[derive(Debug, PartialEq)]
pub enum Reason {
    NoSender,

    /// It's from someone who isn't accepted.
    Stranger(String),

    /// It's older than what its folder's filter takes.
    Before(NaiveDate),

    /// It has a keyword, but no filter does. It may be a typo.
    UnknownKeyword(String),

    /// It has nothing for a filter.
    NoFilter,
}

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Folder => "folder",
            Self::Address => "address",
            Self::Subject => "subject",
        })
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSender => f.write_str("it has no sender"),
            Self::Stranger(address) => write!(f, "{address} isn't accepted"),
            Self::Before(day) => write!(f, "it's from before {day}"),
            Self::UnknownKeyword(keyword) => write!(f, "no filter for {keyword:?}"),
            Self::NoFilter => f.write_str("no filter"),
        }
    }
}

/// Finds where an email in `folder` goes.
///
/// Its folder's filter wins, and then the keyword in its address, and the
/// first known one in its subject. The inbox is the exception: every email
/// starts there, so its filter only takes the ones without a known keyword.
/// Keywords only count in the inbox.
pub fn route<'a>(config: &'a Config, folder: &str, email: &Email) -> Route<'a> {
    if email.from.is_empty() {
        return Route::Ignored(Reason::NoSender);
    }
    // All of them, so that adding an accepted one isn't enough.
    if let Some(stranger) = email.from.iter().find(|from| !config.from.contains(from)) {
        return Route::Ignored(Reason::Stranger(stranger.clone()));
    }

    let mut unknown = None;
    if folder == INBOX {
        let in_address = email.to.iter().filter_map(|to| address_keyword(to));
        let in_subject = subject_keywords(&email.subject);
        let keywords = in_address
            .map(|keyword| (keyword, By::Address))
            .chain(in_subject.map(|(_, keyword)| (keyword, By::Subject)));
        for (keyword, by) in keywords {
            let keyword = keyword.to_ascii_lowercase();
            let filter = config
                .filters
                .iter()
                .find(|filter| filter.keyword.as_ref() == Some(&keyword));
            if let Some(filter) = filter {
                return Route::Thread(filter, by);
            }
            unknown.get_or_insert(keyword);
        }
    }

    let filter = config
        .filters
        .iter()
        .find(|filter| filter.folder.as_deref() == Some(folder));
    match (filter, unknown) {
        (Some(filter), _) => match (filter.since, email.date) {
            (Some(Since::Day(day)), Some(date)) if date.date_naive() < day => {
                Route::Ignored(Reason::Before(day))
            }
            _ => Route::Thread(filter, By::Folder),
        },
        (None, Some(keyword)) => Route::Ignored(Reason::UnknownKeyword(keyword)),
        (None, None) => Route::Ignored(Reason::NoFilter),
    }
}

/// What comes after the `+` in the user's part of an address.
fn address_keyword(address: &str) -> Option<&str> {
    let (user, _) = address.rsplit_once('@')?;
    let (_, keyword) = user.split_once('+')?;
    Some(keyword).filter(|keyword| !keyword.is_empty())
}

/// The subject without the `@` keywords that are `keyword`.
pub fn without_keyword(subject: &str, keyword: &str) -> String {
    let mut left = String::with_capacity(subject.len());
    let mut from = 0;
    for (at, found) in subject_keywords(subject) {
        if found.eq_ignore_ascii_case(keyword) {
            left.push_str(&subject[from..at]);
            from = at + 1 + found.len();
            // What separated it from the text: "@mtae: Lisbon".
            if subject[from..].starts_with([':', ',', '.']) {
                from += 1;
            }
        }
    }
    left.push_str(&subject[from..]);
    let left = left.replace("()", "");
    left.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words after an `@` in a subject, with where the `@` is. Not the ones
/// that are part of something else, such as an email address.
fn subject_keywords(subject: &str) -> impl Iterator<Item = (usize, &str)> {
    subject.match_indices('@').filter_map(|(at, _)| {
        let after = &subject[at + 1..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(after.len());
        let (keyword, rest) = after.split_at(end);
        // A dot may end the sentence, or be inside a server's name.
        let next = rest.strip_prefix('.').unwrap_or(rest).chars().next();
        let is_word = !keyword.is_empty()
            && !subject[..at].ends_with(|c: char| !c.is_whitespace() && c != '(')
            && !rest.starts_with('@')
            && !next.is_some_and(char::is_alphanumeric);
        is_word.then_some((at, keyword))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Encryption, ImapConfig, LoomConfig, default_interval};

    /// A configuration with these filters: thread, keyword, folder, since.
    fn config(filters: &[(&str, &str, &str, &str)]) -> Config {
        let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
        Config {
            from: vec!["me@example.com".to_owned(), "work@example.com".to_owned()],
            archive: None,
            interval: default_interval(),
            loom: LoomConfig {
                url: String::new(),
                token: String::new(),
            },
            imap: ImapConfig {
                server: String::new(),
                port: 993,
                encryption: Encryption::Tls,
                certificate: None,
                username: String::new(),
                password: String::new(),
            },
            filters: filters
                .iter()
                .map(|(thread, keyword, folder, since)| Filter {
                    thread: (*thread).to_owned(),
                    keyword: some(keyword),
                    folder: some(folder),
                    since: some(since).map(|since| since.parse().unwrap()),
                })
                .collect(),
        }
    }

    /// An email from `me@example.com`, sent on June 1st at 23:30, three hours
    /// behind UTC.
    fn email(to: &str, subject: &str) -> Email {
        Email {
            from: vec!["me@example.com".to_owned()],
            to: vec![to.to_owned()],
            subject: subject.to_owned(),
            date: Some("2026-06-01T23:30:00-03:00".parse().unwrap()),
            ..Email::default()
        }
    }

    /// Where it goes, as `thread (by)`, or why it doesn't.
    fn go(config: &Config, folder: &str, email: &Email) -> String {
        match route(config, folder, email) {
            Route::Thread(filter, by) => format!("{} ({by})", filter.thread),
            Route::Ignored(reason) => reason.to_string(),
        }
    }

    #[test]
    fn finds_keywords() {
        let config = config(&[("Europe", "mtae", "", ""), ("Work", "work", "", "")]);
        for (to, subject, expected) in [
            ("me+mtae@example.com", "Hi", "Europe (address)"),
            ("me+MTAE@example.com", "Hi", "Europe (address)"),
            ("me@example.com", "@mtae Hi", "Europe (subject)"),
            ("me@example.com", "Hi @Mtae.", "Europe (subject)"),
            ("me@example.com", "Hi (@mtae): x", "Europe (subject)"),
            // The address wins, and then the first known one.
            ("me+work@example.com", "@mtae", "Work (address)"),
            ("me+typo@example.com", "@mtae", "Europe (subject)"),
            ("me@example.com", "@typo @work @mtae", "Work (subject)"),
            ("me@example.com", "@mtea Hi", "no filter for \"mtea\""),
            ("me+@example.com", "Hi", "no filter"),
            // Not keywords.
            ("me@example.com", "To x@mtae", "no filter"),
            (
                "me@example.com",
                "On @mtae.com and @mtae@x.com",
                "no filter",
            ),
            ("me@example.com", "@mtaé @ mtae", "no filter"),
        ] {
            assert_eq!(
                go(&config, INBOX, &email(to, subject)),
                expected,
                "{to} {subject}"
            );
        }
    }

    #[test]
    fn takes_keywords_out() {
        for (subject, left) in [
            ("@mtae Arrived in Lisbon", "Arrived in Lisbon"),
            ("@MTAE: Arrived", "Arrived"),
            ("Arrived  @mtae in Lisbon", "Arrived in Lisbon"),
            ("Arrived (@mtae)", "Arrived"),
            ("Arrived @mtae.", "Arrived"),
            ("@work @mtae x@mtae @mtaeé", "@work x@mtae @mtaeé"),
            ("@mtae", ""),
            ("Olá, São Paulo", "Olá, São Paulo"),
        ] {
            assert_eq!(without_keyword(subject, "mtae"), left, "{subject}");
        }
    }

    #[test]
    fn takes_only_accepted_senders() {
        let config = config(&[("Europe", "mtae", "Trips", "")]);
        let mut email = email("me+mtae@example.com", "");
        for from in [
            &["shop@example.com"][..],
            &["me@example.com", "shop@example.com"],
        ] {
            email.from = from.iter().map(|from| (*from).to_owned()).collect();
            for folder in [INBOX, "Trips"] {
                assert_eq!(
                    go(&config, folder, &email),
                    "shop@example.com isn't accepted"
                );
            }
        }
        email.from.clear();
        assert_eq!(go(&config, INBOX, &email), "it has no sender");
        email.from = vec!["work@example.com".to_owned()];
        assert_eq!(go(&config, INBOX, &email), "Europe (address)");
    }

    #[test]
    fn folders_win() {
        let config = config(&[
            ("Europe", "mtae", "", ""),
            ("Trips", "", "Trips", "2026-06-01"),
            ("Old", "", "Old", "2026-06-02"),
            ("New", "", "New", "now"),
        ]);
        let email = email("me+mtae@example.com", "@mtae");
        assert_eq!(go(&config, "Trips", &email), "Trips (folder)");
        // By the day where the email was sent, which was the next one in UTC.
        assert_eq!(go(&config, "Old", &email), "it's from before 2026-06-02");
        assert_eq!(go(&config, "New", &email), "New (folder)");
        assert_eq!(go(&config, "Other", &email), "no filter");
    }

    #[test]
    fn the_inbox_takes_what_is_left() {
        let config = config(&[("Journal", "", INBOX, ""), ("Europe", "mtae", "", "")]);
        for (subject, expected) in [
            ("@mtae Hi", "Europe (subject)"),
            ("Hi", "Journal (folder)"),
            ("@typo Hi", "Journal (folder)"),
        ] {
            assert_eq!(
                go(&config, INBOX, &email("me@example.com", subject)),
                expected
            );
        }
    }
}
