//! A spool for Day One: imports one journal of a Day One JSON export into
//! Loom, through Loom's API, once.
//!
//! The export, unzipped, has one JSON file per journal and the journals'
//! files next to them, in `photos/`, `videos/` and `pdfs/`, each named by
//! its MD5 and type. The spool asks for the password and the thread to
//! import into, uploads each entry's files, then sends the entry, known by
//! its Day One UUID: running it again replaces the entries instead of
//! adding them twice.
//!
//! Weather, music, activity, starred and pinned are left out. Tags that the
//! text doesn't already have as `#tag` are added as a last line.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process,
};

use clap::Parser;
use reqwest::{
    StatusCode,
    blocking::{Client, Response},
};
use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

/// The `source` the entries are sent with.
const SOURCE: &str = "dayone";

/// Imports a Day One journal (one JSON file of an unzipped export) into
/// Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Loom's API address; `http://` is added if it has no scheme.
    #[arg(long, env = "LOOM_API_URL", default_value = "http://127.0.0.1:8081")]
    api: String,

    /// The Loom account's username.
    #[arg(long)]
    user: String,

    /// The journal's JSON file, with the export's `photos/`, `videos/` and
    /// `pdfs/` next to it.
    journal: PathBuf,
}

/// A Day One journal file: only what the spool uses.
#[derive(Deserialize)]
struct Journal {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    uuid: String,
    /// In UTC, RFC 3339.
    creation_date: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tags: Vec<String>,
    location: Option<DayOneLocation>,
    #[serde(default)]
    photos: Vec<Media>,
    #[serde(default)]
    videos: Vec<Media>,
    #[serde(default)]
    pdf_attachments: Vec<Media>,
}

#[derive(Deserialize)]
struct DayOneLocation {
    latitude: f64,
    longitude: f64,
}

/// A photo, video or PDF of an entry.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Media {
    md5: String,
    /// The file's extension, such as "jpeg", "mov" or "pdf".
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    order_in_entry: i64,
    /// The original name, when Day One kept it.
    filename: Option<String>,
    pdf_name: Option<String>,
}

/// What Loom's API takes for an entry.
#[derive(Serialize)]
struct EntryBody<'a> {
    occurred_at: &'a str,
    thread: &'a str,
    content: String,
    attachments: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<LocationBody>,
}

#[derive(Serialize)]
struct LocationBody {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct Uploaded {
    id: i32,
}

#[derive(Deserialize)]
struct ApiError {
    error: String,
}

/// Loom's API, logged in.
struct Loom {
    client: Client,
    api: String,
    user: String,
    password: String,
}

impl Loom {
    /// Checks the address and the login.
    fn health(&self) -> Result<(), String> {
        let response = self
            .client
            .get(format!("{}/v1/health", self.api))
            .basic_auth(&self.user, Some(&self.password))
            .send()
            .map_err(|error| format!("can't reach Loom at {}: {error}", self.api))?;
        match response.status() {
            StatusCode::OK => Ok(()),
            StatusCode::UNAUTHORIZED => Err("wrong username or password".to_owned()),
            _ => Err(error_text(response)),
        }
    }

    /// Uploads a file and returns its attachment id.
    fn upload(&self, name: &str, content_type: &str, content: Vec<u8>) -> Result<i32, String> {
        let response = self
            .client
            .post(format!("{}/v1/attachments?name={}", self.api, encode(name)))
            .basic_auth(&self.user, Some(&self.password))
            .header("content-type", content_type)
            .body(content)
            .send()
            .map_err(|error| error.to_string())?;
        if response.status() != StatusCode::CREATED {
            return Err(error_text(response));
        }
        response
            .json::<Uploaded>()
            .map(|uploaded| uploaded.id)
            .map_err(|error| error.to_string())
    }

    /// Sends an entry; returns whether it's new (or else replaced one).
    fn put(&self, uuid: &str, body: &EntryBody<'_>) -> Result<bool, String> {
        let response = self
            .client
            .put(format!("{}/v1/entries/{SOURCE}/{}", self.api, encode(uuid)))
            .basic_auth(&self.user, Some(&self.password))
            .json(body)
            .send()
            .map_err(|error| error.to_string())?;
        match response.status() {
            StatusCode::CREATED => Ok(true),
            StatusCode::OK => Ok(false),
            _ => Err(error_text(response)),
        }
    }
}

/// The API's address as a base URL: with `http://` if it has no scheme
/// (`127.0.0.1:8081`), and without a slash at the end.
fn api_url(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    if address.contains("://") {
        address.to_owned()
    } else {
        format!("http://{address}")
    }
}

/// An error answer's message, or its status if it has none.
fn error_text(response: Response) -> String {
    let status = response.status();
    match response.json::<ApiError>() {
        Ok(error) => format!("{status}: {}", error.error),
        Err(_) => status.to_string(),
    }
}

/// Percent-encodes a path segment or a query value (Day One's UUIDs need
/// nothing, but file names often do).
fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();
    let cli = Cli::parse();

    let journal: Journal = match std::fs::read(&cli.journal)
        .map_err(|error| error.to_string())
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
    {
        Ok(journal) => journal,
        Err(error) => {
            error!(%error, path = %cli.journal.display(), "Failed to read the journal");
            process::exit(1);
        }
    };
    let folder = cli.journal.parent().unwrap_or(Path::new(".")).to_path_buf();
    let default_thread = cli
        .journal
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Journal".to_owned());

    let password = ask("Password: ");
    let thread = match ask(&format!("Thread [{default_thread}]: ")).trim() {
        "" => default_thread,
        thread => thread.to_owned(),
    };

    let loom = Loom {
        client: Client::new(),
        api: api_url(&cli.api),
        user: cli.user,
        password,
    };
    if let Err(error) = loom.health() {
        error!(%error, "Failed to log in to Loom");
        process::exit(1);
    }

    let total = journal.entries.len();
    info!(total, thread, "Importing");
    let (mut created, mut replaced) = (0, 0);
    let mut failed = Vec::new();
    for (index, entry) in journal.entries.iter().enumerate() {
        eprint!("\r{}/{total}", index + 1);
        match import(&loom, &folder, &thread, entry) {
            Ok(true) => created += 1,
            Ok(false) => replaced += 1,
            Err(error) => {
                eprintln!();
                warn!(uuid = entry.uuid, %error, "Failed to import an entry");
                failed.push((entry.uuid.clone(), error));
            }
        }
    }
    eprintln!();
    info!(created, replaced, failed = failed.len(), "Done");
    for (uuid, error) in &failed {
        println!("failed: {uuid}: {error}");
    }
    if !failed.is_empty() {
        process::exit(2);
    }
}

/// Uploads an entry's files and sends it. A missing or refused file is
/// logged and left out; the entry still goes in.
fn import(loom: &Loom, folder: &Path, thread: &str, entry: &Entry) -> Result<bool, String> {
    let mut media: Vec<(&str, &Media)> = entry
        .photos
        .iter()
        .map(|media| ("photos", media))
        .chain(entry.videos.iter().map(|media| ("videos", media)))
        .chain(entry.pdf_attachments.iter().map(|media| ("pdfs", media)))
        .collect();
    media.sort_by_key(|(_, media)| media.order_in_entry);

    let mut attachments = Vec::new();
    for (directory, media) in media {
        let file_name = format!("{}.{}", media.md5, media.kind);
        let path = folder.join(directory).join(&file_name);
        let content = match std::fs::read(&path) {
            Ok(content) => content,
            Err(error) => {
                warn!(uuid = entry.uuid, path = %path.display(), %error, "Missing file; left out");
                continue;
            }
        };
        let name = file_name_for(media, &file_name);
        match loom.upload(&name, content_type(&media.kind), content) {
            Ok(id) => attachments.push(id),
            Err(error) => {
                warn!(uuid = entry.uuid, path = %path.display(), %error, "Failed to upload a file; left out");
            }
        }
    }

    let body = EntryBody {
        occurred_at: &entry.creation_date,
        thread,
        content: content(&entry.text, &entry.tags),
        attachments,
        location: entry.location.as_ref().map(|location| LocationBody {
            lat: location.latitude,
            lon: location.longitude,
        }),
    };
    loom.put(&entry.uuid, &body)
}

/// The name to give a Day One file: the original name, when Day One kept
/// it, or else the stored one (`md5.type`). An original name without an
/// extension (as Day One keeps PDFs' names) gets one from the file's type,
/// if it's a type the spool knows.
fn file_name_for(media: &Media, stored: &str) -> String {
    let Some(name) = media.pdf_name.as_deref().or(media.filename.as_deref()) else {
        return stored.to_owned();
    };
    let has_extension = Path::new(name).extension().is_some();
    if has_extension || content_type(&media.kind) == "application/octet-stream" {
        name.to_owned()
    } else {
        format!("{name}.{}", media.kind.to_ascii_lowercase())
    }
}

/// The content type of a Day One file, by its type.
fn content_type(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "webp" => "image/webp",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// The entry's Markdown for Loom: Day One's text without its references to
/// the entry's files (`![](dayone-moment://...)`, which become beads), and
/// the tags the text doesn't have yet as a last line (`#a, #Movie night`).
fn content(text: &str, tags: &[String]) -> String {
    let mut content = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("![](dayone-moment:") {
        content.push_str(&rest[..start]);
        rest = match rest[start..].find(')') {
            Some(end) => &rest[start + end + 1..],
            None => "",
        };
    }
    content.push_str(rest);

    // The references often stood on lines of their own.
    let mut lines: Vec<&str> = Vec::new();
    for line in content.lines() {
        let line = line.trim_end();
        if line.is_empty() && lines.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    let mut content = lines.join("\n");

    let missing: Vec<String> = tags
        .iter()
        .filter(|tag| !has_tag(&content, tag))
        .map(|tag| format!("#{tag}"))
        .collect();
    if !missing.is_empty() {
        if !content.is_empty() {
            content.push_str("\n\n");
        }
        content.push_str(&missing.join(", "));
    }
    content
}

/// Whether `text` has `#tag` (ignoring case), not followed by more of a
/// word.
fn has_tag(text: &str, tag: &str) -> bool {
    let text = text.to_lowercase();
    let needle = format!("#{}", tag.to_lowercase());
    text.match_indices(&needle).any(|(start, _)| {
        !text[start + needle.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// Asks a question in the terminal, and returns the answer without the
/// line ending. Exits if the terminal can't be read or is closed.
fn ask(question: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_file_references() {
        assert_eq!(
            content(
                "Beach day\n\n![](dayone-moment://ABC)\n\n![](dayone-moment:/video/DEF)\n\nLater",
                &[]
            ),
            "Beach day\n\nLater"
        );
        assert_eq!(content("![](dayone-moment://ABC)\n", &[]), "");
        assert_eq!(content("Escaped \\(sic\\)\\.", &[]), "Escaped \\(sic\\)\\.");
    }

    #[test]
    fn adds_missing_tags() {
        let tags = [
            "Travels".to_owned(),
            "Movie night".to_owned(),
            "car".to_owned(),
        ];
        assert_eq!(
            content("On the road with the #CAR", &tags),
            "On the road with the #CAR\n\n#Travels, #Movie night"
        );
        // "#cars" isn't "#car".
        assert_eq!(content("#cars", &tags[2..]), "#cars\n\n#car");
        assert_eq!(content("", &tags[..1]), "#Travels");
    }

    #[test]
    fn names_files() {
        let media = |kind: &str, filename: Option<&str>, pdf_name: Option<&str>| Media {
            md5: "abc".to_owned(),
            kind: kind.to_owned(),
            order_in_entry: 0,
            filename: filename.map(str::to_owned),
            pdf_name: pdf_name.map(str::to_owned),
        };
        assert_eq!(
            file_name_for(&media("pdf", None, Some("Laudo-2025")), "abc.pdf"),
            "Laudo-2025.pdf"
        );
        assert_eq!(
            file_name_for(&media("jpeg", Some("IMG_1.JPG"), None), "abc.jpeg"),
            "IMG_1.JPG"
        );
        assert_eq!(
            file_name_for(&media("jpeg", None, None), "abc.jpeg"),
            "abc.jpeg"
        );
        // An unknown type adds nothing.
        assert_eq!(
            file_name_for(&media("xyz", Some("notes"), None), "abc.xyz"),
            "notes"
        );
    }

    #[test]
    fn api_urls() {
        assert_eq!(api_url("127.0.0.1:8089"), "http://127.0.0.1:8089");
        assert_eq!(api_url("localhost:8081/"), "http://localhost:8081");
        assert_eq!(api_url("http://127.0.0.1:8081/"), "http://127.0.0.1:8081");
        assert_eq!(api_url("https://loom.example"), "https://loom.example");
    }

    #[test]
    fn encodes_ids() {
        assert_eq!(encode("0A1B-c2"), "0A1B-c2");
        assert_eq!(encode("<a@b>"), "%3Ca%40b%3E");
    }
}
