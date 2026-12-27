//! The conversation in the terminal: the first run with a new name.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use chrono::NaiveDate;
use loom_client::terminal::{ask, ask_choice, ask_default, ask_loom, ask_optional, ask_password};

use crate::{
    config::{self, Config, Encryption, Filter, ImapConfig},
    mailbox::{self, Connection, Folder, INBOX, Mailbox, Start},
    state::{self, State},
};

/// Loom's API address when none is given.
const DEFAULT_API: &str = "http://127.0.0.1:8081";

/// Asks for everything `name` needs, and saves it: how to log in to Loom and
/// to the mailbox, whose emails to bring, and the first filter.
pub fn first_run(name: &str, api: Option<&str>) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let (loom, _) = ask_loom(api.unwrap_or(DEFAULT_API));
    let (imap, mut mailbox) = ask_mailbox();
    let folders = mailbox.folders().map_err(|error| error.to_string())?;
    let from = ask_senders(&imap.username);
    let archive = ask_archive(&mut mailbox, &folders)?;
    let interval = ask_interval();
    println!("Now the first filter: which emails go to which thread.");
    let mut state = State::default();
    let filter = ask_filter(&mut mailbox, &folders, &mut state)?;
    mailbox.close();

    let help = filter.keyword.as_deref().map(|keyword| {
        let address = from[0].replacen('@', &format!("+{keyword}@"), 1);
        format!("send an email to\n{address}, or with @{keyword} in the subject")
    });
    let thread = filter.thread.clone();
    let config = Config {
        from,
        archive,
        interval,
        loom,
        imap,
        filters: vec![filter],
    };
    // The configuration goes last: once it's there, the first run is over.
    state
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    if let Some(help) = help {
        println!("To add a knot to {thread:?}, {help}.");
    }
    Ok(config)
}

/// Asks for the mail server until it answers, then for the login until it
/// works.
fn ask_mailbox() -> (ImapConfig, Mailbox) {
    let mut config = ask_server();
    loop {
        config.username = ask("Username: ");
        config.password = ask_password("Password: ");
        match Mailbox::open(&config) {
            Ok(mailbox) => {
                println!("  Logged in.");
                return (config, mailbox);
            }
            // The server is right, so only the login is asked again.
            Err(error @ mailbox::Error::WrongLogin(_)) => println!("  Error: {error}."),
            Err(error) => {
                println!("  Error: {error}.");
                config = ask_server();
            }
        }
    }
}

/// Asks for the mail server until it answers, and whether to trust its
/// certificate if the system doesn't. The login is left empty.
fn ask_server() -> ImapConfig {
    loop {
        let server = ask("IMAP server (such as imap.example.com): ");
        let port = ask_number("Port", 993);
        // 993 is the one for connections encrypted from the start.
        let encryption = match ask_choice(
            "Encryption: (1) from the start, (2) STARTTLS",
            2,
            if port == 993 { 1 } else { 2 },
        ) {
            1 => Encryption::Tls,
            _ => Encryption::StartTls,
        };
        let mut config = ImapConfig {
            server,
            port,
            encryption,
            certificate: None,
            username: String::new(),
            password: String::new(),
        };
        let mut opened = Connection::open(&config);
        if let Err(mailbox::Error::Untrusted(rejected)) = &opened {
            println!("  The system doesn't trust this server's certificate:");
            println!("    {}", rejected.reason);
            println!("    SHA-256 {}", rejected.fingerprint);
            println!("  That's normal for a program on this computer, such as Proton Mail");
            println!("  Bridge. For any other server, someone may be in between.");
            if !ask_yes("Trust it from now on?") {
                continue;
            }
            config.certificate = Some(rejected.fingerprint);
            opened = Connection::open(&config);
        }
        match opened {
            Ok(_) => return config,
            Err(error) => {
                println!("  Error: {error}.");
                println!("  Check the address, the port and the encryption.");
            }
        }
    }
}

/// Asks whose emails to accept, offering the username if it's an address.
fn ask_senders(username: &str) -> Vec<String> {
    loop {
        let question = "Accept emails from (with commas between several)";
        let answer = match config::parse_address(username) {
            Ok(address) => ask_default(question, &address),
            Err(_) => ask(&format!("{question}: ")),
        };
        match answer.split(',').map(config::parse_address).collect() {
            Ok(addresses) => return addresses,
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks whether to archive the emails brought, and returns the folder for
/// them. If the server doesn't tell which one it is, asks for it.
fn ask_archive(mailbox: &mut Mailbox, folders: &[Folder]) -> Result<Option<String>, String> {
    if !mailbox.can_move().map_err(|error| error.to_string())? {
        println!("This server can't move emails, so the ones brought will stay in the inbox.");
        return Ok(None);
    }
    if !ask_yes("Archive the emails in the inbox after bringing them?") {
        return Ok(None);
    }
    let archive = folders
        .iter()
        .find(|folder| folder.is_archive)
        .or_else(|| find(folders, "Archive"));
    let name = match archive {
        Some(folder) => folder.name.clone(),
        None => loop {
            match find_or_list(folders, &ask("Folder to archive them in: ")) {
                Some(name) if name != INBOX => break name,
                Some(_) => println!("  Error: they're already there."),
                None => {}
            }
        },
    };
    println!("  They'll go to {name:?}.");
    Ok(Some(name))
}

fn ask_interval() -> std::num::NonZeroU32 {
    ask_number("Minutes between checks", config::default_interval())
}

/// Asks for a filter, and where to start reading the inbox and its folder,
/// which goes to `state`.
fn ask_filter(
    mailbox: &mut Mailbox,
    folders: &[Folder],
    state: &mut State,
) -> Result<Filter, String> {
    let mut filter = Filter {
        thread: ask_default("Thread", "Journal"),
        ..Filter::default()
    };
    while filter.keyword.is_none() && filter.folder.is_none() {
        filter.keyword = ask_keyword();
        filter.folder = ask_folder(folders);
        if filter.keyword.is_none() && filter.folder.is_none() {
            println!("  Error: it needs a keyword, a folder, or both.");
        }
    }

    let mut start_at = |folder: &str, start| {
        let position = mailbox
            .position(folder, start)
            .map_err(|error| error.to_string())?;
        state.folders.insert(folder.to_owned(), position);
        Ok::<_, String>(())
    };
    if let Some(folder) = &filter.folder {
        // The day is in the filter, not in the position: emails put there
        // later can be older too.
        match ask_start(folder, Start::All) {
            Start::Since(day) => {
                filter.since = Some(day);
                start_at(folder, Start::All)?;
            }
            start => start_at(folder, start)?,
        }
    }
    // The inbox is always read, for the keywords added later.
    if filter.folder.as_deref() != Some(INBOX) {
        let start = match filter.keyword {
            Some(_) => ask_start("the inbox", Start::Now),
            None => Start::Now,
        };
        start_at(INBOX, start)?;
    }
    Ok(filter)
}

fn ask_keyword() -> Option<String> {
    loop {
        let answer = ask_optional("Keyword (empty for none): ")?;
        match config::parse_keyword(&answer) {
            Ok(keyword) => return Some(keyword),
            Err(error) => println!("  Error: {error}."),
        }
    }
}

fn ask_folder(folders: &[Folder]) -> Option<String> {
    loop {
        let answer = ask_optional("Folder (empty for none): ")?;
        if let Some(name) = find_or_list(folders, &answer) {
            return Some(name);
        }
    }
}

/// Asks which of the emails already in a folder to bring, offering all or
/// none.
fn ask_start(folder: &str, default: Start) -> Start {
    let question = format!("Emails already in {folder}: (1) none, (2) since a day, (3) all");
    match ask_choice(&question, 3, if default == Start::All { 3 } else { 1 }) {
        1 => Start::Now,
        2 => Start::Since(ask_day()),
        _ => Start::All,
    }
}

fn ask_day() -> NaiveDate {
    loop {
        match ask("Since (such as 2026-12-01): ").parse() {
            Ok(day) => return day,
            Err(_) => println!("  Error: that isn't a day."),
        }
    }
}

/// Asks for a number until it's one that fits, offering `default`.
fn ask_number<T: std::fmt::Display + std::str::FromStr>(question: &str, default: T) -> T {
    let default = default.to_string();
    loop {
        match ask_default(question, &default).parse() {
            Ok(number) => return number,
            Err(_) => println!("  Error: that number doesn't work here."),
        }
    }
}

fn ask_yes(question: &str) -> bool {
    let answer = ask_default(&format!("{question} (y/n)"), "n");
    matches!(answer.as_str(), "y" | "Y" | "yes")
}

/// The folder with this name. Only the inbox's ignores case.
fn find<'a>(folders: &'a [Folder], name: &str) -> Option<&'a Folder> {
    folders.iter().find(|folder| {
        folder.name == name
            || (folder.name.eq_ignore_ascii_case(INBOX) && name.eq_ignore_ascii_case(INBOX))
    })
}

/// The name of the folder the user typed. If there's none, shows the ones
/// there are.
fn find_or_list(folders: &[Folder], name: &str) -> Option<String> {
    if name.eq_ignore_ascii_case(INBOX) {
        return Some(INBOX.to_owned());
    }
    let found = find(folders, name).map(|folder| folder.name.clone());
    if found.is_none() {
        println!("  Error: there's no folder {name:?}. The ones there are:");
        for folder in folders {
            println!("    {}", folder.name);
        }
    }
    found
}
