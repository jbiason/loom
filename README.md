# Loom

Loom is a personal journal. Each entry is a *knot* tied on a *thread*, and
together they make your *tapestry*. Besides the knots you tie yourself, it
takes knots from other sources: small programs called *spinners* pull your
content from places like Mastodon and push it into Loom, so your history is
woven together from all of them.

It's a web application for a single person, which you run yourself. Your
journal stays on your computer, behind a login.

<img src="docs/screenshot.png" width="700" alt="Loom's timeline: knots under December 2026, each with its day, text and thread, two of them with a photo and one from Mastodon">

> **Status:** in development, before the first release. It works, but until
> then an update may change the database in a way that means starting over
> with an empty one. Before updating, [export your journal](#your-data), so
> that you can import it into the new version, and keep the originals of what
> you import.

## What it does

- **Knots** are written in Markdown, and shown from the newest, by month and
  day. "On this day" shows the ones from the same day in other years.
- **Threads** group the knots, each with its name and color. You can look at
  one at a time.
- **Beads** are files attached to a knot. Photos, videos and audio show in
  the page, and recorded tracks (GPX, KML and KMZ) on a map; any other file
  can be downloaded.
- **Places and dates** can come from a photo: Loom offers to use the ones in
  it.
- **Spinners** keep bringing your new posts from Mastodon and Pixelfed, the
  emails you send to yourself, the songs you play and love, from
  ListenBrainz, the movies and episodes you watch in Stremio, and the games
  you play on Steam.
- **Spools** import an archive from another application once. There is one for
  Day One, and one for the songs you played before, from ListenBrainz.
- **An API** lets you [write your own spinners](#writing-your-own-spinner), in
  any language.

A way to show your tapestry to others is planned.

## Building

You need Rust 1.99 or newer, and a C compiler, for a few of the libraries.

```sh
cargo build --release
```

This makes eight programs in `target/release/`: `loom` itself,
`spinner-activitypub`, `spinner-email`, `spinner-listenbrainz`,
`spinner-steam`, `spinner-stremio`, `spool-dayone` and `spool-listenbrainz`.
The examples below use their names alone, as if they were in your `PATH`.

## Getting started

Run `loom` in a terminal. The first time, it asks for a username, a password
and your timezone. Then open <http://127.0.0.1:8080>, log in, and press `N`
to tie your first knot; `Ctrl+Enter` saves it.

**From another computer or a phone,** Loom needs HTTPS, since browsers only
keep its login on a secure connection. Loom doesn't do HTTPS by itself, so put
a reverse proxy, such as Caddy or nginx, in front of it. By default, nginx
refuses files over 1 MB: raise its `client_max_body_size`.

## Bringing your posts from Mastodon or Pixelfed

1. In Loom, go to **Settings**, add a spinner with a name such as "Mastodon",
   and copy the token. It's shown only once.
2. Run the spinner, with a name for the account:

   ```sh
   spinner-activitypub mastodon
   ```

   The first time, it asks for the token, your server, the thread to put the
   posts in, and where to start: the whole account, one of your posts, or only
   new ones. It also gives you an address to open in the browser, to allow it
   to read your account.
3. Leave it running. Every 15 minutes, it looks for new posts, and for edits
   to the latest ones. When started again, it goes on from where it stopped.
   To check more or less often, set `interval`, in minutes, in the spinner's
   configuration, or use `--interval 30`.

For another account, add another spinner in Loom, and run a second one with
another name (`spinner-activitypub pixelfed`).

Boosts and direct messages are never brought, and replies to other people
only with `replies = true` in the spinner's configuration.

## Tying knots by email

Send an email to yourself, and it becomes a knot: the subject is its heading,
and the attached files its beads. The spinner reads your own mailbox, so you
don't need another address. You can write Markdown in the email.

1. In Loom, go to **Settings**, add a spinner named "Email", and copy the
   token. It's shown only once.
2. Run the spinner, with a name for the mailbox:

   ```sh
   spinner-email personal
   ```

   The first time, it asks for the token, how to log in to your mail server,
   whose emails to accept, whether to archive them, how often to check, and
   your first filter, which tells which emails go to which thread.
3. Leave it running. When started again, it goes on from where it stopped.
   To change how often it checks, set `interval`, in minutes, in its
   configuration, or use `--interval 10`.

**A filter has a thread, and a keyword, a folder, or both.** One filter with the
keyword `travels` works in both of these ways, and you choose one each time you
write:

- send the email to `you+travels@example.com`, if your mail service takes a `+`
  in the address;
- or put `@travels` anywhere in the subject. It's left out of the heading.

Upper and lower case don't matter. If an email has two keywords, the one in the
address wins. Keywords only count in the inbox: if your mail service moves the
emails with a `+` to a folder by itself, add a filter for that folder.

With a folder, every email in it goes to the thread, whether you or a rule of
your mail service put it there. A filter for the folder `INBOX` takes the
emails there that have none of your keywords.

These commands also work while the spinner is running. It follows the changes
at its next check:

```sh
spinner-email personal filter add --thread "My Travels" --keyword travels
spinner-email personal filter add --thread Work --folder Work --since 2026-06-01
spinner-email personal filter list
spinner-email personal filter test
spinner-email personal filter remove travels
spinner-email personal sender add me@work.example
```

A new folder brings the emails already in it, unless you limit that with
`--since`, with a day or `now`. `filter test` shows where your latest emails
would go, without sending any.

**Only emails from the senders you accept are brought,** in folders too, so
others can't write in your journal by finding out the address. Someone could
still forge your address, though most mail services put those emails in the
spam folder.

**Your mailbox isn't changed,** and emails aren't marked as read, unless you ask
for them to be archived. The ones in the inbox then move to the archive once
Loom has them. The ones in a filter's folder always stay there.

Each email is brought once, so the changes you make to its knot are safe. To
bring older ones, or some of them again, use `--from` with the first day:
`spinner-email personal --from 2026-12-01`. It asks before replacing knots. It
doesn't look in the archive: move an email back to the inbox first.

The mail server needs IMAP, with a password:

- **Proton Mail** needs [Bridge](https://proton.me/support/bridge-for-linux),
  which comes with the paid plans. Use the server, port, username and password
  that Bridge shows, not your account's. The system doesn't trust Bridge's
  certificate, so the spinner shows it and asks you.
- **Gmail** needs an
  [app password](https://support.google.com/accounts/answer/185833).
- **Outlook.com** doesn't work, since it doesn't take passwords for IMAP
  anymore.

## Bringing your music from ListenBrainz

[ListenBrainz](https://listenbrainz.org) is a free service that keeps track of
the music you listen to. Its spinner ties up to two knots a day: one with the
songs you played, and one with the songs you loved.

1. In Loom, go to **Settings**, add a spinner named "ListenBrainz", and copy
   the token. It's shown only once. With another name, days that you also
   [import](#importing-the-songs-you-played-before) would show twice.
2. Copy your token from
   [ListenBrainz's settings](https://listenbrainz.org/settings/) too.
3. Run the spinner, with a name for the account:

   ```sh
   spinner-listenbrainz listenbrainz
   ```

   The first time, it asks for both tokens, the timezone that tells when a day
   ends, whether to bring the songs played, the loved ones or both, and the
   thread to put them in.
4. Leave it running. It starts with yesterday's songs, and brings each day 3
   hours after it's over. When started again, it brings the days it missed.
   It looks for a day to bring every hour. To change that, set `interval`, in
   minutes, in its configuration, or use `--interval 30`.

Plays and loved songs can reach ListenBrainz late. The spinner then sends that
day again, which undoes the changes you made to its knot in Loom. For plays, it
only looks at the last 14 days.

The same song played twice within 30 seconds counts once, since it's usually
one play that reached ListenBrainz by two ways, such as your browser and
Last.fm.

To bring days from before the first run, use `--from` with the first one:
`spinner-listenbrainz listenbrainz --from 2026-12-01`. It's meant for some
weeks, not years: ListenBrainz asks programs not to read long histories this
way. For those, import its export, as below.

**What you send to ListenBrainz is public,** with your username. The knots in
Loom stay private. ListenBrainz is open source, so you can also run your own:
the spinner asks which one you use.

**If your music goes to Last.fm,** ListenBrainz can get it from there: connect
Last.fm in its settings. You don't need Last.fm Pro or an API key. New plays
arrive by themselves, though a few that your phone sends late may be missed.
Loved songs don't: import them again in the same settings, from time to time.
On a ListenBrainz of your own, this needs a Last.fm API key.

### Importing the songs you played before

1. If you want the spinner too, add it in Loom's settings first, named
   "ListenBrainz". A day that both of them bring is then one knot, not two.
   After the import, Loom doesn't take that name for a new spinner anymore.
2. In ListenBrainz's settings, export your data, and unzip the file into a
   folder of its own.
3. With Loom running, import the folder:

   ```sh
   spool-listenbrainz --user YOUR_USERNAME path/to/folder
   ```

   It asks for your Loom password, and for the thread to put the songs in,
   unless you give it with `--thread Music`.

The knots are the same ones the spinner ties, one per day. To try a few days
first, use `--from 2013-09-01 --until 2013-09-30`. Importing a day again
replaces its knot, which also undoes the changes you made to it in Loom.

The last day in the export is left out, since it may not have been over. Make
the export right before you start the spinner, or start it with `--from` and
that day, so that none is missing. Loved songs aren't imported: the export
doesn't have their names.

## Bringing what you watch in Stremio

Each movie or episode you watch in [Stremio](https://www.stremio.com) becomes a
knot, with its title and a summary, in English. You need a Stremio account, and
to be logged in to it where you watch.

1. In Loom, go to **Settings**, add a spinner named "Stremio", and copy the
   token. It's shown only once.
2. Run the spinner, with a name for the account:

   ```sh
   spinner-stremio stremio
   ```

   The first time, it asks for the token, the thread to put the knots in, and
   whether to bring what you already watched and what you mark by hand. It also
   gives you an address to open in the browser, to log in to Stremio.
3. Leave it running. When started again, it brings what you watched while it
   was off. It checks every 15 minutes. To change that, set `interval`, in
   minutes, in its configuration, or use `--interval 30`.

**What you already watched comes without its history,** since Stremio doesn't
keep one: each movie and episode gets one knot, even if you watched it more than
once, and all the episodes of a series get the date you last watched it.

**Something counts as watched after 70% of it,** as in Stremio. Live channels,
YouTube channels and what you play in another player aren't brought.

**What you mark as watched by hand** isn't brought either, unless you say so in
the first run, or set `marked = true` in the configuration and start the spinner
again. It then brings what you mark from that point on, with the date you marked
it. Marking a season ties a knot for each episode, but marking a whole series at
once ties none, since Stremio doesn't mark its episodes then.

Watching something again ties another knot, which ends with "(Watched for the
2nd time)", or the 3rd, and so on. What you watched before the first run counts
as once, since Stremio doesn't tell how many times it was. Each knot is sent
once, so the changes you make to it are safe.

**Leave the spinner running if you can.** Stremio only tells when you last
watched a series, not each episode. If you watch several while the spinner is
off, they all get the date of the last one, and some that you watched again may
be missed.

The login in the spinner's configuration opens your whole Stremio account, so
keep that file to yourself. The spinner only reads from it. If Stremio stops
taking the login, use `spinner-stremio stremio --login` to get another one.

## Bringing the games you play on Steam

Each day you play something on [Steam](https://store.steampowered.com) becomes
a knot, with the games, how long you played each one, and the achievements you
unlocked, in English.

You need:

- **The Steam mobile app,** with Steam Guard on. Steam asks for it to create an
  API key.
- **An API key of your own,** from [Steam's page for
  them](https://steamcommunity.com/dev/apikey). It asks for a domain, which can
  be `localhost`. Steam may refuse to give a key to an account that never
  bought anything.

Then:

1. In Loom, go to **Settings**, add a spinner named "Steam", and copy the
   token. It's shown only once.
2. Run the spinner, with a name for the account:

   ```sh
   spinner-steam steam
   ```

   The first time, it asks for the token, your API key, your Steam profile, the
   timezone that tells when a day ends, and the thread to put the knots in. It
   also shows the games you played in the last two weeks, and asks which ones
   to leave out.
3. Leave it running. It counts what you play from then on, and brings each day
   3 hours after it's over. It checks every 15 minutes. To change that, set
   `interval`, in minutes, in its configuration, or use `--interval 30`.

**Leave the spinner running if you can.** Steam only tells how long you played
each game in total, and when you last closed it, so the spinner finds the rest
by checking often. What you play while it's off, or offline, still counts, but
may end up in the wrong day.

**To leave a game out later,** add its number to `ignore` in the configuration,
such as `ignore = [1145360]`, and start the spinner again. The number is in the
address of the game's page in the store. Knots already in Loom stay as they
are.

**A day can change after it's sent,** such as when you close a game at 4 in the
morning. The spinner then sends that day again, which undoes the changes you
made to its knot in Loom. It only does that for the last 14 days.

A game without achievements in its knot may not have any on Steam, or may be
marked as private in your library: Steam then only tells how long you played
it. To keep it out of Loom, use `ignore`. Games that you added to Steam from
elsewhere aren't brought.

The API key is in the spinner's configuration, so keep that file to yourself.
If Steam stops taking it, put a new one there.

Loom isn't affiliated with Valve or Steam.

## Importing from Day One

1. In Day One, export the journal as JSON, and unzip the file.
2. With Loom running, import the journal's JSON file. Keep it where it is,
   next to the folders with its photos and videos:

   ```sh
   spool-dayone --user YOUR_USERNAME path/to/Journal.json
   ```

   It asks for your Loom password, and for the thread to put the entries in,
   unless you give it with `--thread Travels`.

Importing it again replaces the entries, instead of adding them twice. That
also undoes the changes you made to them in Loom.

## Writing your own spinner

Any program that can make HTTP requests can tie knots, in any language. Add a
spinner in Loom's **Settings**, with a name such as "My spinner", and send a
knot with its token:

```sh
curl -X PUT http://127.0.0.1:8081/v1/entries/my-spinner/hello \
  -H "Authorization: Bearer loom_sp_..." \
  -H "Content-Type: application/json" \
  -d '{
    "occurred_at": "2026-12-27T21:40:00Z",
    "thread": "Experiments",
    "content": "Hello from **my spinner**"
  }'
```

`hello` is an id that you choose. Sending the same one again replaces the knot.

[API.md](API.md) has the rest: attaching photos and other files, changing and
deleting knots, a whole program as an example, and advice for a spinner that
keeps running.

## Settings

Each program lists its options with `--help`. The ones for `loom`:

| Option           | Environment variable | Default                             |
| ---------------- | -------------------- | ----------------------------------- |
| `--server-addr`  | `LOOM_SERVER_ADDR`   | `127.0.0.1:8080`                    |
| `--api-addr`     | `LOOM_API_ADDR`      | `127.0.0.1:8081`                    |
| `--bead-limit`   | `LOOM_BEAD_LIMIT`    | `30`, in megabytes                  |
| `--database-url` | `LOOM_DATABASE_URL`  | A SQLite file in the data directory |

`--api-addr` is where spinners and spools connect. They read `LOOM_API_ADDR`
too, so setting it once is enough for all of them. `--database-url` also takes
a PostgreSQL address.

The rest is in `~/.config/loom/loom.toml`, which the first run creates. Loom
reads it when it starts:

```toml
[display]
timezone = "America/Sao_Paulo"
month_format = "%B %Y"
time_format = "%H:%M"
theme = "system"

[beads]
limit = 30
```

The two formats use the codes of
[`strftime`](https://docs.rs/chrono/latest/chrono/format/strftime/index.html).

`theme` is `"system"` (light or dark, following your system), `"light"` or
`"dark"`. It's only the default: each browser can have its own, chosen in
Loom, in **Settings**.

## Your data

| What                                   | Where                              |
| -------------------------------------- | ---------------------------------- |
| The database and the beads             | `~/.local/share/loom/`             |
| The configuration, with your login     | `~/.config/loom/loom.toml`         |
| The spinners' configurations, by name  | `~/.config/loom/spinners/`         |
| Where each spinner stopped             | `~/.local/state/loom/spinners/`    |

To back it all up, stop Loom and the spinners, and copy the three `loom`
directories. Keep the copy private: besides your journal, it has the tokens
that let the spinners use your accounts, and your mailbox's password. If you
use PostgreSQL, back up its database too.

`loom export loom.zip` puts all of that in a single file, from either
database, and nothing has to be stopped. Keep it private as well. It leaves out
spinners that run on another computer.

Loom itself sends nothing to anyone, with one exception: opening a map loads it from
[OpenStreetMap](https://www.openstreetmap.org/), which can tell what area
you're looking at.

### Moving to another computer or database

1. Stop Loom and the spinners, and run `loom export loom.zip`.
2. On the other computer, before running Loom there for the first time, run
   `loom import loom.zip`. For another database, add `--database-url` to it.
3. Start Loom and the spinners there. Your login is the same, and the spinners
   go on from where they were, with the same names and tokens.

Loom only imports into a new Loom, and never replaces anything. On the same
computer, move the directories in the table above somewhere else first.

## Learning more

- [API.md](API.md): how to tie knots from your own programs.
- [ARCHITECTURE.md](ARCHITECTURE.md): how the code is organized, and why.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to write code for it.

## License

Loom is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE) for the full text.
