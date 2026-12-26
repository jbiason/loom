//! The conversation in the terminal: the first run with a new name, logging
//! in to the server again, and starting from another post.
//!
//! An answer that doesn't work is asked for again, and nothing is saved
//! until everything does, so a conversation cut short leaves nothing behind.

use std::{
    io::{self, Write},
    process,
    str::FromStr,
};

use loom_client::{Login, Loom};

use crate::{
    config::{self, Config, LoomConfig, ServerConfig},
    server::{self, Account, Server},
    state::{self, State},
};

/// Loom's API address when none is given.
const DEFAULT_API: &str = "http://127.0.0.1:8081";

/// Where to start getting the posts from.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// The account's first post.
    All,
    /// The post at this address, included.
    Post(String),
    /// The next one posted.
    Now,
}

impl FromStr for Start {
    type Err = String;

    fn from_str(answer: &str) -> Result<Self, String> {
        match answer {
            "all" => Ok(Self::All),
            "now" => Ok(Self::Now),
            address if address.contains("://") => Ok(Self::Post(address.to_owned())),
            _ => Err("use `all`, `now`, or the address of a post".to_owned()),
        }
    }
}

/// Asks for everything `name` needs, and saves it: how to log in to Loom and
/// to the server, the thread, and where to start (unless `from` tells it).
pub fn first_run(name: &str, api: Option<&str>, from: Option<&Start>) -> Result<Config, String> {
    println!("No configuration for {name:?} yet; let's make one.");
    let loom = ask_loom(api.unwrap_or(DEFAULT_API));
    let (server, account, token) = ask_server();
    let thread = ask_default("Thread", &capitalized(name));
    let state = match from.map(|from| start_state(from, &server, &account)) {
        Some(Ok(state)) => state,
        Some(Err(error)) => {
            println!("  Error: {error}.");
            ask_start(&server, &account)
        }
        None => ask_start(&server, &account),
    };

    let config = Config {
        thread,
        replies: false,
        interval: config::default_interval(),
        loom,
        server: ServerConfig {
            url: server.url().to_owned(),
            token,
            account_id: account.id,
            username: account.username,
        },
    };
    // The configuration goes last: once it's there, the first run is over.
    state
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    save(name, &config)?;
    Ok(config)
}

/// Logs in to the configured server again, as the same account, and saves
/// the new token.
pub fn login_again(name: &str, mut config: Config) -> Result<Config, String> {
    let server = Server::new(&config.server.url);
    let app = server.register().map_err(|error| error.to_string())?;
    let (_, account, token) = ask_code(server, &app);
    if account.id != config.server.account_id {
        return Err(format!(
            "that's @{}, but {name:?} is for @{}; use another name for another account",
            account.username, config.server.username
        ));
    }
    config.server.token = token;
    config.server.username = account.username;
    save(name, &config)?;
    Ok(config)
}

/// Moves the state of `name` to start from `from`, and saves it. Returns
/// `None` if the user doesn't want to after all: going back sends posts that
/// Loom has already, so it asks before.
///
/// The posts left to try again are forgotten: they come with the others, or
/// are among the ones to skip.
pub fn start_again(
    name: &str,
    from: &Start,
    config: &Config,
    state: State,
) -> Result<Option<State>, String> {
    let server = Server::new(&config.server.url).with_token(&config.server.token);
    let account = server.account().map_err(|error| error.to_string())?;
    let new = start_state(from, &server, &account)?;
    if *from != Start::Now {
        println!("The posts from there on that are already in Loom are sent again: changes");
        println!("made to them in Loom are lost, and the ones deleted there come back.");
        if !matches!(ask_default("Go on? (y/n)", "n").as_str(), "y" | "Y" | "yes") {
            return Ok(None);
        }
    }
    // The posts in Loom stay, so their edits still matter.
    let new = State {
        edits: state.edits,
        ..new
    };
    new.save(name)
        .map_err(|error| format!("failed to save {}: {error}", state::path(name).display()))?;
    Ok(Some(new))
}

fn save(name: &str, config: &Config) -> Result<(), String> {
    let path = config::path(name);
    config
        .save(name)
        .map_err(|error| format!("failed to save {}: {error}", path.display()))?;
    println!("Saved to {}.", path.display());
    Ok(())
}

/// Asks for Loom's API address, offering `default`, and the token, until
/// they work.
fn ask_loom(default: &str) -> LoomConfig {
    loop {
        let url = ask_default("Loom's API", default);
        loop {
            let token = ask("Loom token (from Settings > Spinners): ");
            match Loom::new(&url, Login::Token(token.clone())).health() {
                Ok(health) => {
                    println!(
                        "  Connected, sending as {:?}.",
                        health.source.unwrap_or_default()
                    );
                    return LoomConfig { url, token };
                }
                // The address is right, so only the token is asked again.
                Err(error @ loom_client::Error::WrongToken) => println!("  Error: {error}."),
                Err(error) => {
                    println!("  Error: {error}.");
                    break;
                }
            }
        }
    }
}

/// Asks for the server until it answers, then logs in to it. Returns it
/// logged in, with the account and the token.
fn ask_server() -> (Server, Account, String) {
    loop {
        let answer = ask("Server (such as mastodon.social): ");
        let url = match server::parse_url(&answer) {
            Ok(url) => url,
            Err(error) => {
                println!("  Error: {error}.");
                continue;
            }
        };
        let server = Server::new(&url);
        match server.register() {
            Ok(app) => return ask_code(server, &app),
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// Asks the user to authorize the spinner in the browser and for the code
/// the server shows, until one works. Returns the server logged in, with the
/// account and the token.
fn ask_code(server: Server, app: &server::App) -> (Server, Account, String) {
    println!("Open this address, authorize Loom, and paste the code it shows:");
    println!("  {}", server.authorize_url(app));
    loop {
        let code = server::parse_code(&ask("Code: "));
        let login = server.token(app, &code).and_then(|token| {
            let account = Server::new(server.url()).with_token(&token).account()?;
            Ok((token, account))
        });
        match login {
            Ok((token, account)) => {
                println!("  Logged in as @{}.", account.username);
                return (server.with_token(&token), account, token);
            }
            // A code works only once, so a new one is needed anyway.
            Err(error) => {
                println!("  Error: {error}.");
                println!("  Open the address again for a new code.");
            }
        }
    }
}

/// Asks where to start: the whole account, a post, or only new posts.
fn ask_start(server: &Server, account: &Account) -> State {
    loop {
        let answer = ask_default(
            "Start from: (1) the whole account, (2) a post, (3) only new posts",
            "1",
        );
        let start = match answer.as_str() {
            "1" => Start::All,
            "2" => Start::Post(ask("The post's address: ")),
            "3" => Start::Now,
            _ => {
                println!("  Error: answer 1, 2 or 3.");
                continue;
            }
        };
        match start_state(&start, server, account) {
            Ok(state) => return state,
            Err(error) => println!("  Error: {error}."),
        }
    }
}

/// The state that makes the import start from `start`. A post to start from
/// has to exist and be the account's. It's included: the posts after it are
/// new, and it's left to be sent on its own.
fn start_state(start: &Start, server: &Server, account: &Account) -> Result<State, String> {
    match start {
        Start::All => Ok(State::default()),
        Start::Now => {
            let last = server
                .newest_post(account)
                .map_err(|error| error.to_string())?;
            Ok(State {
                last,
                ..State::default()
            })
        }
        Start::Post(address) => {
            let id = server::post_id(server.url(), address)?;
            let post = server.post(&id).map_err(|error| error.to_string())?;
            if post.account.id != account.id {
                return Err(format!("that post is @{}'s", post.account.username));
            }
            Ok(State {
                last: Some(post.id.clone()),
                pending: vec![post.id],
                ..State::default()
            })
        }
    }
}

/// "mastodon" as "Mastodon".
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Asks a question, offering `default` (Enter accepts it).
fn ask_default(question: &str, default: &str) -> String {
    match read_answer(&format!("{question} [{default}]: ")) {
        answer if answer.is_empty() => default.to_owned(),
        answer => answer,
    }
}

/// Asks a question until the answer isn't blank.
fn ask(question: &str) -> String {
    loop {
        let answer = read_answer(question);
        if !answer.is_empty() {
            return answer;
        }
    }
}

/// Asks a question once, and returns the answer without the spaces around
/// it. Exits if the terminal can't be read or is closed.
fn read_answer(question: &str) -> String {
    print!("{question}");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    match io::stdin().read_line(&mut answer) {
        Ok(0) => {
            eprintln!("\nNo answer; stopping.");
            process::exit(1);
        }
        Ok(_) => answer.trim().to_owned(),
        Err(error) => {
            eprintln!("\nFailed to read the answer: {error}");
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_starts() {
        assert_eq!("all".parse(), Ok(Start::All));
        assert_eq!("now".parse(), Ok(Start::Now));
        let address = "https://a.example/@me/1";
        assert_eq!(address.parse(), Ok(Start::Post(address.to_owned())));
        assert!("1".parse::<Start>().is_err());
    }

    #[test]
    fn capitalizes_names() {
        assert_eq!(capitalized("mastodon"), "Mastodon");
        assert_eq!(capitalized("my-pixelfed"), "My-pixelfed");
    }
}
