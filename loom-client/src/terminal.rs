//! Asking questions in the terminal, for a spinner's first run and for
//! spools.

use std::{
    io::{self, Write},
    process,
};

use crate::{Error, Health, Login, Loom, spinner::config::LoomConfig};

/// Asks for Loom's API address, offering `default`, and the token, until
/// they work. Returns them with what Loom answered.
pub fn ask_loom(default: &str) -> (LoomConfig, Health) {
    loop {
        let url = ask_default("Loom's API", default);
        loop {
            let token = ask("Loom token (from Settings > Spinners): ");
            match Loom::new(&url, Login::Token(token.clone())).health() {
                Ok(health) => {
                    println!(
                        "  Connected, sending as {:?}.",
                        health.source.as_deref().unwrap_or_default()
                    );
                    return (LoomConfig { url, token }, health);
                }
                // The address is right, so only the token is asked again.
                Err(error @ Error::WrongToken) => println!("  Error: {error}."),
                Err(error) => {
                    println!("  Error: {error}.");
                    break;
                }
            }
        }
    }
}

/// Asks a question, offering `default` (Enter accepts it).
pub fn ask_default(question: &str, default: &str) -> String {
    match read_answer(&format!("{question} [{default}]: ")) {
        answer if answer.is_empty() => default.to_owned(),
        answer => answer,
    }
}

/// Asks a question until the answer isn't blank.
pub fn ask(question: &str) -> String {
    loop {
        let answer = read_answer(question);
        if !answer.is_empty() {
            return answer;
        }
    }
}

/// Asks for a password once. Spaces around it are part of it.
pub fn ask_password(question: &str) -> String {
    read_line(question)
}

/// Asks a question once, and returns the answer without the spaces around
/// it.
fn read_answer(question: &str) -> String {
    read_line(question).trim().to_owned()
}

/// Asks a question once, and returns the answer without the line ending. Exits
/// if the terminal can't be read or is closed.
fn read_line(question: &str) -> String {
    print!("{question}");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    match io::stdin().read_line(&mut answer) {
        Ok(0) => {
            eprintln!("\nNo answer; stopping.");
            process::exit(1);
        }
        Ok(_) => answer.trim_end_matches(['\r', '\n']).to_owned(),
        Err(error) => {
            eprintln!("\nFailed to read the answer: {error}");
            process::exit(1);
        }
    }
}
