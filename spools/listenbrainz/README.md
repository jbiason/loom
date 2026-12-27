# ListenBrainz spool

`spool-listenbrainz` imports the songs you played, from an export of your
[ListenBrainz](https://listenbrainz.org) account, into
[Loom](../../README.md). It's for your history, even many years of it, and you
run it once. To keep bringing new songs, there's the
[ListenBrainz spinner](../../spinners/listenbrainz/README.md).

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Two knots in Loom, on the thread Music, from two days of September 2013, each listing the songs played, by artist">

Each day becomes a knot, the same one that the spinner makes. Artists and songs
are in alphabetical order, and a song you played several times shows once. The
knot's time is the one of the last song, and "ListenBrainz" links to that day's
songs there.

## Before you decide

- **Loved songs aren't imported:** the export doesn't have their names. The
  spinner brings the ones you love from its first day on.
- **The last day in the export is left out,** since it may not have been over
  when the export was made.
- **Importing a day again replaces its knot,** and undoes the changes you made
  to it in Loom.
- **Set up the spinner first, if you want it too.** After the import, Loom
  doesn't take the name "ListenBrainz" for a new spinner anymore, and with
  another name, days that both bring would show twice.

## Before you start

1. **If you want the spinner too,** add it in Loom's **Settings**, named
   "ListenBrainz". You can run it later.
2. **If your history isn't in ListenBrainz yet,** bring it there first. It can
   come from Last.fm, Spotify and others: see
   [how](../../spinners/listenbrainz/README.md#getting-your-music-into-listenbrainz).
   Wait until it's all there.
3. **Export your data** in
   [ListenBrainz's settings](https://listenbrainz.org/settings/export/), without
   choosing any dates. ListenBrainz sends you an email when the file is ready to
   download, on the same page.
4. **Unzip the file** into a folder of its own. That folder has a `user.json` in
   it.

## Importing

With Loom running:

```sh
spool-listenbrainz --user YOUR_USERNAME path/to/folder
```

`YOUR_USERNAME` is the one you log in to Loom with. It asks for your Loom
password, and for the thread to put the songs in, unless you give it with
`--thread Music`.

To try a few days first, give it the first and the last one:

```sh
spool-listenbrainz --user YOUR_USERNAME --from 2013-09-01 --until 2013-09-30 path/to/folder
```

**So that no day is missing** between the export and the spinner, start the
spinner with the last day in the export, the one left out:
`spinner-listenbrainz listenbrainz --from 2026-12-26`.

## Why some songs look different

- **Days start and end by Loom's timezone,** wherever you were at the time.
- **The same song twice within 30 seconds counts once,** and songs have the
  names that your player sent, as with
  [the spinner](../../spinners/listenbrainz/README.md#why-some-songs-look-different).

## Options

| Option     | Default                 | What it is                                |
| ---------- | ----------------------- | ----------------------------------------- |
| `--user`   |                         | Your username in Loom                     |
| `--thread` | It asks                 | The thread that the knots go in           |
| `--from`   | The first in the export | The first day to import                   |
| `--until`  | The one before the last | The last day to import                    |
| `--api`    | `http://127.0.0.1:8081` | Loom's API address, or in `LOOM_API_ADDR` |

If some days fail, it lists them at the end. You can run it again: the days
that are already in Loom are replaced, not added twice.

---

Loom isn't affiliated with ListenBrainz or the MetaBrainz Foundation.
