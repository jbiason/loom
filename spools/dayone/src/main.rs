//! A spool for Day One: imports one journal of a Day One JSON export into
//! Loom, through Loom's API, once.
//!
//! The export, unzipped, has one JSON file per journal and the journals'
//! files next to them, in `photos/`, `videos/`, `audios/` and `pdfs/`, each
//! named by its MD5 and type. The spool asks for the password, and for the thread to
//! import into if it isn't given, uploads each entry's files, then sends the
//! entry, known by its Day One UUID: running it again replaces the entries
//! instead of adding them twice.
//!
//! Weather, music, activity, starred and pinned are left out. Tags that the
//! text doesn't already have as `#tag` are added as a last line.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process,
};

use clap::{Parser, builder::NonEmptyStringValueParser};
use loom_client::{Location, Login, Loom};
use serde::Deserialize;
use tracing_subscriber::EnvFilter;

/// The `source` the entries are sent with.
const SOURCE: &str = "dayone";

/// Imports a Day One journal (one JSON file of an unzipped export) into
/// Loom.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Loom's API address; `http://` is added if it has no scheme.
    #[arg(long, env = "LOOM_API_ADDR", default_value = "http://127.0.0.1:8081")]
    api: String,

    /// The Loom account's username.
    #[arg(long)]
    user: String,

    /// The thread to import into, created if it doesn't exist. If it isn't
    /// given, the spool asks for it.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    thread: Option<String>,

    /// The journal's JSON file, with the export's `photos/`, `videos/`,
    /// `audios/` and `pdfs/` next to it.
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
    audios: Vec<Recording>,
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

/// An audio recording of an entry. It has a `format` instead of a type, but
/// that's how the sound is encoded ("aac"), not the file's extension ("m4a").
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recording {
    md5: String,
    #[serde(default)]
    order_in_entry: i64,
}

/// A file of an entry, in the export.
#[derive(Debug, PartialEq)]
struct EntryFile {
    path: PathBuf,

    /// The name to give it in Loom.
    name: String,
}

/// Imports a journal exported from Day One.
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
            tracing::error!(%error, path = %cli.journal.display(), "Failed to read the journal");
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
    let thread = match cli.thread {
        Some(thread) => thread,
        None => match ask(&format!("Thread [{default_thread}]: ")).trim() {
            "" => default_thread,
            thread => thread.to_owned(),
        },
    };

    let login = Login::Account {
        user: cli.user,
        password,
    };
    let loom = Loom::new(&cli.api, login);
    if let Err(error) = loom.health() {
        tracing::error!(%error, "Failed to log in to Loom");
        process::exit(1);
    }

    tracing::info!(total = journal.entries.len(), thread, "Importing");
    let (mut created, mut replaced) = (0, 0);
    let mut failed = Vec::new();
    for entry in &journal.entries {
        match import(&loom, &folder, &thread, entry) {
            Ok(true) => {
                tracing::info!(uuid = entry.uuid, "Sent an entry");
                created += 1;
            }
            Ok(false) => {
                tracing::info!(
                    uuid = entry.uuid,
                    "Sent an entry again, replacing the one in Loom"
                );
                replaced += 1;
            }
            Err(error) => {
                tracing::warn!(uuid = entry.uuid, %error, "Failed to import an entry");
                failed.push((entry.uuid.clone(), error));
            }
        }
    }
    tracing::info!(created, replaced, failed = failed.len(), "Done");
    for (uuid, error) in &failed {
        println!("failed: {uuid}: {error}");
    }
    if !failed.is_empty() {
        process::exit(2);
    }
}

/// Uploads an entry's files and sends it. A missing or refused file is
/// logged and left out; the entry still goes in.
fn import(
    loom: &Loom,
    folder: &Path,
    thread: &str,
    entry: &Entry,
) -> Result<bool, loom_client::Error> {
    let mut attachments = Vec::new();
    for EntryFile { path, name } in files(folder, entry) {
        let content = match std::fs::read(&path) {
            Ok(content) => content,
            Err(error) => {
                tracing::warn!(uuid = entry.uuid, path = %path.display(), %error, "Missing file; left out");
                continue;
            }
        };
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        match loom.upload(&name, loom_client::content_type(&extension), content) {
            Ok(uploaded) => attachments.push(uploaded.id),
            Err(error) => {
                tracing::warn!(uuid = entry.uuid, path = %path.display(), %error, "Failed to upload a file; left out");
            }
        }
    }

    let body = loom_client::Entry {
        occurred_at: &entry.creation_date,
        thread,
        content: &content(&entry.text, &entry.tags),
        attachments: &attachments,
        location: entry.location.as_ref().map(|location| Location {
            lat: location.latitude,
            lon: location.longitude,
        }),
        source_url: None,
    };
    loom.put(SOURCE, &entry.uuid, &body)
}

/// An entry's files in the export at `folder`, in their order in the entry.
fn files(folder: &Path, entry: &Entry) -> Vec<EntryFile> {
    let media = [
        ("photos", &entry.photos),
        ("videos", &entry.videos),
        ("pdfs", &entry.pdf_attachments),
    ];
    let media = media.into_iter().flat_map(|(directory, media)| {
        media.iter().map(move |media| {
            let stored = format!("{}.{}", media.md5, media.kind);
            let file = EntryFile {
                path: folder.join(directory).join(&stored),
                name: file_name_for(media, &stored),
            };
            (media.order_in_entry, file)
        })
    });
    let recordings = entry.audios.iter().map(|recording| {
        let path = recording_path(&folder.join("audios"), &recording.md5);
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        let file = EntryFile {
            name: format!("Recording.{extension}"),
            path,
        };
        (recording.order_in_entry, file)
    });
    let mut files: Vec<_> = media.chain(recordings).collect();
    files.sort_by_key(|(order, _)| *order);
    files.into_iter().map(|(_, file)| file).collect()
}

/// The recording with this MD5 in `directory`, whatever its extension, since
/// the journal doesn't tell it. If there's none, it's the usual path.
fn recording_path(directory: &Path, md5: &str) -> PathBuf {
    let found = std::fs::read_dir(directory).ok().and_then(|files| {
        files
            .filter_map(|file| Some(file.ok()?.path()))
            .find(|path| path.file_stem().is_some_and(|stem| stem == md5))
    });
    found.unwrap_or_else(|| directory.join(format!("{md5}.m4a")))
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
    if has_extension || loom_client::content_type(&media.kind) == "application/octet-stream" {
        name.to_owned()
    } else {
        format!("{name}.{}", media.kind.to_ascii_lowercase())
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
    use std::{env, fs};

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
    fn finds_files_in_order() {
        let folder = env::temp_dir().join(format!("spool-dayone-{}", process::id()));
        fs::create_dir_all(folder.join("audios")).unwrap();
        fs::write(folder.join("audios/abc.mp3"), "").unwrap();
        let entry: Entry = serde_json::from_str(
            r#"{
                "uuid": "1",
                "creationDate": "2026-12-27T12:00:00Z",
                "photos": [{"md5": "fed", "type": "jpeg", "orderInEntry": 2}],
                "audios": [
                    {"md5": "missing", "format": "aac", "orderInEntry": 3},
                    {"md5": "abc", "format": "aac", "orderInEntry": 1}
                ]
            }"#,
        )
        .unwrap();
        let files = files(&folder, &entry);
        fs::remove_dir_all(&folder).unwrap();

        let expected = [
            ("audios/abc.mp3", "Recording.mp3"),
            ("photos/fed.jpeg", "fed.jpeg"),
            ("audios/missing.m4a", "Recording.m4a"),
        ]
        .map(|(path, name)| EntryFile {
            path: folder.join(path),
            name: name.to_owned(),
        });
        assert_eq!(files, expected);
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
}
