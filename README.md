# Loom

Loom is a personal journal. Each entry is a *knot* tied on a *thread*, and
together they make your *tapestry*. Besides the knots you tie yourself, it
takes knots from other sources: small programs called *spinners* pull your
content from places like Mastodon and push it into Loom, so your history is
woven together from all of them.

It's a web application for a single person, which you run yourself. Your
journal stays on your computer, behind a login.

<img src="docs/screenshot.png" width="700" alt="Loom's timeline: knots under December 2026, each with its day, text and thread, two of them with a photo and one from Mastodon">

## What it does

- **Knots** are written in Markdown, and shown from the newest, by month and
  day. "On this day" shows the ones from the same day in other years.
- **Threads** group the knots, each with its name and color. You can look at
  one at a time.
- **Search** finds the knots with all the words you type, in all threads or
  only one. Capital letters and accents don't matter: "nao" finds "Não".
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

## Download

The [latest release](https://github.com/jbiason/loom/releases/latest) has the
programs ready to use, for Linux on x86-64 (most computers), in any
distribution:

- **`loom-full`** has everything: Loom, the spinners and the spools. If you
  aren't sure, get this one.
- **The others have one program each,** such as `loom` or `spinner-steam`.

Unpack it, and copy the programs to a folder in your `PATH`, such as
`~/.local/bin`:

```sh
tar xzf loom-full-*.tar.gz
mkdir -p ~/.local/bin
cp loom-full-*/loom loom-full-*/sp* ~/.local/bin/
```

If your terminal then says that it can't find `loom`, that folder isn't in your
`PATH`: add it, or run the programs with their full path, such as
`~/.local/bin/loom`.

**To check the download,** get `SHA256SUMS` too, and run this in the same
folder:

```sh
sha256sum --check --ignore-missing SHA256SUMS
```

**To update,** [export your journal](#your-data) first, in case something goes
wrong. Then stop the programs, copy the new ones over them, and start them
again. Update Loom and its spinners together. Your journal stays: Loom changes
the database by itself if the new version needs it.

For another system, [build it yourself](#building). Loom doesn't work on Windows
yet.

## Building

If you downloaded the programs, skip this.

You need Rust 1.99 or newer, and a C compiler, for a few of the libraries.

```sh
cargo build --release
```

This makes eight programs in `target/release/`: `loom` itself,
`spinner-activitypub`, `spinner-email`, `spinner-listenbrainz`,
`spinner-steam`, `spinner-stremio`, `spool-dayone` and `spool-listenbrainz`.
Copy the ones you want to a folder in your `PATH`: the examples below use their
names alone.

## Getting started

Run `loom` in a terminal. The first time, it asks for a username, a password
and your timezone. Then open <http://127.0.0.1:8080>, log in, and press `N`
to tie your first knot; `Ctrl+Enter` saves it.

**From another computer or a phone,** Loom needs HTTPS, since browsers only
keep its login on a secure connection. Loom doesn't do HTTPS by itself, so put
a reverse proxy, such as Caddy or nginx, in front of it. By default, nginx
refuses files over 1 MB: raise its `client_max_body_size`.

## Bringing your content

**Spinners** keep running, and bring what's new:

| From                                                    | What becomes a knot                                |
| ------------------------------------------------------- | -------------------------------------------------- |
| [Mastodon and Pixelfed](spinners/activitypub/README.md) | Each of your posts                                 |
| [Email](spinners/email/README.md)                       | Each email you send to yourself                    |
| [ListenBrainz](spinners/listenbrainz/README.md)         | The songs you played and loved, by day             |
| [Steam](spinners/steam/README.md)                       | The games you played, by day, and the achievements |
| [Stremio](spinners/stremio/README.md)                   | Each movie or episode you watch                    |

**Spools** import what you have somewhere else, once:

| From                                          | What becomes a knot                 |
| --------------------------------------------- | ----------------------------------- |
| [Day One](spools/dayone/README.md)            | Each entry of a journal             |
| [ListenBrainz](spools/listenbrainz/README.md) | The songs you played before, by day |

Each one has its own page, with how it looks in Loom, what to know before you
decide, and how to set it up.

### Writing your own spinner

Any program that can make HTTP requests can tie knots, in any language. See
[API.md](API.md), which has examples to start from.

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
