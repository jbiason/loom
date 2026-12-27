//! Loading a ZIP file made by `export` (see `archive`) into a new Loom, for
//! `loom import`.
//!
//! It's all or nothing: the database's transaction is only committed once
//! everything else is in its place. What a failure can leave behind are
//! attached files without rows, which are harmless, and used by the next try.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use sea_orm::{DatabaseConnection, TransactionTrait, prelude::DateTimeUtc};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zip::{ZipArchive, result::ZipError};

use crate::{
    archive::{self, Journal, Places, Settings, SpinnerFiles, VERSION},
    db::{self, restore::Rows},
    storage::{Storage, hex},
};

/// Errors from importing.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read the file: {0}")]
    Read(#[from] io::Error),
    #[error("failed to read the ZIP archive: {0}")]
    Zip(#[from] ZipError),
    #[error("it isn't a Loom export: it has no {0}")]
    NotAnExport(&'static str),
    #[error("its format is version {0}, and this Loom only reads version {VERSION}")]
    Version(u32),
    #[error("its loom.json is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("its loom.json is invalid: {0}")]
    Invalid(String),
    #[error("failed to write {path}: {error}")]
    Write {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
    #[error(transparent)]
    Database(#[from] db::Error),
}

/// An export, read and checked, except for the attached files.
pub struct Import {
    zip: ZipArchive<BufReader<File>>,
    settings: Settings,
    rows: Rows,
}

/// An attachment that can't be imported.
pub struct Lost {
    pub name: String,

    /// When its entry happened.
    pub date: DateTimeUtc,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// The export doesn't have the file (it was already missing then).
    Missing,

    /// The file isn't what was attached: its hash is another.
    Damaged,
}

impl Import {
    /// Reads the export `path`, and checks that everything in it makes
    /// sense, before anything is changed.
    pub fn open(path: &Path) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Format {
            version: u32,
        }

        let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
        let json = read(&mut zip, archive::JOURNAL)?.ok_or(Error::NotAnExport(archive::JOURNAL))?;
        // The version first: the rest may look different in another one.
        let Format { version } = serde_json::from_slice(&json)?;
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let rows = rows(serde_json::from_slice(&json)?)?;
        let settings = settings(&mut zip)?;
        Ok(Self {
            zip,
            settings,
            rows,
        })
    }

    /// How many entries it has.
    pub fn entries(&self) -> usize {
        self.rows.entries.len()
    }

    /// The names of the spinners whose files it has.
    pub fn spinners(&self) -> impl Iterator<Item = &str> {
        self.settings.spinners()
    }

    /// The files on disk that the export would have to replace, which it
    /// never does.
    pub fn in_the_way(&self, places: &Places) -> Vec<PathBuf> {
        self.settings
            .files(places)
            .into_iter()
            .map(|(path, _)| path)
            // Whatever is there, even a link to nowhere.
            .filter(|path| path.symlink_metadata().is_ok())
            .collect()
    }

    /// Stores the attached files, and returns the attachments whose file
    /// can't be: they're left out, but their entries aren't.
    pub async fn store_files(&mut self, storage: &Storage) -> Result<Vec<Lost>, Error> {
        let mut lost = HashMap::new();
        for file in &mut self.rows.files {
            let content = match read(&mut self.zip, &archive::attachment(&file.sha256)) {
                Ok(Some(content)) => content,
                Ok(None) => {
                    lost.insert(file.sha256.clone(), Why::Missing);
                    continue;
                }
                // It doesn't match the checksum the ZIP file has for it.
                Err(Error::Zip(ZipError::Io(error)))
                    if error.kind() == io::ErrorKind::InvalidData =>
                {
                    lost.insert(file.sha256.clone(), Why::Damaged);
                    continue;
                }
                Err(error) => return Err(error),
            };
            if hex(&Sha256::digest(&content)) != file.sha256 {
                lost.insert(file.sha256.clone(), Why::Damaged);
                continue;
            }
            file.size = i64::try_from(content.len()).expect("no file is that big");
            storage
                .store(&content)
                .await
                .map_err(|error| Error::Write {
                    path: storage.path(&file.sha256),
                    error,
                })?;
        }

        let dates: HashMap<i32, DateTimeUtc> = self
            .rows
            .entries
            .iter()
            .map(|entry| (entry.id, entry.date))
            .collect();
        self.rows
            .files
            .retain(|file| !lost.contains_key(&file.sha256));
        let left_out = self
            .rows
            .attachments
            .extract_if(.., |attachment| lost.contains_key(&attachment.sha256));
        Ok(left_out
            .filter_map(|attachment| {
                Some(Lost {
                    date: *dates.get(&attachment.entry_id?)?,
                    why: lost[&attachment.sha256],
                    name: attachment.name,
                })
            })
            .collect())
    }

    /// Saves everything else: the database's rows, and the configuration
    /// files in `places`. If anything fails, nothing is saved.
    pub async fn save(self, db: &DatabaseConnection, places: &Places) -> Result<(), Error> {
        let txn = db.begin().await.map_err(db::Error::Restore)?;
        db::restore::all(&txn, self.rows).await?;

        let mut created = Vec::new();
        let mut saved = write_all(&self.settings.files(places), &mut created);
        if saved.is_ok() {
            saved = txn
                .commit()
                .await
                .map_err(|error| db::Error::Restore(error).into());
        }
        if saved.is_err() {
            for path in created {
                let _ = fs::remove_file(path);
            }
        }
        saved
    }
}

impl Settings {
    /// Each file's place on disk and content. Loom's goes last: that it
    /// exists means that Loom is set up.
    fn files(&self, places: &Places) -> Vec<(PathBuf, &[u8])> {
        let mut files = Vec::new();
        for spinner in &self.spinners {
            if let Some(state) = &spinner.state {
                files.push((places.spinner_state(&spinner.name), state.as_slice()));
            }
            files.push((places.spinner_config(&spinner.name), &spinner.config));
        }
        files.push((places.loom.clone(), &self.loom));
        files
    }
}

/// The content of a file in the ZIP file, or `None` if it isn't there.
fn read(zip: &mut ZipArchive<BufReader<File>>, name: &str) -> Result<Option<Vec<u8>>, Error> {
    let mut file = match zip.by_name(name) {
        Ok(file) => file,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut content = Vec::new();
    file.read_to_end(&mut content).map_err(ZipError::Io)?;
    Ok(Some(content))
}

/// Reads the configuration files.
fn settings(zip: &mut ZipArchive<BufReader<File>>) -> Result<Settings, Error> {
    let loom = read(zip, archive::CONFIG)?.ok_or(Error::NotAnExport(archive::CONFIG))?;
    let names: Vec<String> = zip
        .file_names_raw()
        .filter_map(|name| {
            let name = str::from_utf8(name).ok()?;
            let name = name.strip_prefix("spinners/")?.split('/').next()?;
            // It names files on disk: only what a spinner takes as its name
            // (see `parse_name` in `loom-client`), and never a path.
            let valid = !name.is_empty()
                && !name.starts_with('-')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            valid.then(|| name.to_owned())
        })
        .collect();
    let mut spinners: Vec<SpinnerFiles> = Vec::new();
    for name in names {
        if spinners.iter().any(|spinner| spinner.name == name) {
            continue;
        }
        let Some(config) = read(zip, &archive::spinner_config(&name))? else {
            continue;
        };
        let state = read(zip, &archive::spinner_state(&name))?;
        spinners.push(SpinnerFiles {
            name,
            config,
            state,
        });
    }
    Ok(Settings { loom, spinners })
}

/// Turns the journal into the database's rows. The files' sizes aren't known
/// yet (see `Import::store_files`).
fn rows(journal: Journal) -> Result<Rows, Error> {
    let threads: HashMap<String, i32> = journal
        .threads
        .iter()
        .map(|thread| (thread.name.clone(), thread.id))
        .collect();
    if threads.is_empty() {
        return Err(Error::Invalid("it has no threads".to_owned()));
    }

    let mut rows = Rows {
        threads: Vec::new(),
        entries: Vec::new(),
        files: Vec::new(),
        attachments: Vec::new(),
        spinners: Vec::new(),
    };
    let mut files = HashSet::new();
    for thread in journal.threads {
        rows.threads.push(db::thread::Model {
            id: thread.id,
            name: thread.name,
            color: thread.color,
        });
    }
    for entry in journal.entries {
        let thread_id = *threads
            .get(&entry.thread)
            .ok_or_else(|| Error::Invalid(format!("there's no thread {:?}", entry.thread)))?;
        for attachment in entry.attachments {
            // It names a file on disk, too.
            let sha256 = attachment.sha256;
            if sha256.len() != 64
                || !sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(Error::Invalid(format!("{sha256:?} isn't a SHA-256")));
            }
            if files.insert(sha256.clone()) {
                rows.files.push(db::file::Model {
                    sha256: sha256.clone(),
                    content_type: attachment.content_type,
                    size: 0,
                });
            }
            rows.attachments.push(db::attachment::Model {
                id: attachment.id,
                entry_id: Some(entry.id),
                sha256,
                name: attachment.name,
                created_at: date(&attachment.created_at)?,
            });
        }
        rows.entries.push(db::entry::Model {
            id: entry.id,
            date: date(&entry.date)?,
            content: entry.content,
            thread_id,
            latitude: entry.latitude,
            longitude: entry.longitude,
            source: entry.source,
            external_id: entry.external_id,
            source_url: entry.source_url,
        });
    }
    for spinner in journal.spinners {
        rows.spinners.push(db::spinner::Model {
            id: spinner.id,
            name: spinner.name,
            source: spinner.source,
            token_hash: spinner.token_hash,
            last_seen: spinner.last_seen.as_deref().map(date).transpose()?,
        });
    }
    Ok(rows)
}

/// Reads a date with its time, in RFC 3339, as UTC.
fn date(text: &str) -> Result<DateTimeUtc, Error> {
    DateTime::parse_from_rfc3339(text)
        .map(|date| date.with_timezone(&Utc))
        .map_err(|_| Error::Invalid(format!("{text:?} isn't a date")))
}

/// Creates the files, readable only by the user, with their directories.
/// The ones created go to `created`, also when it fails.
fn write_all(files: &[(PathBuf, &[u8])], created: &mut Vec<PathBuf>) -> Result<(), Error> {
    for (path, content) in files {
        let mut write = || {
            if let Some(directory) = path.parent() {
                fs::create_dir_all(directory)?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
            created.push(path.clone());
            file.write_all(content)?;
            file.sync_all()
        };
        write().map_err(|error| Error::Write {
            path: path.clone(),
            error,
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use serde_json::json;
    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::export;

    /// The SHA-256 of "a" and of "gone".
    const A: &str = "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb";
    const GONE: &str = "283bb9deef02e6843abfb538efa1eca70801bd8a701c3f98191e123496339247";

    /// A place on disk for one test, with a new Loom.
    struct Loom {
        root: PathBuf,
        places: Places,
        storage: Storage,
        db: DatabaseConnection,
    }

    impl Loom {
        /// A Loom with a new database, in a temporary directory only for
        /// `test`.
        async fn new(test: &str) -> Self {
            let root = env::temp_dir().join(format!("loom-import-{test}-{}", process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            let url = format!("sqlite://{}?mode=rwc", root.join("loom.db").display());
            Self {
                places: Places {
                    loom: root.join("config/loom.toml"),
                    spinners: root.join("config/spinners"),
                    states: root.join("state/spinners"),
                },
                storage: Storage::new(root.join("attachments"), root.join("thumbnails")),
                db: db::connect(&url).await.unwrap(),
                root,
            }
        }

        /// Its journal, as `loom.json` has it.
        async fn journal(&self) -> serde_json::Value {
            serde_json::to_value(Journal::load(&self.db).await.unwrap()).unwrap()
        }
    }

    /// A journal as it's in the ZIP file.
    fn journal() -> serde_json::Value {
        json!({
            "version": 1,
            "threads": [
                { "id": 3, "name": "Toots", "color": "#e53935" },
                { "id": 7, "name": "Travels", "color": "#1e88e5" },
            ],
            "entries": [
                {
                    "id": 5,
                    "date": "2026-12-26T10:00:00Z",
                    "thread": "Travels",
                    "content": "Olá!",
                    "latitude": -30.5,
                    "longitude": 51.25,
                    "source": null,
                    "external_id": null,
                    "source_url": null,
                    "attachments": [{
                        "id": 11,
                        "name": "a.txt",
                        "content_type": "text/plain",
                        "sha256": A,
                        "created_at": "2026-12-26T10:00:01.500Z",
                    }],
                },
                {
                    "id": 9,
                    "date": "2020-01-01T00:00:00Z",
                    "thread": "Toots",
                    "content": "Old",
                    "latitude": null,
                    "longitude": null,
                    "source": "toots",
                    "external_id": "42",
                    "source_url": "https://example.com/42",
                    "attachments": [],
                },
            ],
            "spinners": [
                {
                    "id": 2,
                    "name": "Toots",
                    "source": "toots",
                    "token_hash": A,
                    "last_seen": "2026-12-26T10:00:00Z",
                },
                {
                    "id": 4,
                    "name": "Old",
                    "source": "old",
                    "token_hash": null,
                    "last_seen": null,
                },
            ],
        })
    }

    /// Makes the ZIP file `path`, from this journal and these other files.
    fn zip(path: &Path, journal: &serde_json::Value, files: &[(&str, &str)]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        let options = SimpleFileOptions::default();
        zip.start_file("loom.json", options).unwrap();
        serde_json::to_writer(&mut zip, journal).unwrap();
        for (name, content) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[tokio::test]
    async fn gets_back_what_was_exported() {
        let old = Loom::new("old").await;
        old.storage.store(b"a").await.unwrap();
        let exported = old.root.join("loom.zip");
        let settings = Settings {
            loom: b"[account]".to_vec(),
            spinners: vec![SpinnerFiles {
                name: "toots".to_owned(),
                config: b"thread = 'Toots'".to_vec(),
                state: Some(b"pending = []".to_vec()),
            }],
        };
        let old_journal = serde_json::from_value(journal()).unwrap();
        export::write(&exported, &settings, &old_journal, &old.storage).unwrap();

        let new = Loom::new("new").await;
        assert!(db::restore::is_new(&new.db).await.unwrap());
        let mut import = Import::open(&exported).unwrap();
        assert_eq!(import.entries(), 2);
        assert!(import.in_the_way(&new.places).is_empty());
        assert!(import.store_files(&new.storage).await.unwrap().is_empty());
        import.save(&new.db, &new.places).await.unwrap();

        assert_eq!(new.journal().await, journal());
        assert!(!db::restore::is_new(&new.db).await.unwrap());
        assert_eq!(fs::read(new.storage.path(A)).unwrap(), b"a");
        let (_, file) = db::attachment::get(&new.db, 11).await.unwrap().unwrap();
        assert_eq!(file.size, 1);
        let again = Settings::read(&new.places).unwrap();
        assert_eq!(again.loom, settings.loom);
        assert_eq!(again.spinners[0].config, settings.spinners[0].config);
        assert_eq!(again.spinners[0].state, settings.spinners[0].state);
        // What's added later goes on from the last id.
        let thread = db::thread::add(&new.db, "New", "#e53935").await.unwrap();
        assert_eq!(thread.id, 8);

        // Not over what is there now.
        let import = Import::open(&exported).unwrap();
        let in_the_way = import.in_the_way(&new.places);
        assert_eq!(
            in_the_way,
            [
                new.places.spinner_state("toots"),
                new.places.spinner_config("toots"),
                new.places.loom.clone(),
            ]
        );

        fs::remove_dir_all(&old.root).unwrap();
        fs::remove_dir_all(&new.root).unwrap();
    }

    #[tokio::test]
    async fn leaves_out_the_files_it_cant_get() {
        let loom = Loom::new("lost").await;
        let path = loom.root.join("loom.zip");
        let mut journal = journal();
        let mut gone = journal["entries"][0]["attachments"][0].clone();
        gone["id"] = json!(12);
        gone["name"] = json!("gone.txt");
        gone["sha256"] = json!(GONE);
        journal["entries"][1]["attachments"] = json!([gone]);
        // One with another content, and the other not there.
        let damaged = archive::attachment(A);
        zip(&path, &journal, &[("loom.toml", ""), (&damaged, "b")]);

        let mut import = Import::open(&path).unwrap();
        let lost = import.store_files(&loom.storage).await.unwrap();
        let lost: Vec<_> = lost
            .iter()
            .map(|lost| (lost.name.as_str(), lost.why, lost.date.to_string()))
            .collect();
        assert_eq!(
            lost,
            [
                ("a.txt", Why::Damaged, "2026-12-26 10:00:00 UTC".to_owned()),
                (
                    "gone.txt",
                    Why::Missing,
                    "2020-01-01 00:00:00 UTC".to_owned()
                ),
            ]
        );
        import.save(&loom.db, &loom.places).await.unwrap();
        journal["entries"][0]["attachments"] = json!([]);
        journal["entries"][1]["attachments"] = json!([]);
        assert_eq!(loom.journal().await, journal);

        fs::remove_dir_all(&loom.root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_import_leaves_nothing() {
        let loom = Loom::new("failed").await;
        let path = loom.root.join("loom.zip");
        let mut journal = journal();
        journal["entries"][0]["attachments"] = json!([]);
        let files = [("loom.toml", ""), ("spinners/toots/config.toml", "")];
        zip(&path, &journal, &files);
        let before = loom.journal().await;

        // Loom's file, the last one, appears after the check.
        fs::create_dir_all(loom.places.loom.parent().unwrap()).unwrap();
        fs::write(&loom.places.loom, "mine").unwrap();
        let import = Import::open(&path).unwrap();
        assert!(matches!(
            import.save(&loom.db, &loom.places).await,
            Err(Error::Write { .. })
        ));
        assert_eq!(loom.journal().await, before);
        assert!(!loom.places.spinner_config("toots").exists());
        assert_eq!(fs::read(&loom.places.loom).unwrap(), b"mine");

        // The database refuses it: two entries with the same id.
        fs::remove_file(&loom.places.loom).unwrap();
        journal["entries"][1]["id"] = json!(5);
        zip(&path, &journal, &files);
        let import = Import::open(&path).unwrap();
        assert!(matches!(
            import.save(&loom.db, &loom.places).await,
            Err(Error::Database(_))
        ));
        assert_eq!(loom.journal().await, before);
        assert!(!loom.places.loom.exists());

        fs::remove_dir_all(&loom.root).unwrap();
    }

    #[tokio::test]
    async fn refuses_what_makes_no_sense() {
        let loom = Loom::new("refused").await;
        let path = loom.root.join("loom.zip");
        let toml = ("loom.toml", "");
        let refused = |journal: &serde_json::Value| {
            zip(&path, journal, &[toml]);
            Import::open(&path).err().unwrap().to_string()
        };

        // A version from the future, whatever else it has.
        let error = refused(&json!({ "version": 2 }));
        assert!(error.contains("version 2"), "{error}");
        for (pointer, value) in [
            ("/threads", json!([])),
            ("/entries/0/thread", json!("Other")),
            ("/entries/0/date", json!("yesterday")),
            ("/entries/0/attachments/0/sha256", json!("../../loom.db")),
            ("/entries/0/attachments/0/sha256", json!("é")),
        ] {
            let mut journal = journal();
            *journal.pointer_mut(pointer).unwrap() = value;
            let error = refused(&journal);
            assert!(error.contains("loom.json is invalid"), "{error}");
        }

        zip(&path, &journal(), &[]);
        assert!(matches!(
            Import::open(&path),
            Err(Error::NotAnExport("loom.toml"))
        ));

        // Names that would leave the spinners' directory aren't taken.
        zip(
            &path,
            &journal(),
            &[
                toml,
                ("spinners/../config.toml", ""),
                ("spinners/a b/config.toml", ""),
                ("spinners/good/config.toml", ""),
                ("other/file", ""),
            ],
        );
        let import = Import::open(&path).unwrap();
        assert_eq!(import.spinners().collect::<Vec<_>>(), ["good"]);

        fs::remove_dir_all(&loom.root).unwrap();
    }
}
