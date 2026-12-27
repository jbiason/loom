//! The conversations in the terminal: the first run with a new name, and
//! bringing emails again with `--from`.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use chrono::NaiveDate;
use loom_client::terminal::{ask, ask_choice, ask_default, ask_loom, ask_optional, ask_password};

use crate::{
    config::{self, Config, Encryption, Filter, ImapConfig, Since},
    mailbox::{self, Connection, Folder, INBOX, Mailbox, Start},
    state::{self, State},
    sync,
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
    for filter in &config.filters {
        if let Some(keyword) = &filter.keyword {
            println!("To add a knot to {:?}:", filter.thread);
            println!("{}", config.how_to_send(keyword));
        }
    }
    Ok(config)
}

/// Marks the emails since `day` in `state` to be sent again, and saves it, or
/// returns `None` if the user doesn't want to go on.
pub fn start_again(
    name: &str,
    day: NaiveDate,
    config: &Config,
    mut state: State,
) -> Result<Option<State>, String> {
    let mut mailbox = Mailbox::open(&config.imap).map_err(|error| error.to_string())?;
    let marked = sync::mark_since(day, config, &mut mailbox, &mut state)
        .map_err(|error| error.to_string())?;
    mailbox.close();
    if marked.emails == 0 {
        println!("There are no emails since {day} to send again; going on with new ones.");
        return Ok(Some(state));
    }

    println!("Emails since {day} to send to Loom: {}.", marked.emails);
    if marked.sent_before > 0 {
        println!(
            "Of those, sent before: {}. Changes made to",
            marked.sent_before
        );
        println!("their knots in Loom are lost, and the ones deleted there come back.");
    }
    if !ask_yes("Go on?") {
        return Ok(None);
    }
    state
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    Ok(Some(state))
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
        .or_else(|| folders.iter().find(|folder| folder.name == "Archive"));
    let name = match archive {
        Some(folder) => folder.name.clone(),
        None => loop {
            match check_folder(folders, &ask("Folder to archive them in: ")) {
                Some(name) if name != INBOX => break name,
                Some(_) => println!("  Error: they're already there."),
                None => {}
            }
        },
    };
    println!("  They'll go to {name:?}.");
    Ok(Some(name))
}

/// Asks how long to wait between checks.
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

    let mut position = |folder: &str, start| {
        mailbox
            .position(folder, start)
            .map_err(|error| error.to_string())
    };
    if let Some(folder) = &filter.folder {
        // A day is only in the filter, and not in the position, since what's
        // moved to the folder later can be older too.
        let (since, start) = match ask_start(folder, Start::All) {
            Start::All => (None, Start::All),
            Start::Since(day) => (Some(Since::Day(day)), Start::All),
            Start::Now => (Some(Since::Now), Start::Now),
        };
        let position = position(folder, start)?;
        state.folders.insert(folder.clone(), position);
        filter.since = since;
    }
    // The inbox is always read, for the keywords added later. If the filter is
    // for all of it, that was asked already.
    let start = match filter.keyword {
        Some(_) if filter.folder.as_deref() != Some(INBOX) => ask_start("the inbox", Start::Now),
        _ => Start::Now,
    };
    state.inbox = Some(position(INBOX, start)?);
    Ok(filter)
}

/// Asks for a filter's keyword until it's a valid one, or none.
fn ask_keyword() -> Option<String> {
    loop {
        let answer = ask_optional("Keyword (empty for none): ")?;
        match config::parse_keyword(&answer) {
            Ok(keyword) => return Some(keyword),
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks for a filter's folder until it's one that exists, or none.
fn ask_folder(folders: &[Folder]) -> Option<String> {
    loop {
        let answer = ask_optional("Folder (empty for none): ")?;
        if let Some(name) = check_folder(folders, &answer) {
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

/// Asks for the day to bring emails since, until it's a valid one.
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

/// Asks a yes or no question. Anything but a yes is a no.
fn ask_yes(question: &str) -> bool {
    let answer = ask_default(&format!("{question} (y/n)"), "n");
    matches!(answer.as_str(), "y" | "Y" | "yes")
}

/// The folder the user typed, if there's one. If not, tells which there are.
fn check_folder(folders: &[Folder], name: &str) -> Option<String> {
    mailbox::find_folder(folders, name)
        .map_err(|error| println!("  Error: {error}"))
        .ok()
}
