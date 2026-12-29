# Architecture

This document describes how Loom is put together: what each part does, where
it lives, and the decisions that aren't obvious from reading a single file. It
names modules and concepts rather than functions or lines, so it only needs
changing when the structure changes.

## Overview

Loom is a single-user personal journal, served as a web application. You
write entries in the browser; each entry belongs to a *thread* (a category
with a name and a color) and is shown on a timeline, newest first, grouped by
month and, inside each month, by day. An entry can have a location, shown on
a map. Files can be attached to entries; images are shown on the entry's
card, and GPX, KML and KMZ files (recorded tracks, routes, places and areas)
on a map.

Entries can also come from other programs, through Loom's API (see
[API](#api)), named after weaving too:

- *Spools*: importers that load an existing archive into Loom once (like
  another journal app's export), instead of running all the time. A spool
  holds a lot of thread at once, while a spinner makes it a little at a
  time. There's one for Day One and one for ListenBrainz (see
  [Spools](#spools)).
- *Spinners*: small separate programs that keep pulling your content from
  other places and push it into Loom. There's one for Mastodon and Pixelfed,
  one for email, one for ListenBrainz, one for Steam and one for Stremio
  (see [Spinners](#spinners)).
- *Gallery* (planned): an API for other services to show Loom's content,
  the opposite direction of the spinners' API. A tapestry is made to be
  shown, and the gallery is where others see it.

## Vocabulary

The interface names things after weaving; the code uses plainer names:

| On screen | In the code               |
| --------- | ------------------------- |
| knot      | entry (`entry`)           |
| tapestry  | timeline (`timeline`)     |
| thread    | thread (`thread`)         |
| bead      | attachment (`attachment`) |

Text shown to people (titles, buttons, messages) uses the names on the left.
Everything else (modules, types, routes, HTML ids, CSS classes, terminal
messages, and this document) uses the ones on the right.

## Workspace

The repository is a Cargo workspace:

- `loom`: the main binary, which serves the web interface and the API.
- `loom-client`: a client for Loom's [API](#api), which the spools and
  spinners use. It logs in with the account or a spinner's token, and its
  errors tell apart what a spinner does about them: try again later (Loom
  didn't answer), stop (the login is wrong), or leave that entry out (Loom
  refused it). It also has what the spinners share: where their files are,
  writing them, and the lock (`spinner`), asking questions in the terminal
  (`terminal`), the timezone the user chose (`timezone`), when days start, end
  and can be sent (`days`), and writing text and HTML as Markdown (`markdown`,
  `html`).
  `html5gum` splits the HTML into tags and text, as a SAX parser would;
  `html5ever` would bring 12 more crates, for building a page's tree.
- `spinners/activitypub`: the spinner for Mastodon and Pixelfed
  (`spinner-activitypub`).
- `spinners/email`: the spinner for email (`spinner-email`).
- `spinners/listenbrainz`: the spinner for ListenBrainz
  (`spinner-listenbrainz`). It's also a library, with what its spool uses.
- `spinners/steam`: the spinner for Steam (`spinner-steam`).
- `spinners/stremio`: the spinner for Stremio (`spinner-stremio`).
- `spools/dayone`: the Day One spool (`spool-dayone`).
- `spools/listenbrainz`: the ListenBrainz spool (`spool-listenbrainz`).

Dependencies that several crates use (`clap`, `serde`, `tracing`,
`loom-client` itself...) are declared once, in the workspace's `Cargo.toml`.

`loom-client` also makes the HTTP clients for other servers
(`http_client`), with `https://`: `rustls`, with `ring` for the
cryptography and the system's certificates. `ring` has to be chosen before
the first client is made, or `reqwest` panics, so it's done in that one
place, for every program. `rustls` marks `ring` as deprecated since it has
no post-quantum key exchange; `aws-lc-rs`, which does, would be a second
cryptography library in the tree (SeaORM uses `ring` too), with C code to
compile.

## The `loom` binary

### Startup

`main.rs` runs these steps in order, and exits with a message if any fails:

1. Sets up logging (`tracing`, see [Logging](#logging)).
2. Parses the command line (`cli`). Every option can also come from an
   environment variable (`LOOM_SERVER_ADDR`, `LOOM_DATABASE_URL`, ...). With
   a command, such as `loom export`, it does only that and exits (see
   [Export and import](#export-and-import)).
3. Creates the data directory.
4. Loads the configuration file (`config`). If there is none, it asks for a
   username, a password and the timezone in the terminal, and writes the file
   (the *first run*).
5. Checks the display settings (timezone and date formats), so a mistake in
   the file stops Loom at startup instead of on the first page.
6. Connects to the database and applies any pending migrations (`db`).
7. Removes attachments and files nothing uses anymore (`cleanup`, see
   [Attachments](#attachments)).
8. Serves the web interface (`ui`) on the server address, and the API
   (`api`) on the API address, together: if either fails, Loom stops. Both
   share the database, the storage and the live updates' channel
   (`updates`), so a change made through the API shows in open tabs.

On Ctrl+C, open requests on both get 2 seconds to finish. The live update streams
never finish on their own, so they are cut then; browsers reconnect them when
Loom is back.

### Logging

Logs go to stderr through `tracing` and `tracing-subscriber` (plain text, no
colours). The level is "info" unless `RUST_LOG` says otherwise, e.g.
`RUST_LOG=debug` or `RUST_LOG=loom=debug`:

- `error`: anything that failed, at startup (before exiting) or in a
  request (which then answers with an error page).
- `warn`: a failure Loom carries on after, such as the sweep not removing a
  file from disk.
- `info`: the addresses Loom listens on and the sweep's summary.

The error and the values involved (paths, hashes) go in fields, not in the
message. sqlx logs every query at "info" (SeaORM's choice), so the default
filter keeps only its warnings (slow queries); "sqlx=info" in `RUST_LOG`
brings the queries back.

The first run's questions are a conversation in the terminal, not logs, so
they are printed as they are.

### Code map

- `api`: the API, through TopCoat, on its own router and listener (see
  [API](#api)). Its module tree follows the URLs, like `ui`'s:
  `api/v1/entries/source/external_id.rs` serves
  `/v1/entries/{source}/{external_id}`.
  - `mod.rs`: the router, logging in (the account, or a spinner's token),
    and turning errors into JSON.
  - `v1`: the first version: `health`, `attachments` and `entries`.
- `cleanup`: the sweep that removes unused attachments and files.
- `cli`: command line options.
- `config`: the configuration file: the account (username and password hash,
  Argon2id), the display settings (timezone, month and time formats, theme)
  and the limit for attached files.
- `db`: the database, through SeaORM. One module per table, holding its model
  and the operations on it, plus the migrations:
  - `thread`: threads, and the rules for them (unique names ignoring case,
    `#rrggbb` colors, never deleting the last one), finding one by name or
    creating it (for the API), and the color new threads start with.
  - `entry`: entries, and their locations (`Location`); adding, editing,
    and saving the ones sent through the API (`put`), all through the same
    steps inside a transaction; and searching their text (`search`).
  - `attachment`: files attached to entries, or uploaded and waiting for
    their entry to be saved.
  - `file`: the stored files, one row per file on disk.
  - `spinner`: the spinners: adding and revoking them, their tokens, and
    finding one by its token.
  - `migrations`: the schema.
  - `restore`: filling all tables of a new database, for `import`.
- `export` and `import`: saving everything to a ZIP file, and loading it into
  a new Loom (see [Export and import](#export-and-import)). `archive` is what
  both share: the file's format, and where the configuration files are.
- `kmz`: reading the KML file inside a KMZ archive.
- `photo`: reading where and when a photo was taken, from its EXIF data.
- `storage`: the attached files and their thumbnails on disk.
- `thumbnail`: making the thumbnails of images.
- `updates`: the changes sent to the open live update streams, from the web
  interface or the API (see [Live updates](#live-updates)).
- `upload`: adding an uploaded file (storing it, its thumbnail, its row),
  the same way for the web interface and the API.
- `ui`: the web interface, through TopCoat. Its module tree follows the URLs:
  `ui/threads/thread_id/edit.rs` serves `/threads/{thread_id}/edit`.
  - `mod.rs`: the router, the page layout (with the top bar's search box
    and thread filter on journal pages), the journal's pages' frame (the tabs, panels and
    viewers) and the "Current" tab, logging in being required, and turning
    errors into messages.
  - `on_this_day`: the "On this day" tab.
  - `search`: the search page, and splitting what it finds into parts.
  - `older`: the older parts of the timeline or of a search (see the
    timeline's bullet below).
  - `components`: pieces shared by several pages and responses (the timeline
    and its parts, a month, a day, an entry's card, a thread's label, an entry's location
    link, the "New entry" thread select).
  - `entries`, `threads`: the routes that edit entries and threads.
  - `sources`: the names of where entries came from, for their cards.
  - `settings`: the settings page: the theme (`settings/theme`), the threads
    (whose routes are in `threads`) and the spinners (`settings/spinners`).
  - `attachments`: the upload route (see `upload`), serving attached files
    (and the thumbnails of images, and the KML inside a KMZ), and the
    panels' attachment list.
  - `login`, `logout`, `sessions`, `session_cookie`: logging in and sessions.
  - `theme_cookie`: the theme chosen in a browser.
  - `events`: the live updates' stream (see below).
  - `dates`: showing dates in the configured timezone and formats, and reading
    them back from forms.
  - `range`: reading which part of a file a request asks for.
  - `markdown`: rendering entries (see [Security](#security)).
  - `static_files`: the CSS and JavaScript files: the vendored libraries
    (Pico CSS, htmx and its SSE extension, Leaflet), and Loom's own
    `loom.css`, `loom.js` (placing new entries) and `map.js`; and Loom's
    icon, `icon.svg`.

## Spools

A spool is its own binary in the workspace, which reads an archive and
sends it through the API. It asks for the password in the terminal (shown
as typed, like the first run: it runs once, or seldom), and takes the API's
address from `--api` or `LOOM_API_ADDR`. That's the variable Loom itself
takes the address to listen on from, so setting it once is enough for Loom
and all spools and spinners. Loom writes it without a scheme
(`127.0.0.1:8081`), so one without it gets `http://`. The thread to import
into comes from `--thread`, or is asked for.

A failed entry doesn't stop the import: the failures are listed at the end,
and the spool exits with `2`. Running it again replaces the entries instead
of adding them twice. Open tabs get every entry as an event (placing only
those in the months they have loaded), so it's better to import with them
closed.

### Day One (`spool-dayone`)

`spool-dayone --user NAME path/to/Journal.json` imports one journal of an
unzipped Day One JSON export: the export has one JSON file per journal, and
the journals' files next to them (`photos/`, `videos/`, `audios/`, `pdfs/`,
named by their MD5 and type). The thread it offers is the file's name. For
each entry:

1. It uploads the entry's photos, videos, recordings and PDFs, in their order
   in the entry, with Day One's original names when it kept them (adding the
   extension when a name has none). A recording has no name, and the journal
   only has how its sound is encoded ("aac"), not its extension ("m4a"), so its
   file is found by the MD5. A missing file (exports lack a few) is reported
   and left out.
2. It sends the entry, as `dayone`, by its UUID: `creationDate` (already
   in UTC), the location, and the text without its references to the files
   (`![](dayone-moment://...)`), which became the attachments. Tags the
   text doesn't already have as `#tag` are added as a last line
   (`#Travels, #Movie night`), commas between them since tags can have
   spaces. Weather, music, activity, starred and pinned are left out.

A journal of about 16,000 entries took 19 minutes with debug builds.

### ListenBrainz (`spool-listenbrainz`)

`spool-listenbrainz --user NAME path/to/export` imports the songs played in an
unzipped ListenBrainz export: `user.json` has the username, and
`listens/<year>/<month>.jsonl` the plays, one per line. It makes the entries
[the spinner](#listenbrainz-spinner-listenbrainz) would, one per day, with the
spinner's own code for their text, link and days. `--from` and `--until` import
only some of the days.

Some details:

- **It sends the spinner's source and ids** (`listenbrainz`,
  `plays-2026-12-25`), so a day that both send is one entry. That needs the
  spinner to be named "ListenBrainz" in Loom, and added before the import,
  since Loom refuses a new spinner whose source has entries.
- **Days start and end by Loom's timezone,** which is also what the spinner
  uses unless told otherwise.
- **The export's last day is left out,** since it wasn't over when the export
  was made. Sending it could also replace a complete one from the spinner.
- **A line that can't be read stops it,** before anything is sent: it means a
  file cut short, or a format it doesn't know, and days would be left
  incomplete.
- **Loved songs are left out.** The export has their ids, but not their names,
  and only some can be found among the plays.
- **It's fast:** 20 years of plays (313,000 records, 4,900 days) took 40
  seconds with debug builds.

## Spinners

A spinner is its own binary in the workspace, which runs all the time. One
process runs for each account, with a name given in the command line; the
name has its own configuration, state, and token in Loom, so one account
can fail or be revoked without the others.

At "info", a check only logs that it started ("Checking for…"), what it
found, and that it finished, with how many `knots` it sent to Loom: the new
ones and the ones sent again, not counting their files. ListenBrainz's logs
each knot instead, and finishes with how many `songs` and `loved` ones are
waiting for their day to be over. The details are at "debug", and a check that
fails has a warning.

### Mastodon and Pixelfed (`spinner-activitypub`)

`spinner-activitypub NAME` asks in the terminal for what it needs the first
time it runs with a new name, and starts right away after that. Every 15
minutes (`interval` in the configuration), it gets the posts newer than the
last one it handled and the ones edited since, and sends them to Loom with
their files. `--once` checks once and exits. Its modules:

- `main`: the steps, one after another, with the loop.
- `setup`: the conversation in the terminal: the first run, `--login`, which
  only gets a new login from the server, and `--from`, which starts from
  another post.
- `config`: the configuration file: the thread, and the address and token
  of both Loom and the server.
- `state`: how far the import got.
- `server`: the server's API.
- `sync`: sending posts to Loom, keeping the state up to date.
- `post`: a post's fields, which posts to bring, and their text.
- `media`: a post's files, and downloading them.
- `markdown`: the posts' HTML to Markdown, with their mentions and hashtags.
  The conversion itself is in `loom-client` (`html`).

Some details:

- **It uses the Mastodon client API,** which Pixelfed has too, not
  ActivityPub itself: that only gives an account's public posts.
- **Logging in to the server** is OAuth, without a page of the spinner's own
  to come back to: the server shows a code, and the user pastes it. Mastodon
  shows the code alone and Pixelfed a JSON with it, so both are taken. Only
  the `read` permission is asked for, and always named, since Pixelfed's
  default includes writing.
- **Only `https://` servers,** except on the same computer (for testing).
  Redirects aren't followed, but told to the user.
- **The first run saves nothing until every answer works,** the
  configuration last: that it exists means the first run is over. Without a
  terminal (as a service), a missing configuration is an error.
- **Loom's address** comes from `--api`, `LOOM_API_ADDR` or the
  configuration, in this order, so the variable moves everything at once.
  The first run offers it as the default answer.
- **`--interval` wins over the configuration** too, but is never saved in it.
- **The account is kept by its id,** and `--login` refuses another one, so
  two accounts never mix under one name.
- **The state is the last post handled** (`last`), and those up to it still
  to be sent (`pending`). Starting from a given post puts it in both, so
  it's included. `--from` only changes these two, then goes on as usual.
  Both files are written apart and renamed, so a crash can't
  leave half of one.
- **Only one process per name,** by a lock on a file next to the state,
  which the system lets go of when the process ends.
- **New posts are listed from the newest back** (`since_id` and `max_id`),
  all of them before sending any. `min_id` would give the oldest first, but
  not in Pixelfed, where posts would be missed.
- **They're sent from the oldest,** saving the state after each one, so
  stopping at any point loses nothing: at most, the last post is sent again
  and replaces itself. A post that Loom refuses goes to `pending` and the
  others go on; if Loom or the server stops working, the check ends there,
  and the next one goes on from the same post.
- **Only what needs the user stops it:** a login that expired or was
  revoked, or a state that can't be saved. Anything else is logged and tried
  again at the next check, also right after starting, since Loom may start
  later than its spinners.
- **Both logins are checked every time,** even with nothing to send. It's
  how Loom's settings page shows that a spinner is alive; and Mastodon may
  answer a login that's gone with only the public posts, not with an error.
- **Edits are found by their date,** kept in the state (`edits`) for the 40
  newest posts: one with another date is sent again, replacing the whole
  entry. Only the ones the spinner handled are there, so editing a post from
  before the start doesn't bring it.
- **Deleting a post doesn't delete its entry:** Mastodon can delete old
  posts by itself, and Pixelfed lists none for an account that moved.
- **Which posts to bring is decided here,** not by the server's options,
  which differ: boosts and direct messages never, replies to others only
  with `replies = true` in the configuration, replies to oneself always.
- **The text is escaped,** so that it shows as on the server: a post that says
  `*this*` keeps its asterisks.
- **When the server asks to slow down** (`429`), the spinner waits for as
  long as it says, up to 5 minutes at a time.
- **Files are downloaded without the login,** by a client of their own,
  since they may be on another host. It follows redirects, which the one for
  the server's API doesn't.
- **A file that can't be brought** is a link in the text if it would fail
  again (it's gone, or not a media file). If it may work later (the server
  has a problem or doesn't answer), the post goes to `pending`, and arrives
  when all of its files do.
- **Only Loom knows its limit for files,** so the spinner tries to upload
  any size. If Loom refuses one, the spinner logs an error and sends the post
  without it.
- **Files are named by what they are** ("Image 2.jpg"), since the servers
  only have random names for them.
- **Descriptions of files (alt text) are only brought with
  `descriptions = true`** in the configuration, since many only tell what the
  image shows, for who can't see it. They are quotes at the end of the text,
  each starting with what it's about ("Image 2:") if the post has several files.

### Email (`spinner-email`)

`spinner-email NAME` brings the emails the user sends to themselves from an
ordinary mailbox, through IMAP. It works as the one above in what isn't said
here: the first run, Loom's address, the lock, the files, `--interval` and
`--once`. Filters tell which thread an email goes to. They're changed with
commands (`filter`, `sender`), also while the spinner is running. The modules:

- `main`: the commands, and the spinner's steps, with the loop.
- `cli`: the options and the commands.
- `setup`: the conversations in the terminal: the first run, and `--from`.
- `commands`: `filter` and `sender`, with a function for each.
- `config`: the configuration file: both logins, the accepted senders, the
  archive and the filters.
- `state`: how far each folder was read, and which emails were sent.
- `mailbox`: IMAP. The only module that talks to the mail server.
- `folder_name`: folder names with accents, which IMAP writes in its own way.
- `tls`: the encryption, and the certificate the user trusted.
- `filter`: which thread an email goes to, if any.
- `email`: an email's headers, text and files.
- `sync`: sending emails to Loom, keeping the state up to date, and archiving
  them.

`filter` and `email` use neither the network nor the disk, so they're tested
with sample emails.

At each check, it reads the configuration again, checks both logins, and reads
the inbox for keywords, and then each filter's folder. The headers of the new
emails come first, so that a large one that isn't for Loom is never downloaded.

Which emails:

- **Only from accepted senders.** An address isn't a secret, and neither is a
  keyword that was used once. If an email has several senders, all of them have
  to be accepted. The worst that a forged email can do is to add an entry: it
  can't change or delete another.
- **The folder wins, then the address, then the subject.** Keywords only count
  in the inbox. Its own filter, if there's one, is the exception: every email
  starts there, so it only takes what no known keyword does. The inbox is
  therefore read twice, each time from a position of its own.
- **An unknown keyword is logged,** since it's probably a typo.
- **`since` stays in the configuration,** as a day or `now`. A day is compared
  with the email's own date. `now` isn't turned into a day, since an older email
  may be moved to the folder later: reading just starts at the folder's end.

Reading and sending:

- **An email is sent once,** known by its `Message-ID`, which it keeps in any
  folder. An email never changes, so sending it again could only undo what the
  user did in Loom. The state has the ids of all emails sent.
- **New emails are those with a number (UID) above the last one read.** If the
  server numbers a folder again (`UIDVALIDITY` changes), the spinner looks at
  the ones since the day before it was last read, and the ids leave out the ones
  already sent.
- **The state is saved after each email,** and an email that Loom refuses goes
  to `pending`, as in the other spinners.
- **`--from` marks emails as pending,** and forgets that they were sent. Going
  back to an earlier position would also bring older emails that were moved to a
  folder later. It leaves the archive alone, since the user may have archived an
  email because they don't want it in Loom.
- **The commands never write what the running spinner does.** They change the
  configuration, which it only reads. The state is the spinner's: `filter add`
  only writes it if it gets the lock.
- **A mistake in the configuration doesn't stop a running spinner:** it goes on
  with the last one that worked. A refused login, a certificate that changed or
  a revoked token do, since they need the user. A server that says it can't
  check logins for now is only tried again.

The text and files:

- **The HTML version is used when there's one,** since the plain one often has
  its lines cut at about 78 characters, and Loom keeps every line break. It
  isn't escaped, so Markdown typed in the email works. For that, the conversion
  also keeps the spaces at the start of a line and what's in a `<pre>`, and
  undoes the links that email programs make inside `[text](address)`.
- **The signature is left out** if it comes after the standard line (`-- `) and
  has at most 10 lines. More than that is probably a forwarded email.
- **The place is the first photo's that has one.** Loom finds it, and answers
  with it when the photo is uploaded. The photo's date isn't used: the email's
  is when the user wrote it.
- **Images in the middle of the text are attached** like any file. PGP and
  S/MIME signatures and keys are left out.

The mailbox:

- **`async-imap`** does the IMAP, on a small `tokio` runtime inside `mailbox`,
  so the rest blocks like in the other spinners. The blocking alternative,
  `imap`, has a last stable version from 2021 with known problems, and an alpha
  that looks abandoned.
- **It's always encrypted.** A certificate the system doesn't trust, such as
  Proton Mail Bridge's, is accepted only if the user says so in the first run,
  and from then on only that certificate is, by its SHA-256.
- **Reading changes nothing:** folders are opened with `EXAMINE`, and emails read
  with `BODY.PEEK`, which doesn't mark them as read.
- **Archiving is the only change,** and only for emails in the inbox that Loom
  has. They're noted in the state (`to_archive`) before being moved, so a move
  that fails is tried again without sending the email again. Without IMAP's
  `MOVE`, they're copied, and only the originals are deleted (`UID EXPUNGE`).
  Nothing is moved if the server numbered the inbox again.
- **Only logins with a password.** A service with another kind, such as
  Outlook.com, would get a spinner of its own.

### ListenBrainz (`spinner-listenbrainz`)

`spinner-listenbrainz NAME` makes up to two entries for each day: the songs
played (`plays-2026-12-25`) and the songs loved (`loved-2026-12-25`), both as
lists with a line per artist, in alphabetical order. It works as the
[first one](#mastodon-and-pixelfed-spinner-activitypub) in what isn't said here:
the first run, Loom's address, the lock, the files, `--interval`, and what stops
it.

Its [spool](#listenbrainz-spool-listenbrainz) has to make the same entries, so
`day` and `listenbrainz` are in a library (`lib`) that both use. They aren't in
`loom-client`, since no other program needs them. The modules:

- `main`: the steps, one after another, with the loop.
- `setup`: the conversation in the terminal: the first run, and `--from`,
  which starts again from another day.
- `config`: the configuration file: the thread, what to bring, the timezone,
  the token of both Loom and ListenBrainz, and their addresses.
- `state`: how far the import got.
- `listenbrainz`: ListenBrainz's API.
- `sync`: bringing days to Loom, keeping the state up to date.
- `day`: which songs belong to each day, which plays are repeats, and the text.
  It has nothing specific to ListenBrainz.

Some details:

- **A day is sent 3 hours after it's over,** so that its last plays have time
  to arrive.
- **The clock is checked every hour** (`interval`), instead of sleeping until
  the next day is ready: suspending the computer would make a long sleep end
  late. Both logins are checked every time too, and ListenBrainz is asked for
  the songs of the days that aren't ready, only to log how many there are. The
  other days are only looked at when one got ready, when the last check failed,
  or right after starting.
- **Plays come in UTC,** so a timezone tells which day each belongs to. The
  configuration has `"loom"`, `"system"` or a name. The first two are looked up
  at every check, so a change is followed; `/v1/health` gives Loom's. Nothing
  else is done about a change: a few songs around it may be in two entries, or
  in none.
- **Loom shows an entry by its own timezone,** so with another one here, an
  entry whose last song was near midnight may show on the day next to it.
- **The first run starts from the last day that is ready.** A long history is
  for a spool: ListenBrainz asks programs to use its export for that, not to
  go through the plays page by page.
- **Days are brought one by one, from the oldest,** saving the state after
  each one. After a long time off, it goes on for as long as ListenBrainz
  answers, and the next check does the rest.
- **Late plays are found by counting:** the state has how many plays each of
  the last 14 days had (`plays`). A day with more is sent again, replacing the
  whole entry. This is done before bringing new days, so that after some time
  off, the days from right before it are still among the 14.
- **Loved songs can arrive much later,** since those from Last.fm are imported
  by hand. So all the days since the first one (`start`) are compared, with
  the counts in `loved`.
- **A day Loom refuses doesn't stop the others.** Its plays go to `refused`,
  and its loved songs aren't counted, so both are sent again with the next
  day, or after a restart.
- **`--from` forgets what the state has from that day on.** If something was
  sent since then, it asks first, as that sends it again.
- **The token goes in every request,** even though plays are public: without
  it, ListenBrainz answers most of them with a page that checks for bots. If
  that page comes anyway, the spinner doesn't try to pass it, and tries again
  at the next check. The token also gives the username.
- **At most one request per second,** which is ListenBrainz's rule, and it
  waits for as long as it's told to after a `429`. The `User-Agent` has the
  address of Loom's repository, since a contact is required.
- **A page of plays may end in the middle of a second,** and the next one
  can't start inside it, so that second is asked for again, and what comes
  twice is dropped.
- **The API and the site have different addresses,** and someone's own
  ListenBrainz has others. `http://` is taken for those, with a warning in the
  first run, since the token isn't encrypted then.
- **The same song within 30 seconds is one play,** the first one. ListenBrainz
  can get a play twice, from the player and from Last.fm, with some seconds
  between them, and keeps both; so does importing Last.fm's history again.
  Last.fm doesn't count songs shorter than that, so two real plays are further
  apart. If the two have different names, they still count as two.
- **Songs played have the names the player sent,** not the ones ListenBrainz
  matched them with, which can be wrong. For loved songs, it gives the matched
  ones when it has them, or no name at all: those are left out.

### Stremio (`spinner-stremio`)

`spinner-stremio NAME` makes an entry each time the user watches a movie or an
episode in Stremio, with its title and summary. It works as the
[first one](#mastodon-and-pixelfed-spinner-activitypub) in what isn't said here:
the first run, Loom's address, the lock, the files, `--interval`, `--once`, and
what stops it. The modules:

- `main`: the steps, one after another, with the loop.
- `setup`: the conversations in the terminal: the first run, and `--login`,
  which only gets a new login from Stremio.
- `config`: the configuration file: the thread, whether to bring what's marked
  by hand, Loom's address and token, and Stremio's key.
- `state`: how each title was at the last check, and what is left to send.
- `stremio`: Stremio's API.
- `cinemeta`: Cinemeta, Stremio's public service with the summaries and the
  lists of episodes, by IMDb id.
- `youtube`: YouTube's public service with the name of a video's channel.
- `watched`: reading which episodes are marked as watched.
- `compare`: finding what was watched between two checks.
- `knot`: an entry's text, id and link.
- `sync`: finding what was watched and sending it, with the state.

`watched`, `compare` and `knot` use neither the network nor the disk, so
they're tested with sample titles.

Getting the data:

- **Stremio's API has no documentation.** What is here comes from the source
  code of its apps ([stremio-core](https://github.com/Stremio/stremio-core)),
  so it may change without notice. The app's own files have the same data, but
  only on that computer, and an update already changed where and how.
- **Logging in is by a link** that the user approves in the browser, so the
  spinner never has the password. The key it gives opens the whole account, as
  there are no permissions to choose. Stremio answers the same for a link that
  expired as for one not approved yet, so there's a new one after 5 minutes.
- **Errors come with the status `200`,** with a code in the body.
- **Titles marked as removed count too:** it's how Stremio keeps the ones that
  were played without being added to the library.
- **Only movies and series.** Live TV has no duration, so Stremio never counts
  it as watched. The type for channels is only used by Stremio's own YouTube
  add-on, which stopped getting new videos in 2023. Other types are made up by
  add-ons.
- **YouTube videos come as movies,** from an add-on that says they are, such as
  YouTubio when set up so. They're told by their ids (`yt_id:` and YouTube's
  own), and only for those does the spinner ask YouTube for the channel's name.
- **At each check, it asks when each title changed,** and gets only the ones
  that did. Cinemeta is only asked about those with something new.

Finding what was watched:

- **Stremio only has how things are now,** not a history: for each title, the
  date it was last watched and some counters. So the spinner compares them with
  the ones of the last check, in the state.
- **The first run asks whether to bring what was watched before** (`past`, in
  the state). If so, the first check compares every title with nothing watched;
  if not, it only notes them. The episodes of a series all get the only date
  there is, and what was watched more than once is found once. The answer is in
  the state so that losing that file means starting from now: bringing
  everything again would undo the changes made in Loom.
- **The date only says that something happened.** It's the same for a whole
  series, and it also changes when a title is opened for a moment. The counters
  tell the rest.
- **Marking by hand changes fewer counters than playing.** For a movie, only
  the player sets `flaggedWatched`. For a series, an episode marked by hand
  isn't counted in `timesWatched`. If both things happen between two checks,
  the episodes closest to the current one are taken as the ones played.
- **What's marked by hand is only brought with `marked`,** in the
  configuration, which the first run asks about. It's off by default since
  marking may mean "I saw this years ago", with no way to tell, and marking a
  season makes an entry for each episode. A movie gets the date it was marked.
  An episode gets the time of the check that found it, as Stremio only moves
  the series' date to when the episode came out, if that's later. Marking a
  whole series at once brings nothing: Stremio only counts it in
  `timesWatched`, without marking the episodes.
- **A movie watched again isn't counted by Stremio,** but the time played grows.
  When one is found, the state gets how much that has to be for the next time
  (`again_at`): what was left to play, and then 70% of the duration.
- **An episode watched again is counted, but not which one it was.** It's found
  by the current episode of the series, now and at the last check: Stremio
  moves to the next one when one ends. If it can't be told, it's left out and
  logged.
- **What's watched again says which time it was,** at the end of the entry
  ("Watched for the 2nd time"). Stremio doesn't count them, so the state does
  (`times`), from the 2nd on: what was watched before the first check, or
  marked by hand, counts as once.
- **The watched episodes are a list of bits,** compressed with zlib
  (`flate2`), in the order of the series' episodes. The list comes from
  Cinemeta, and may have grown since: the text has the last episode watched and
  its place, which tell how much the bits moved. Without the list, only the
  last episode played is found, and none marked by hand.

Sending:

- **What was found is saved in the state before being sent** (`pending`), and
  taken out one by one. An entry's id has the date
  (`tt0903747:2:2@2026-12-27T21:40:05Z`), so sending it again replaces it, and
  watching the same episode again makes another.
- **If Cinemeta can't be reached,** a series stays as it was in the state, so
  the next check finds the same. A title that Cinemeta doesn't know is sent
  without a summary, with the name that Stremio has.
- **If YouTube can't be reached,** only its videos wait for the next check, so
  that a network that blocks it doesn't stop the movies and series. A video that
  it doesn't tell about, such as a private one, is sent without the channel.
- **An entry is never updated,** so the changes made in Loom are safe.

### Steam (`spinner-steam`)

`spinner-steam NAME` makes an entry for each day the user played something on
Steam (`played-2026-12-25`), with the time and the achievements of each game.
It works as the [first one](#mastodon-and-pixelfed-spinner-activitypub) in what
isn't said here: the first run, Loom's address, the lock, the files,
`--interval`, `--once`, and what stops it. Its days are the same as the ones of
[ListenBrainz's](#listenbrainz-spinner-listenbrainz): sent 3 hours after
they're over, by a timezone the user chose. The modules:

- `main`: the steps, one after another, with the loop.
- `setup`: the conversation in the terminal, in the first run.
- `config`: the configuration file: the thread, the timezone, the games to
  leave out, Loom's address and token, and Steam's key and profile.
- `state`: how long each game had been played at the last check, what was
  played in each of the last days, and which days are left to send.
- `steam`: Steam's API.
- `playtime`: finding in which days a game was played.
- `knot`: an entry's text, id and link.
- `sync`: sending days to Loom, keeping the state up to date.

`playtime` and `knot` use neither the network nor the disk, so they're tested
with sample games.

Getting the data:

- **Each user has their own API key,** as Steam's terms don't let one be
  shared. The key doesn't tell whose it is, so the profile is asked for too.
- **The key goes in the address of each request,** so errors have the address
  removed, and redirects aren't followed.
- **The total time comes from a method without documentation**
  (`ClientGetLastPlayedTimes`), which Steam's own programs use. It has the
  games in one answer, with when each was last closed. It may change without
  notice.
- **An answer without any games is an error,** tried again later. That method
  gives one for a wrong key too, and noting it in the first check would make
  every game look new later.
- **A `403` only stops the spinner if its page mentions the key.** Any other
  may be only for now.
- **Achievements are asked for when a day is sent,** only for its games, and
  only the ones unlocked in it are used. So they aren't in the state.
- **Steam refuses to tell the achievements of some games:** the ones without
  any (`400`), and others with a `403`, probably for being marked as private.
  Those are sent with only their time. If it fails in another way, the day
  waits, and goes without them after 24 hours.
- **Names are asked for when a day is sent too.** The games played recently
  come first, since they include some that the user doesn't own. A game without
  a name shows its number.

Finding what was played, and when:

- **Steam only has totals,** which grow every 30 minutes while a game is open,
  and when it's closed. So the spinner compares them with the ones of the last
  check.
- **The first check only notes the totals.** A game that shows up later counts
  as new if all of its time fits after that check. Otherwise it's an old one
  that Steam didn't tell about before, and it's only noted.
- **The time is counted back from when the game was closed,** or from the check
  if it's still open, and cut where days end.
- **Time when the game wasn't seen open is skipped.** Steam doesn't count the
  time a computer is suspended, so a game left open overnight would have all of
  its time in the morning. Each check notes which game is open (`seen`), and
  two that see the same one, up to twice the interval apart, mean that it was
  open in between. What doesn't fit there was before the first of them.
- **Without having seen it, it's only counted back.** That's what happens with
  games played offline, or while the spinner is off.

Sending:

- **What was found is saved in the state before being sent,** with the days
  that have something new (`unsent`).
- **A day that gains time is sent again,** replacing the whole entry, as with
  ListenBrainz's late plays. The last 14 days are kept for that. Time for an
  older one is left out, as an entry with only that would replace what it had.
- **The games in `ignore` are left out when a day is sent,** not when they're
  found, so taking one out of the list works for the days still to be sent.
  They don't count for the entry's time either.

## Decisions

### Data

- **Every entry has a thread.** The database enforces it. A new database
  starts with a "Journal" thread, the last thread can't be deleted, and
  deleting a thread either moves its entries to another one or deletes them
  with it.
- **An entry may have a location:** two nullable columns, `latitude` and
  `longitude`, in degrees (WGS 84, as GPS and maps use), both or neither.
  Two numeric columns keep the location queryable on both databases (SeaORM
  maps one field to one column, and SQLite has no point type); in the code,
  `Model::location` gives them as a single `Location`, which can only be
  made inside the map's range (`Location::new`).
- **An entry needs text or an attachment.** Only an entry with neither (or
  only whitespace) is refused, so a photo can be an entry on its own.
- **Entries sent through the API remember where they came from:** `source`
  (the spool's or spinner's name, such as "dayone"), `external_id` (its id
  there) and `source_url` (a link to the original), all empty for entries
  made in Loom. A source has each id once (a unique index on both; entries
  made in Loom don't clash, since NULLs are never equal), which is what
  makes sending an entry again replace it. Editing in the web interface
  keeps them.
- **Dates are stored in UTC.** They are converted to the configured timezone
  only when shown, and that timezone decides which day an entry falls on.
- **SQLite or PostgreSQL.** SeaORM supports both; the database URL chooses.
  The default is a SQLite file in the data directory.

### Web interface

- **Server-rendered HTML, no frontend build.** Pages and fragments are
  rendered by TopCoat; htmx sends forms and swaps the HTML that comes back.
  The only styles are Pico CSS (classless) and Loom's own `loom.css`.
  Scripts are small handlers inline in the HTML (`hx-on`), except for maps
  (see [Maps](#maps)).
- **The theme is chosen per browser.** The settings page saves it in a
  cookie, so a phone can be dark and a laptop light; browsers without one use
  `theme` from the configuration file, which Loom only reads. The server
  sends the page with Pico's `data-theme` already set, so it never shows in
  the wrong colors first. Without the attribute (the "system" theme), Pico
  follows the system.
- **A single binary.** The CSS and JavaScript files are compiled into it, so
  there is nothing to install next to it. They are served with
  `Cache-Control: no-cache`, so a new version's files show on a normal reload.
  In release builds, Loom's version is their `ETag`, so a browser that already
  has them gets a `304` instead of the files. A version may then download
  files that didn't change, but nothing has to be hashed. Debug builds send no
  `ETag`, since their files change while the version doesn't.
- **Panels are popovers.** "New entry" and the entry editor are `popover`
  elements shown as side panels, so they open and close without
  scripts. The image and map viewers are popovers too, in the middle of the
  window.
- **One message can update several places.** When a change affects more than
  one element, the HTML sent carries the parts marked with `hx-swap-oob`,
  each with a CSS selector, and htmx applies each to every element it
  matches: replacing it, adding to it, or removing it. Thread changes work
  this way (see [Live updates](#live-updates)), so no script of Loom's own is
  needed to keep labels and selects in step.
- **Errors become messages.** When an htmx request fails, the error is shown
  as a message next to the element that sent it. Changes that alter much of
  the page (deleting a thread) reload it instead. Saving or deleting an
  entry just closes the editor, since its card changes through the event
  stream, except on "On this day" and the search page, which have no stream
  and reload.
- **The timeline is grouped by month, then by day.** Each month has a header
  (its format is the `month_format` setting); days have none. Instead, each
  card has a column on the left with its day of the month and weekday, in
  fixed formats so the column keeps its width. CSS shows that column only on
  the first (newest) card of each day, so a new entry arriving live on top
  of its day takes the day over from the card below, without the server
  changing that card.
- **The timeline loads in parts, whole months at a time.** A whole journal
  in one page is too much (an imported Day One journal of 16,000 entries
  made 20 MB of HTML), so the page starts with the newest months, enough to
  hold at least 50 entries: from the start (in the configured timezone) of
  the month of the 50th newest entry. At its end, a "Load older knots"
  button asks for the next part (`/older?before=...`, the start of the
  oldest month shown, plus the shown thread), which replaces it, ending
  with another button while older entries remain. htmx clicks it as soon as
  it scrolls into view (`revealed`); it stays a button for when that
  doesn't happen. A month is never split between parts, so a part is just
  added at the end, with nothing to merge.
- **The journal has tabs, each its own page:** "Current" (`/`, the
  timeline) and "On this day" (`/on-this-day`). Switching is a plain link,
  so a tab can be reloaded or bookmarked. Both pages share the same panels
  and viewers, so cards work the same on either.
- **A journal page can show only one thread.** A select in the top bar, left
  of "Settings", picks it ("All threads", or one of them), and picking reloads
  the page with the thread in the query (`?thread=3`), so a filtered page
  can be reloaded or bookmarked, and each browser tab filters on its own.
  The tab links keep it. An unknown thread (such as a deleted one, from an old bookmark) is
  "not found". While filtering, "New entry" starts with that thread chosen,
  and an empty thread has its own message instead of the empty tapestry's.
  The select is named like the other thread selects, so the thread events
  keep its options up to date too. The top bar belongs to the layout, so
  the journal pages mark themselves (`with(JournalPage)`, which the layout
  can read like the page's title) and the layout draws the select for them.
- **A card says where its entry came from,** after its time: "14:30, via
  Mastodon". The name is the one typed for the spinner in the settings page
  (also after it's revoked), or, for a spool, one built into Loom, since
  spools aren't added there; an unknown source shows as it was sent. It
  links to the original if the entry has a `source_url` that is a web
  address. Entries made in Loom only show their time.
- **"On this day" shows today's day and month in earlier years,** one heading
  per year, with the year and how long ago it was, from the oldest entry's year. The
  years go from newest to oldest, like the timeline, but the entries inside each one
  go from oldest to newest, so the day reads as it happened. Since
  dates are stored in UTC, each year's day is turned into its start and end
  in the configured timezone, and the entries inside any of those ranges are
  loaded, which works the same on SQLite and PostgreSQL. A February 29 only
  matches February 29.
- **The search is a journal page too** (`/search?q=...`), opened by the box
  in the top bar, with how many entries it found above their cards. No tab
  is marked as the current one. Searching keeps the shown thread, and
  picking a thread keeps the words. Without any words, it goes to the
  timeline, so emptying the box and sending it clears the search (but not
  the thread filter). What it finds loads in parts like the timeline, with the same button, which sends the words along to `/older`;
  each part searches again, so nothing is kept between requests. The words
  stay out of the logs, and the box has `autocomplete="off"`, so the browser
  doesn't save them with other forms' texts; being in the address, they're
  still in its history.
- **The search compares the text in Loom, not in the database.** An entry
  is found if its Markdown has all the words, in any order, each maybe only
  a part of a longer one, ignoring case and accents (`plain`, in
  `db/entry.rs`). SQLite's `LIKE` only ignores case for the letters from A
  to Z, and never accents; full-text indexes only find whole words or their
  beginnings, and SQLite and PostgreSQL each have their own kind. So every
  search reads the text of all entries (or of the shown thread's), which
  takes about a third of a second with 24,000 of them. Letters such as `ø`
  aren't accented ones for Unicode, so "o" doesn't find them.

### Live updates

The "Current" page keeps a server-sent events stream open (`/events`), so
changes show in every open tab without reloading. "On this day" has none:
new entries never belong to an earlier year, and thread changes show there
after a reload. The events are:

| Event            | Carries                                                           | Effect on the page                                                                                  |
| ---------------- | ----------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| `new-entry`      | an entry's card, inside its day and month; its id is the event id | placed where it belongs in the timeline (see below)                                                 |
| `entry-changed`  | the same, for an edited entry; no id                              | the old card is removed and the new one placed again, like a new entry                              |
| `entry-deleted`  | the card's removal                                                | removes the card                                                                                    |
| `thread-added`   | the thread's option                                               | added at the end of every thread select                                                             |
| `thread-changed` | the thread's label and name                                       | replaces every label of the thread, and the text of its options                                     |
| `thread-deleted` | removals, and maybe another label                                 | removes its options; replaces its labels with the thread its entries moved to, or removes its cards |

The removals and the thread events' content are marked for out-of-band swaps (see
[Web interface](#web-interface)), and every tab gets them, including the one
that made the change. Some details:

- **The thread selects** are the "New entry" panel's, the entry editor's,
  and the thread filter. The settings page has no stream, so its lists only
  show changes made in other tabs after a reload. A renamed option stays the
  same element, so a select keeps its choice. A new option is sent inside a
  `<datalist>`, since inside a `<select>` it would arrive selected.
- **Removed cards** are found by their id (`entry-42`), or, when a thread
  is deleted, by their thread's label. Days and months left without cards
  are hidden by CSS. Deleting the last entry leaves the timeline blank: the
  empty tapestry's message only comes back after a reload.
- **An edited entry is placed again,** since its date may have changed:
  `placeEntry` removes the card with the same id before placing the new
  one, so an edit and a new entry go through the same path.

The event ids are entry ids. The page opens the stream after the highest id
of all entries (not the newest date: an entry may be dated before others
saved earlier, as imported ones are; and not the highest shown, since that
one may be in a part not loaded yet). When the stream reconnects, the browser
sends the last id it got, and Loom sends the entries it missed. Edits,
deletions and the thread events have no id, so those made while a tab is
disconnected only show after a reload.

**New entries are placed by the page.** An entry isn't always the newest:
a photo can date it earlier (see [Attachments](#attachments)), and
reconnecting brings several at once. So Loom sends every entry the same
way, its card inside its day inside its month, and `placeEntry` in
`loom.js` finds its place:

- Months, days and cards have ids built from their data, the same in every
  render: `month-2026-08`, `day-2026-08-02` (in the configured timezone),
  `entry-42`.
- If the entry's day is on the page, the card goes before the first card in
  it with an earlier or the same time; else, if its month is, the day goes
  before the first earlier day; else, the month goes before the first
  earlier month. Each falls back to the end (for a month, before the
  button loading older months).
- While older months remain to load, an entry dated before the oldest
  month loaded isn't placed: it comes with its month when that loads
  (placing it now would show it twice then). An edited entry moved there
  only loses its old card.
- Everything compares as text: ISO dates in the ids, and the cards' times
  (`<time datetime>`), always in UTC and in the same format.
- Entries saved at the same time are listed by id, newest first, both by
  Loom and by `placeEntry`.
- htmx calls `placeEntry` after a short delay, so a few entries may arrive
  meanwhile: the hidden element receiving them appends, and `placeEntry`
  takes them all out, then places them in order, having htmx set up what it
  moves.

Loom works this out in the browser rather than on the server, which would
need to know what each page shows: the page has the answer at hand.

A page showing only one thread opens the stream with that thread
(`/events?thread=3`), and Loom skips the other threads' entries, both the
missed and the new ones; thread events go through as usual. An entry
edited into another thread is sent as its card's removal instead, and one
edited into the shown thread arrives as a card. Some changes only show on
a filtered page after a reload: entries moved into the shown thread by deleting
another one don't appear, and if the shown thread itself is deleted, the
filter falls back to "All threads" while the cards stay.

Inside Loom, the routes that change something, in the web interface or the
API, send an update on a broadcast channel (`updates::Updates`, created in
`main.rs` and given to both routers), and each open stream turns it into
events. Only the newest few updates wait for a slow stream, so a tab open
during a big import misses some, and shows them after a reload.

### API

- **Its own listener** (`--api-addr`, default `127.0.0.1:8081`), away from
  the web interface, so it can stay on an internal address. It's a second
  TopCoat router, rooted at the `api` module, served next to the web
  interface's. Its paths start at `/v1`: the listener serves nothing else,
  so there is no `/api` prefix.
- **Spools log in with the account,** using HTTP Basic auth: a spool runs
  once, so a token made for one run would be more work than it saves.
  Checking the password with Argon2 is
  slow on purpose, and a spool sends thousands of requests, so once the
  credentials match, Loom only compares the header's SHA-256 with theirs.
- **Each spinner has its own token** (`Authorization: Bearer ...`), so one
  can be revoked without touching the others or the account. The `spinners`
  table keeps its name, its `source`, and the token's SHA-256, never the
  token: tokens are long and random, so they need no slow hash like the
  password's. It's looked up on every request, so revoking works right away;
  a revoked spinner keeps its row, without a hash, for its name.
- **Spinners are managed in the settings page** (`/settings`). A token is
  shown once, in the answer that makes it: 32 random bytes in hex, after
  `loom_sp_`. A spinner's `source` is made from its name when it's added
  ("My Pixelfed" is `my-pixelfed`) and never changes. One already used is
  refused, by another spinner or by existing entries, so a spinner can't
  replace a spool's.
- **"Last seen"** is when a spinner last used the API, updated at most once a
  minute, so a big import doesn't write it on every request.
- **A spinner may only touch its own `source`'s entries;** any other is a
  `403`. A layer over `/v1/entries/{source}` checks it, so every route under
  it is covered. The account may use any source, as spools have no row in
  `spinners` (which is why `entries.source` isn't a foreign key to it).
- **JSON in and out,** errors included (`{ "error": ... }`), even those
  TopCoat itself gives, like a `413`. A field that makes no sense is a
  `422`, naming it (`"field"`).
- **The routes are in [API.md](API.md),** with their fields and errors, for
  whoever writes a spinner. Here is only why they are that way. A change to a
  route has to go there too.
- **An entry is known by its source and its id there,** both in the path,
  so `DELETE` needs no body, and a token can later be checked against the
  source. Replacing keeps Loom's id, and replaces everything else, the
  attachments included, like the editor does.
- **Threads are named, not numbered:** an entry gives its thread's name,
  matched like the interface matches names (ignoring case and surrounding
  spaces), and a missing one is created, with the color the interface
  offers for new threads.

### Security

- **Logging in is required for everything** except the login page and the
  static files; on the API, for every route (see [API](#api)). Sessions are kept in memory, so restarting Loom logs everyone
  out. The session cookie is `__Host-`, `Secure`, `HttpOnly` and
  `SameSite=Lax`.
- **Entries are Markdown, rendered on the server** (`markdown`). Raw HTML in
  an entry is shown as text, links only keep `http:`, `https:` and `mailto:`
  addresses, and images become links. This is the only place where HTML that
  TopCoat doesn't escape enters the page. Every line break is kept (as
  `<br>`), unlike CommonMark, which joins a paragraph's lines: in a journal
  a break is meant, as in a list typed line by line or a Wordle result.
- **Bare web addresses become links** (`https://example.com` in the text, as
  other journals write them, such as Day One). CommonMark only links them in
  angle brackets and pulldown-cmark has no option for it, so `markdown`
  finds them in the text itself: from `http://` or `https://` to the first
  space, leaving out the sentence's punctuation after them and a closing
  parenthesis they didn't open, like GitHub. Not in code, nor inside a
  link. Only those two schemes: `www.` alone and bare email addresses stay
  text.
- **Attached files can't run as Loom.** Anything can be uploaded, including
  HTML and SVG, which can contain scripts. Every file is served with
  `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`,
  and only common image formats (AVIF, GIF, JPEG, PNG, WebP) are shown in the
  browser; everything else, SVG included, is downloaded.

### Attachments

- **Files are named by the SHA-256 of their content**, under
  `attachments/ab/cd/<sha256>` in the data directory. The same content is
  stored once, however many times it's attached, and a file never changes once
  written. A file is written (to a temporary name, then renamed) before its
  rows, so a row never points to a missing file.
- **Two tables:** `files` (one row per stored file, keyed by its hash, with
  its content type and size) and `attachments` (one row per file attached to
  an entry, with the name it was uploaded with). Deleting an entry deletes its
  attachments.
- **Files are uploaded as soon as they're picked** in a panel, before the
  entry is saved. The answer is a row for the panel's list, holding the new
  attachment's id; saving the entry sends the ids, and Loom attaches them.
  The API works the same way: upload, then send the entry. The steps of
  adding a file are shared (`upload`).
- **The largest file is an option,** in megabytes. The first of these that is
  set counts: `--bead-limit`, `LOOM_BEAD_LIMIT`, `limit` in the
  configuration's `[beads]`, and 30. Clap only knows the first two, so the
  option has no default there, and its help says where the value comes from.
- **An upload over the limit** gets a `413` right away, but Loom still reads
  the rest of it: closing the connection on a client that is still sending
  often loses the answer.
- **On a card,** images are shown as thumbnails (see below), and other files
  as rows with their names.
  Clicking a thumbnail shows the image in a viewer over the page (a single
  popover shared by all cards, filled by a small handler on the thumbnail's
  link); with a modifier key, or without JavaScript, the link opens the image
  in a new tab instead. Map files (GPX, KML and KMZ) come first, as rows
  with a globe before their names, and open the map viewer the same way (see
  [Maps](#maps)).
  Videos and audio get the browser's own player, above the row with their
  name, and only their start is loaded until they're played. The browser
  may not know a format (such as an iPhone's), so the row stays, to download
  the file.
  Other files open in a new tab, which downloads them.
- **A part of a file can be asked for** (HTTP's `Range`), as browsers do to
  play video and audio: to skip ahead, and Safari to play them at all. Only
  that part is read from the disk. Only one part at a time: asking for
  several, which browsers don't, gets the whole file. There's no tag to
  check that the file is still the same (`If-Range`), since an attachment
  never changes.
- **Images get thumbnails** (`thumbnail`, with the `image` crate), so a page
  doesn't load every photo in full. JPEG, PNG and WebP images are read:
  - turned upright first, since phones often store a photo's rotation apart,
    in its EXIF data;
  - with the shortest side scaled down to 256 pixels (sharp on screens with
    three pixels per CSS pixel; the tiles crop the rest), smaller images
    keeping their size;
  - kept with the image's color profile, so the colors stay the same;
  - saved as JPEG, or as PNG when some pixel is transparent.

  GIF (whose animation a thumbnail would freeze) and AVIF (which `image`
  only decodes through a C library) get none, and their tiles show the
  image itself.
- **Thumbnails are files too,** in a tree of their own laid out like the
  attached files, named after their image's hash with an extension for
  their type: `thumbnails/ab/cd/<sha256>.jpg` (or `.png`). Identical images
  share one, no table is needed, and the tree can be deleted at any time:
  thumbnails are made again when needed. One is made when an image is
  uploaded, before the answer, so the card has it right away; a failure
  there is logged, and the upload still succeeds.
- **Tiles load `/attachments/{id}/thumbnail`,** which sends the stored
  thumbnail, makes a missing one (an image uploaded before thumbnails
  existed, or a failure on upload), or sends the image itself when there
  can be none. The viewer and the link show the image itself.
- **Photos can date and place a new entry.** In the "New entry" panel, an
  uploaded image whose EXIF data (read by `photo`, with the `kamadak-exif`
  crate, from JPEG, PNG, WebP, HEIC and AVIF files) says when or where it
  was taken gets a question under its row: whether to use that for the
  entry. The panel's uploads ask for it (`/attachments?ask=photo`); the
  entry editor's don't, since it can change the date already.
  - Time and place come together: when a photo has both, they are used, or
    removed, together.
  - "Use" adds a read-only row to the form, with hidden `date` and
    `location` fields; it waits in a `<template>` under the question until
    then, so its fields aren't sent before. Another photo's "Use" replaces
    it.
  - The photo's time has no timezone of its own unless the camera saved its
    offset (most recent phones do); without one, it's taken as the
    configured timezone's.
  - Values that make no sense (a latitude past the poles, a 13th month)
    are left out, as is anything from a file that can't be read.
  - The API's answer to an upload has the photo's place, for a program to
    send it with the entry if it wants. The email spinner does.
- **Unused files are removed at startup.** Removing an attachment, or deleting
  an entry or thread, only deletes rows. When Loom starts, a sweep deletes
  uploads left without an entry for over 24 hours, then the files no
  attachment uses: their rows first, then the files on disk, with their
  thumbnails. Files on disk without a row (left by a crash during an upload)
  aren't checked yet.
- **Uploads and sweeps are kept apart** by a read-write lock in `storage`:
  uploads (and making a missing thumbnail) take the shared side (they can
  run together, although they write), a sweep takes the exclusive side. Otherwise a sweep could remove a file that
  an upload had just found already stored, before the upload added its rows.

### Maps

- **Leaflet draws the maps,** on OpenStreetMap's tiles. It's vendored like
  htmx, and Loom's own `map.js` builds on it.
- **One map, in a popover shared by all cards** (`#map-viewer`). It's created
  the first time the popover opens (a map created while hidden would measure
  0x0), and reused after that, cleared each time.
- **An entry's location** shows as a globe after its card's thread label. A
  plain click shows the spot in the map viewer, close up; with a modifier
  key, the link opens it on OpenStreetMap's site, which is its address.
- **A location can't be typed,** only removed: the edit panel shows it
  read-only, with a button that removes it. Locations come from elsewhere
  (photos, see [Attachments](#attachments), and the API): picking one on a map
  would first need finding the place, and OpenStreetMap's search (Nominatim) is
  weak for many places, and would send what's typed to an outside server. The
  form is still checked when saved, since it can be changed in the browser.
- **GPX and KML files are read in the browser.** `map.js` fetches the
  attachment, parses it with `DOMParser`, and tells the format by the root
  element (not the file's name):
  - GPX: track segments and routes become lines, and waypoints circles.
  - KML: points become circles, lines and Google's recorded tracks
    (`gx:Track`) lines, and polygons lightly filled areas, with their holes.
    Shapes inside a `MultiGeometry` are found like any other. KML's
    coordinates are longitude first, so they're swapped. Its styles (colors,
    icons) are ignored.

  The view is then fitted to everything drawn. Loom itself doesn't parse
  either format, so it needs no Rust dependency for them.
- **KMZ files are unpacked by Loom.** A KMZ is a ZIP archive holding a KML
  file (usually `doc.kml`), sometimes with the images it uses. Browsers
  can't unzip without a library, so Loom sends the first KML file in the
  archive (the one Google Earth opens) from `/attachments/{id}/kml`, and
  the map gets plain KML, like any other. The attachment itself stays a
  KMZ, so downloading it gives back the file that was attached. The card's
  link carries what the map loads in `data-map`: the file itself, or that
  address.
- **Loom extracts only the KML file it needs** (`kmz`, with the `zip`
  crate), stored as is or compressed with DEFLATE, the only method KMZ files
  use. The crate's other methods, and encryption, are left out, since each
  brings more dependencies. The extracted KML may be up to 50 MB (counted
  while inflating, since an archive's sizes can't be trusted), so a small
  archive can't fill the memory. Other KML files in the archive, which the
  first one may load with a `NetworkLink`, are not followed yet.
- **Map files are recognized by name or type:** a `.gpx`, `.kml` or `.kmz`
  extension, or `application/gpx+xml`, `application/vnd.google-earth.kml+xml`
  or `application/vnd.google-earth.kmz`. Browsers rarely know these types,
  and send the files as `application/octet-stream`. It's decided when the
  card is drawn, so nothing about it is stored.
- **OpenStreetMap's tile servers** are free under a usage policy: the
  attribution is shown on the map, and a personal journal is light use.
  Opening a map loads tiles from them, which tells them roughly what area is
  being looked at; nothing is loaded until a map is opened. Another tile
  provider, or a self-hosted one, is a single address in `map.js`.

### Export and import

`loom export FILE` saves everything to a ZIP file: `loom.json` (the threads,
entries and spinners), `loom.toml`, the attached files, laid out as in the
data directory, and each spinner's configuration and state
(`spinners/<name>/config.toml` and `state.toml`).

- **It doesn't depend on the database,** unlike a copy of the data directory:
  it can go from SQLite to PostgreSQL, or to a Loom whose tables changed.
- **The spinners' tokens go on working after an import,** since `loom.json`
  has their hashes, and the spinners' configurations the tokens themselves.
  Leaving the spinners out would be worse than making new tokens: a new
  spinner can't take the source of existing entries.
- **The spinners' states are saved too.** Without its state, the one for
  Mastodon would bring the whole account again, over what was edited in Loom,
  and the one for ListenBrainz would start from yesterday, leaving days out.
- **Only the spinners on the same computer are saved.** Loom reads their files
  from where they keep them, which `loom-client` decides, so both have to
  agree.
- **Loom and the spinners may be running.** The states are read first, and
  then the database, in one transaction: an entry sent in between is only sent
  again. Attached files never change, and only a start of Loom removes them.
- **The file's name always ends with `.zip`,** which is added if it's missing:
  without it, the system may open the file with the wrong program.
- **The file is private.** It has the spinners' tokens and passwords for other
  services as they are, so only the user can read it, and what's unzipped from
  it.
- **The attached files aren't compressed,** since most are photos and videos,
  which already are. One missing from the disk is reported and left out, and
  the command then exits with `2`.
- **Ids are saved,** and an import keeps them. Browsers keep attached
  files for good by their address, which has the id, so new ids would show the
  wrong ones.
- **`version` in `loom.json`** is the format's, not Loom's.
- **Thumbnails are left out,** since Loom makes them again, and so are uploads
  whose entry wasn't saved.

`loom import FILE` loads that file:

- **Only into a new Loom:** none of the configuration files in the export may
  exist, and the database may only have the thread it starts with. Merging two
  journals would need deciding what to do about every clash. All of this is
  checked before anything is changed.
- **All or nothing.** The configuration files are written while the database's
  transaction is still open, and removed again if anything fails. Attached
  files are stored before, and stay after a failure: without rows they are
  harmless, and the next try uses them.
- **Attached files are checked against their hash.** One that is damaged or
  missing is reported and left out, but its entry isn't, and the command then
  exits with `2`.
- **What names files on disk is checked,** the hashes and the spinners' names,
  so that a ZIP file from somewhere else can't write outside Loom's
  directories.
- **PostgreSQL has to be told where the ids go on from,** after rows that
  brought their own. SQLite knows by itself.

### Files

Loom follows the XDG Base Directory specification:

- Configuration: `$XDG_CONFIG_HOME/loom/loom.toml` (`~/.config/loom/loom.toml`).
- Data, including the SQLite database, the attached files (`attachments/`)
  and their thumbnails (`thumbnails/`): `$XDG_DATA_HOME/loom/`
  (`~/.local/share/loom/`).

Spinners have their own, by name:

- Configuration: `$XDG_CONFIG_HOME/loom/spinners/<name>.toml`, readable only
  by the user, since it holds both tokens.
- State: `$XDG_STATE_HOME/loom/spinners/<name>/`
  (`~/.local/state/loom/spinners/<name>/`), with `state.toml` and the lock.
