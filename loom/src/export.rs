//! Saving everything Loom has to a ZIP file (see `archive`), for
//! `loom export`.
//!
//! Loom may be running meanwhile, and its spinners too. That's why their
//! states are read before the database: a spinner saves its state after
//! sending an entry, so everything a state counts as sent is in the entries
//! read later. The other way around, an entry sent in between would be
//! missing, and never sent again.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
};

use chrono::SecondsFormat;
use sea_orm::{
    AccessMode, DatabaseConnection, DbBackend, IsolationLevel, TransactionTrait,
    prelude::DateTimeUtc,
};
use zip::{CompressionMethod, ZipWriter, result::ZipError, write::SimpleFileOptions};

use crate::{
    archive::{
        self, Attachment, Entry, Journal, Places, Settings, Spinner, SpinnerFiles, Thread, VERSION,
    },
    db,
    storage::Storage,
};

/// From this size on, a file in the ZIP needs its larger format (ZIP64).
const LARGE: u64 = u32::MAX as u64;

/// Errors from exporting.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {path}: {error}")]
    Read {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
    #[error("failed to write the file: {0}")]
    Write(#[from] io::Error),
    #[error("failed to write the ZIP archive: {0}")]
    Zip(#[from] ZipError),
    #[error("failed to convert the journal to JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl Settings {
    /// Reads the files in `places`.
    pub fn read(places: &Places) -> Result<Self, Error> {
        let mut settings = Self {
            loom: read(&places.loom)?,
            spinners: Vec::new(),
        };
        for path in list(&places.spinners)? {
            // Anything else there isn't a configuration, such as what a
            // crash left half written.
            if path.extension().is_none_or(|extension| extension != "toml") {
                continue;
            }
            // The spinners only take ASCII names.
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            settings.spinners.push(SpinnerFiles {
                name: name.to_owned(),
                config: read(&path)?,
                state: read_if_any(&places.spinner_state(name))?,
            });
        }
        Ok(settings)
    }
}

impl Journal {
    /// Loads everything from the database, as it is at a single moment.
    /// Uploads whose entry isn't saved yet are left out.
    pub async fn load(db: &DatabaseConnection) -> Result<Self, db::Error> {
        // In SQLite a transaction always sees a single moment. PostgreSQL
        // has to be asked for that, or each query sees what is there when it
        // runs.
        let (isolation, access) = match db.get_database_backend() {
            DbBackend::Sqlite => (None, None),
            _ => (
                Some(IsolationLevel::RepeatableRead),
                Some(AccessMode::ReadOnly),
            ),
        };
        let txn = db
            .begin_with_config(isolation, access)
            .await
            .map_err(db::Error::LoadEntries)?;
        let threads = db::thread::list(&txn).await?;
        let entries = db::entry::all(&txn).await?;
        let spinners = db::spinner::list(&txn).await?;
        txn.commit().await.map_err(db::Error::LoadEntries)?;

        Ok(Self {
            version: VERSION,
            threads: threads.into_iter().map(Thread::from).collect(),
            entries: entries.into_iter().map(Entry::from).collect(),
            spinners: spinners.into_iter().map(Spinner::from).collect(),
        })
    }
}

impl From<db::thread::Model> for Thread {
    fn from(thread: db::thread::Model) -> Self {
        Self {
            id: thread.id,
            name: thread.name,
            color: thread.color,
        }
    }
}

impl From<db::entry::Saved> for Entry {
    fn from((entry, thread, attachments): db::entry::Saved) -> Self {
        Self {
            id: entry.id,
            date: date(entry.date),
            thread: thread.name,
            content: entry.content,
            latitude: entry.latitude,
            longitude: entry.longitude,
            source: entry.source,
            external_id: entry.external_id,
            source_url: entry.source_url,
            attachments: attachments.into_iter().map(Attachment::from).collect(),
        }
    }
}

impl From<db::attachment::WithFile> for Attachment {
    fn from((attachment, file): db::attachment::WithFile) -> Self {
        Self {
            id: attachment.id,
            name: attachment.name,
            content_type: file.content_type,
            sha256: file.sha256,
            created_at: date(attachment.created_at),
        }
    }
}

impl From<db::spinner::Model> for Spinner {
    fn from(spinner: db::spinner::Model) -> Self {
        Self {
            id: spinner.id,
            name: spinner.name,
            source: spinner.source,
            token_hash: spinner.token_hash,
            last_seen: spinner.last_seen.map(date),
        }
    }
}

/// `path` with `.zip` added to its name, unless it already ends with it (in
/// any case). Any other extension is kept, since it may be just a part of the
/// name, as in `loom-2026.12`.
///
/// An existing directory stays as it is, to be refused: whoever gives one
/// expects the file inside it, not beside it.
pub fn with_zip_extension(path: &Path) -> PathBuf {
    match path.extension() {
        Some(extension) if extension.eq_ignore_ascii_case("zip") => path.to_owned(),
        _ if path.is_dir() => path.to_owned(),
        _ => path.with_added_extension("zip"),
    }
}

/// Writes the ZIP file `path`, readable only by the user, and returns the
/// attached files that aren't on disk, which are left out of it.
///
/// It's written under another name and then renamed, so that `path` is never
/// half an export; if it fails, nothing is left behind.
pub fn write(
    path: &Path,
    settings: &Settings,
    journal: &Journal,
    storage: &Storage,
) -> Result<Vec<PathBuf>, Error> {
    let mut temporary = OsString::from(path);
    temporary.push(format!(".{}.part", process::id()));
    let temporary = PathBuf::from(temporary);

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let written = write_zip(file, settings, journal, storage).and_then(|missing| {
        fs::rename(&temporary, path)?;
        Ok(missing)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Writes everything to `file`, and waits until it's on the disk.
fn write_zip(
    file: File,
    settings: &Settings,
    journal: &Journal,
    storage: &Storage,
) -> Result<Vec<PathBuf>, Error> {
    // Whoever unzips it gets files only they can read, too.
    let options = SimpleFileOptions::default().unix_permissions(0o600);
    let text = options.compression_method(CompressionMethod::Deflated);
    // Most attached files are photos and videos, compressed already.
    let stored = options.compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(BufWriter::new(file));

    zip.start_file(archive::JOURNAL, text)?;
    // Buffered, since the JSON is written in very small pieces.
    let mut json = BufWriter::new(&mut zip);
    serde_json::to_writer_pretty(&mut json, journal)?;
    json.flush()?;
    drop(json);

    zip.start_file(archive::CONFIG, text)?;
    zip.write_all(&settings.loom)?;
    for spinner in &settings.spinners {
        zip.start_file(archive::spinner_config(&spinner.name), text)?;
        zip.write_all(&spinner.config)?;
        if let Some(state) = &spinner.state {
            zip.start_file(archive::spinner_state(&spinner.name), text)?;
            zip.write_all(state)?;
        }
    }

    let mut missing = Vec::new();
    for sha256 in journal.files() {
        let path = storage.path(sha256);
        let failed = |error| Error::Read {
            path: path.clone(),
            error,
        };
        let mut attached = match File::open(&path) {
            Ok(attached) => attached,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(path);
                continue;
            }
            Err(error) => return Err(failed(error)),
        };
        let size = attached.metadata().map_err(failed)?.len();
        zip.start_file(
            archive::attachment(sha256),
            stored.large_file(size >= LARGE),
        )?;
        io::copy(&mut attached, &mut zip)?;
    }

    let file = zip.finish()?.into_inner().map_err(io::Error::from)?;
    file.sync_all()?;
    Ok(missing)
}

/// A date as text, with fractions of a second only if it has them.
fn date(date: DateTimeUtc) -> String {
    date.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Reads a file. If it can't, the error tells which one it is.
fn read(path: &Path) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|error| Error::Read {
        path: path.to_owned(),
        error,
    })
}

/// Like `read`, or `None` if there's no such file.
fn read_if_any(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match read(path) {
        Ok(content) => Ok(Some(content)),
        Err(Error::Read { error, .. }) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// What's in a directory, by name; nothing if it doesn't exist.
fn list(directory: &Path) -> Result<Vec<PathBuf>, Error> {
    let failed = |error| Error::Read {
        path: directory.to_owned(),
        error,
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)?;
    paths.sort_unstable();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use std::{env, io::Read, os::unix::fs::PermissionsExt};

    use serde_json::{Value, json};
    use zip::ZipArchive;

    use super::*;

    /// The files in the ZIP file `path`, in order.
    fn unzip(path: &Path) -> Vec<(String, Vec<u8>)> {
        let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
        (0..archive.len())
            .map(|index| {
                let mut file = archive.by_index(index).unwrap();
                let mut content = Vec::new();
                file.read_to_end(&mut content).unwrap();
                (file.name().unwrap().into_owned(), content)
            })
            .collect()
    }

    #[test]
    fn the_name_ends_with_zip() {
        for (name, expected) in [
            ("loom", "loom.zip"),
            ("loom.zip", "loom.zip"),
            ("loom.ZIP", "loom.ZIP"),
            ("loom-2026.12", "loom-2026.12.zip"),
            ("backups.d/loom", "backups.d/loom.zip"),
        ] {
            assert_eq!(with_zip_extension(Path::new(name)), Path::new(expected));
        }
    }

    #[test]
    fn a_directory_keeps_its_name() {
        let directory = env::temp_dir();
        assert_eq!(with_zip_extension(&directory), directory);
    }

    #[tokio::test]
    async fn exports_everything() {
        let root = env::temp_dir().join(format!("loom-export-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let spinners = root.join("spinners");
        let states = root.join("states");
        fs::create_dir_all(&spinners).unwrap();
        fs::create_dir_all(states.join("toots")).unwrap();
        fs::write(root.join("loom.toml"), "[account]").unwrap();
        fs::write(spinners.join("toots.toml"), "thread = 'Toots'").unwrap();
        fs::write(spinners.join("music.toml"), "thread = 'Music'").unwrap();
        fs::write(spinners.join("music.toml.tmp"), "thr").unwrap();
        fs::write(states.join("toots/state.toml"), "pending = []").unwrap();

        let url = format!("sqlite://{}?mode=rwc", root.join("loom.db").display());
        let db = db::connect(&url).await.unwrap();
        let storage = Storage::new(root.join("attachments"), root.join("thumbnails"));
        let mut attachments = Vec::new();
        // The last one, the same as the first with another name.
        for (name, content) in [("a.txt", "a"), ("gone.txt", "gone"), ("b.txt", "a")] {
            let sha256 = storage.store(content.as_bytes()).await.unwrap();
            let size = i64::try_from(content.len()).unwrap();
            let (attachment, _) = db::attachment::add(&db, &sha256, "text/plain", size, name)
                .await
                .unwrap();
            attachments.push(attachment);
        }
        let gone = storage.path(&attachments[1].sha256);
        fs::remove_file(&gone).unwrap();
        let thread = db::thread::add(&db, "Toots", "#e53935").await.unwrap();
        let (spinner, _) = db::spinner::add(&db, "Toots").await.unwrap();
        let day = |text: &str| text.parse::<DateTimeUtc>().unwrap();
        db::entry::put(
            &db,
            &db::entry::Origin {
                source: "toots",
                external_id: "42",
                url: Some("https://example.com/42"),
            },
            "Olá!",
            thread.id,
            day("2026-12-26T10:00:00Z"),
            Some(db::entry::Location::new(-30.5, 51.25).unwrap()),
            &attachments
                .iter()
                .map(|attachment| attachment.id)
                .collect::<Vec<_>>(),
        )
        .await
        .unwrap();
        // Saved later, though dated earlier.
        let earlier = Some(day("2020-01-01T00:00:00.5Z"));
        db::entry::add(&db, "Old", 1, earlier, None, &[])
            .await
            .unwrap();

        let settings = Settings::read(&Places {
            loom: root.join("loom.toml"),
            spinners,
            states,
        })
        .unwrap();
        let journal = Journal::load(&db).await.unwrap();
        let path = root.join("loom.zip");
        let missing = write(&path, &settings, &journal, &storage).unwrap();

        assert_eq!(missing, [gone]);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let files = unzip(&path);
        let a = &attachments[0].sha256;
        let stored = format!("attachments/{}/{}/{a}", &a[..2], &a[2..4]);
        let expected: [(&str, &[u8]); 5] = [
            ("loom.toml", b"[account]"),
            ("spinners/music/config.toml", b"thread = 'Music'"),
            ("spinners/toots/config.toml", b"thread = 'Toots'"),
            ("spinners/toots/state.toml", b"pending = []"),
            (&stored, b"a"),
        ];
        assert_eq!(files[0].0, "loom.json");
        assert_eq!(files.len(), expected.len() + 1);
        for ((name, content), expected) in files[1..].iter().zip(expected) {
            assert_eq!((name.as_str(), content.as_slice()), expected);
        }

        let json: Value = serde_json::from_slice(&files[0].1).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["threads"][0]["name"], "Journal");
        assert_eq!(json["threads"][1]["color"], "#e53935");
        assert_eq!(json["spinners"][0]["source"], "toots");
        assert_eq!(
            json["spinners"][0]["token_hash"],
            json!(spinner.token_hash.unwrap())
        );
        let entry = &json["entries"][0];
        assert_eq!(entry["date"], "2026-12-26T10:00:00Z");
        assert_eq!(entry["thread"], "Toots");
        assert_eq!(entry["content"], "Olá!");
        assert_eq!(entry["latitude"], -30.5);
        assert_eq!(entry["external_id"], "42");
        assert_eq!(entry["attachments"].as_array().unwrap().len(), 3);
        assert_eq!(entry["attachments"][2]["name"], "b.txt");
        assert_eq!(entry["attachments"][2]["sha256"], json!(a));
        assert_eq!(json["entries"][1]["date"], "2020-01-01T00:00:00.500Z");
        assert_eq!(json["entries"][1]["source"], Value::Null);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_export_leaves_nothing() {
        let root = env::temp_dir().join(format!("loom-export-failed-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let settings = Settings {
            loom: Vec::new(),
            spinners: Vec::new(),
        };
        let journal = Journal {
            version: VERSION,
            threads: Vec::new(),
            entries: Vec::new(),
            spinners: Vec::new(),
        };
        let storage = Storage::new(root.join("attachments"), root.join("thumbnails"));

        // A directory in its place: the rename fails.
        let path = root.join("loom.zip");
        fs::create_dir(&path).unwrap();
        assert!(write(&path, &settings, &journal, &storage).is_err());
        assert_eq!(list(&root).unwrap(), [path]);

        fs::remove_dir_all(&root).unwrap();
    }
}
