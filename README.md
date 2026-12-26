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
> with an empty one. Keep the originals of what you import.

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
- **Spinners** keep bringing your new posts from Mastodon and Pixelfed.
- **Spools** import an archive from another application once. There is one for
  Day One.

Spinners for Last.fm and email are planned, and so is a way to show your
tapestry to others.

## Building

You need Rust 1.99 or newer, and a C compiler, for a few of the libraries.

```sh
cargo build --release
```

This makes three programs in `target/release/`: `loom` itself,
`spinner-activitypub` and `spool-dayone`. The examples below use their names
alone, as if they were in your `PATH`.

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

For another account, add another spinner in Loom, and run a second one with
another name (`spinner-activitypub pixelfed`).

Boosts and direct messages are never brought, and replies to other people
only with `replies = true` in the spinner's configuration.

## Importing from Day One

1. In Day One, export the journal as JSON, and unzip the file.
2. With Loom running, import the journal's JSON file. Keep it where it is,
   next to the folders with its photos and videos:

   ```sh
   spool-dayone --user YOUR_USERNAME path/to/Journal.json
   ```

   It asks for your Loom password, and for the thread to put the entries in.

Importing it again replaces the entries, instead of adding them twice. That
also undoes the changes you made to them in Loom.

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
that let the spinners read your accounts. If you use PostgreSQL, back up its
database too.

Loom itself sends nothing to anyone, with one exception: opening a map loads it from
[OpenStreetMap](https://www.openstreetmap.org/), which can tell what area
you're looking at.

## Learning more

- [ARCHITECTURE.md](ARCHITECTURE.md): how the code is organized, and why.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to write code for it.

## License

Loom is licensed under the GNU Affero General Public License v3.0 or later.
See [LICENSE](LICENSE) for the full text.
