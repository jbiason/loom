//! The commands that show and change the configuration, each with its function.
//!
//! They can be used while the spinner is running, which only reads the
//! configuration, and does so at every check.

use crate::{
    cli::NewFilter,
    config::{self, Config, Filter, Since},
    filter::{self, Reason, Route},
    mailbox::{self, INBOX, Mailbox, Start},
    state::{self, Lock, State},
};

/// How many of a folder's emails `filter test` shows.
const TESTED: usize = 20;

/// The longest subject `filter test` shows in full.
const SUBJECT_WIDTH: usize = 40;

/// `filter list`
pub fn filter_list(name: &str) -> Result<(), String> {
    let config = load(name)?;
    if config.filters.is_empty() {
        println!("No filters yet, so no email is brought. `filter add` adds one.");
        return Ok(());
    }
    let cells = |filter: &Filter| {
        let keyword = filter.keyword.clone().unwrap_or_default();
        let folder = filter.folder.clone().unwrap_or_default();
        let since = filter
            .since
            .map_or(String::new(), |since| since.to_string());
        [keyword, folder, since, filter.thread.clone()]
    };
    let header = ["KEYWORD", "FOLDER", "SINCE", "THREAD"].map(str::to_owned);
    let rows: Vec<_> = std::iter::once(header)
        .chain(config.filters.iter().map(cells))
        .collect();
    let width = |column: usize| {
        let widths = rows.iter().map(|row| row[column].chars().count());
        widths.max().unwrap_or(0)
    };
    let (keyword_width, folder_width, since_width) = (width(0), width(1), width(2));
    for [keyword, folder, since, thread] in &rows {
        println!(
            "{keyword:keyword_width$}  {folder:folder_width$}  {since:since_width$}  {thread}"
        );
    }
    Ok(())
}

/// `filter add`
pub fn filter_add(name: &str, new: &NewFilter) -> Result<(), String> {
    let mut config = load(name)?;
    let mut filter = Filter {
        thread: new.thread.clone(),
        keyword: new.keyword.clone(),
        folder: new.folder.clone(),
        since: new.since,
    };
    // Checked before asking the mail server for anything.
    config.filters.push(filter.clone());
    config.check()?;

    let mut existing = None;
    if let Some(folder) = &new.folder {
        let error = |error: mailbox::Error| error.to_string();
        let mut mailbox = Mailbox::open(&config.imap).map_err(error)?;
        let folder = mailbox::find_folder(&mailbox.folders().map_err(error)?, folder)?;
        filter.folder = Some(folder.clone());
        if filter.since != Some(Since::Now) {
            let (_, uids) = mailbox.open_folder(&folder, 0).map_err(error)?;
            let emails = mailbox.headers(&uids).map_err(error)?;
            let brought = emails.iter().filter(|email| {
                matches!(filter::route(&config, &folder, email), Route::Thread(to, _) if *to == filter)
            });
            existing = Some(brought.count());
        }
        start_folder(name, &folder, filter.since, &mut mailbox)?;
        mailbox.close();
    }
    save(name, &config)?;

    println!("Added.");
    if let Some(keyword) = &filter.keyword {
        println!("{}", config.how_to_send(keyword));
    }
    if let Some(folder) = &filter.folder {
        match existing {
            None => println!("Only what gets to {folder} from now on will be brought."),
            Some(0) => println!("No email in {folder} matches yet; new ones will be brought."),
            Some(1) => println!("The email in {folder} that matches will be brought too."),
            Some(count) => {
                println!("The {count} emails in {folder} that match will be brought too.");
            }
        }
    }
    Ok(())
}

/// Notes where the spinner has to start reading a new filter's folder. If
/// it's running, it does this itself at its next check, as only one of the two
/// can write the state.
fn start_folder(
    name: &str,
    folder: &str,
    since: Option<Since>,
    mailbox: &mut Mailbox,
) -> Result<(), String> {
    let error = |error| format!("failed to update {}: {error}", state::path(name).display());
    let _lock = match state::lock(name).map_err(error)? {
        Lock::Held(file) => file,
        Lock::Taken => return Ok(()),
    };
    let mut state = State::load(name).map_err(error)?;
    let start = match since {
        Some(Since::Now) => Start::Now,
        Some(Since::Day(_)) | None => Start::All,
    };
    let position = mailbox
        .position(folder, start)
        .map_err(|error| error.to_string())?;
    state.folders.insert(folder.to_owned(), position);
    state.save(name).map_err(error)
}

/// `filter remove`, by the filter's keyword or folder.
pub fn filter_remove(name: &str, which: &str) -> Result<(), String> {
    let mut config = load(name)?;
    let keyword = config::parse_keyword(which).ok();
    let matches = |filter: &Filter| {
        let is_inbox = which.eq_ignore_ascii_case(INBOX) && filter.folder.as_deref() == Some(INBOX);
        (keyword.is_some() && filter.keyword == keyword)
            || filter.folder.as_deref() == Some(which)
            || is_inbox
    };
    let found: Vec<_> = (0..config.filters.len())
        .filter(|index| matches(&config.filters[*index]))
        .collect();
    let index = match found[..] {
        [index] => index,
        [] => {
            return Err(format!(
                "no filter has the keyword or folder {which:?}; `filter list` shows them"
            ));
        }
        _ => {
            return Err(format!(
                "one filter has the keyword {which:?} and another the folder; use @{which} for the \
                 keyword's, or remove the folder's from {}",
                config::path(name).display()
            ));
        }
    };
    let removed = config.filters.remove(index);
    save(name, &config)?;
    println!("Removed the filter for {:?}.", removed.thread);
    println!("What it brought stays in Loom.");
    Ok(())
}

/// `filter test`
pub fn filter_test(name: &str) -> Result<(), String> {
    let config = load(name)?;
    let mut mailbox = Mailbox::open(&config.imap).map_err(|error| error.to_string())?;
    let filters = config.filters.iter();
    let folders = filters
        .filter_map(|filter| filter.folder.as_deref())
        .filter(|folder| *folder != INBOX);
    let mut emails = Vec::new();
    for folder in std::iter::once(INBOX).chain(folders) {
        let latest = mailbox
            .open_folder(folder, 0)
            .and_then(|(_, uids)| mailbox.headers(&uids[uids.len().saturating_sub(TESTED)..]));
        match latest {
            Ok(found) => emails.extend(found.into_iter().map(|email| (folder, email))),
            Err(error @ mailbox::Error::Refused(_)) => {
                println!("Can't read the folder {folder:?}: {error}.");
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    mailbox.close();
    if emails.is_empty() {
        println!("There are no emails to test.");
        return Ok(());
    }

    println!("Where the latest emails would go, if they arrived now:");
    emails.sort_by_key(|(_, email)| std::cmp::Reverse(email.date));
    for (folder, email) in &emails {
        let date = match email.date {
            Some(date) => date.format("%b %d %H:%M").to_string(),
            None => "no date".to_owned(),
        };
        let subject = shorten(&email.subject);
        let to = match filter::route(&config, folder, email) {
            Route::Thread(filter, by) => format!("{} ({by})", filter.thread),
            Route::Ignored(Reason::NoFilter) => "ignored: no keyword".to_owned(),
            Route::Ignored(reason) => format!("ignored: {reason}"),
        };
        println!("{date:12}  {subject:SUBJECT_WIDTH$}  {to}");
    }
    Ok(())
}

/// A subject that fits in its column, without what could upset the terminal.
fn shorten(subject: &str) -> String {
    let mut subject: String = subject.chars().filter(|c| !c.is_control()).collect();
    if let Some((end, _)) = subject.char_indices().nth(SUBJECT_WIDTH) {
        subject.truncate(end);
        subject.pop();
        subject.push('…');
    }
    subject
}

/// `sender list`
pub fn sender_list(name: &str) -> Result<(), String> {
    for address in &load(name)?.from {
        println!("{address}");
    }
    Ok(())
}

/// `sender add`
pub fn sender_add(name: &str, address: &str) -> Result<(), String> {
    let mut config = load(name)?;
    if config.from.iter().any(|from| from == address) {
        println!("{address} was accepted already.");
        return Ok(());
    }
    config.from.push(address.to_owned());
    save(name, &config)?;
    println!("Emails from {address} are accepted now.");
    Ok(())
}

/// `sender remove`
pub fn sender_remove(name: &str, address: &str) -> Result<(), String> {
    let mut config = load(name)?;
    let before = config.from.len();
    config.from.retain(|from| from != address);
    if config.from.len() == before {
        return Err(format!("{address} isn't an accepted sender"));
    }
    if config.from.is_empty() {
        return Err(format!(
            "{address} is the only accepted sender; add another one first"
        ));
    }
    save(name, &config)?;
    println!("Emails from {address} aren't accepted anymore.");
    Ok(())
}

/// The configuration of `name`, which has to exist already.
fn load(name: &str) -> Result<Config, String> {
    config::load(name)?.ok_or_else(|| {
        format!("{name:?} has no configuration yet; run `spinner-email {name}` first")
    })
}

/// Saves the configuration of `name`.
fn save(name: &str, config: &Config) -> Result<(), String> {
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", config::path(name).display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_subjects() {
        assert_eq!(shorten("Olá\u{1b}[31m"), "Olá[31m");
        let long = "é".repeat(SUBJECT_WIDTH + 1);
        assert_eq!(
            shorten(&long),
            format!("{}…", "é".repeat(SUBJECT_WIDTH - 1))
        );
        let fits = "é".repeat(SUBJECT_WIDTH);
        assert_eq!(shorten(&fits), fits);
    }
}
