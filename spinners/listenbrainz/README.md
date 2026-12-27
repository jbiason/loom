# ListenBrainz spinner

`spinner-listenbrainz` brings the music you listen to into
[Loom](../../README.md), from [ListenBrainz](https://listenbrainz.org), a free
service that keeps track of it. Each day becomes up to two knots: one with the
songs you played, and one with the songs you loved.

For the songs you played before setting it up, there's the
[ListenBrainz spool](../../spools/listenbrainz/README.md).

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Two knots in Loom, on the thread Music, from the same day. The first lists the songs played, by artist; the second lists the songs loved, with links">

Artists and songs are in alphabetical order, and a song you played several
times shows once. The knot's time is the one of the last song. "ListenBrainz"
links to that day's songs there, or to the songs you love, and each loved song
links to its own page, if it has one.

## Before you decide

- **What you send to ListenBrainz is public,** with your username. The knots in
  Loom stay private.

  If you don't want that, you can
  [run your own](https://github.com/metabrainz/listenbrainz-server), since
  ListenBrainz is open source. What you play then stays on your server, and
  only who can reach it can see it. The spinner
  [works with it too](#with-a-listenbrainz-of-your-own).
- **ListenBrainz has to know what you play.** Your player, or a service such as
  Last.fm, has to send it there. [Here's how](#getting-your-music-into-listenbrainz).
- **It can't bring your whole history.** It starts from the day before you set it
  up, and can go back some weeks. ListenBrainz limits how many songs a program
  can ask for at a time, so [older ones](#bringing-older-days) need the
  [spool](../../spools/listenbrainz/README.md).
- **Knots don't show right away.** Each day is sent 3 hours after it's over.
- **Changes you make to a knot can be lost.** Songs can reach ListenBrainz
  late. The spinner then sends that day again and replaces its knot. For songs
  played, it only does that for the last 14 days; for loved ones, for any day
  since the first.

## Before you start

You need a ListenBrainz account, and its token, from
[ListenBrainz's settings](https://listenbrainz.org/settings/).

### Getting your music into ListenBrainz

- **From your player:** ListenBrainz has a
  [list of the ones that work with it](https://listenbrainz.org/add-data/), for
  computers, phones, browsers and media servers.
- **From Last.fm:** connect it in
  [Music services](https://listenbrainz.org/settings/music-services/details/).
  That brings everything you played before, and then the new songs by
  themselves, though a few that your phone sends late may be missed. You don't
  need Last.fm Pro or an API key, but "Hide recent listening" has to be off in
  Last.fm's privacy settings.

  Loved songs don't come by themselves: use "Import loved tracks", on the same
  page, from time to time.
- **From Spotify:** connect it on the same page, for the new songs. The older
  ones can come from the file that Spotify gives you, in
  [Import listens](https://listenbrainz.org/settings/import/).

Choose one way for each player: the same song sent by two of them may count
twice. See [below](#why-some-songs-look-different).

## Setting it up

1. In Loom, go to **Settings**, add a spinner named "ListenBrainz", and copy
   the token. It's shown only once. With another name, days that you also
   import with the spool would show twice.
2. Run the spinner in a terminal, with a name for the account:

   ```sh
   spinner-listenbrainz listenbrainz
   ```

   The first time, it asks for:

   - Loom's address and the token;
   - which ListenBrainz you use, and its token;
   - the timezone that tells when a day ends;
   - whether to bring the songs played, the loved ones or both;
   - the thread to put them in.
3. Leave it running. When started again, it brings the days it missed.

### Bringing older days

To bring days from before the first run, use `--from` with the first one:

```sh
spinner-listenbrainz listenbrainz --from 2026-12-01
```

If some of those days are in Loom already, it asks before sending them again.

**Use this for some weeks, not years.** ListenBrainz gives at most 1,000 songs
per request, and takes one request per second. It also
[asks programs](https://listenbrainz.readthedocs.io/en/latest/users/api/core.html)
not to go through a whole history this way, but to use the file it exports with
everything. That's what the [spool](../../spools/listenbrainz/README.md) imports,
and it's much faster.

## Why some songs look different

- **The same song twice within 30 seconds counts once.** It's usually one play
  that reached ListenBrainz by two ways, such as your browser and Last.fm. If
  they wrote its name in different ways, it still shows as two songs.
- **Songs played have the names that your player sent.** ListenBrainz also
  matches them with its own database, but the match can be wrong.
- **Loved songs have the names from that database,** when ListenBrainz knows
  them. A loved song without any name there is left out.

## Settings

They are in `~/.config/loom/spinners/listenbrainz.toml`, or the name you gave
the account. Start the spinner again after changing them.

| Setting    | Default  | What it is                                             |
| ---------- | -------- | ------------------------------------------------------ |
| `thread`   |          | The thread that the knots go in                        |
| `plays`    | `true`   | Whether to bring the songs played                      |
| `loved`    | `true`   | Whether to bring the songs loved                       |
| `interval` | `60`     | How many minutes to wait between checks for a new day  |
| `timezone` | `"loom"` | When a day ends: `"loom"` for Loom's timezone, `"system"` for the computer's, or a name such as `"Europe/Berlin"` |

`spinner-listenbrainz --help` lists the options for the command line, such as
`--interval 30`, or `--once` to check once and exit.

**Keep that file to yourself,** since it has your ListenBrainz token. If
ListenBrainz stops taking the token, put the new one there.

### With a ListenBrainz of your own

In the first run, choose "your own instance". The spinner then asks for the
addresses of its API and its site. The token is in your server's settings page,
not in listenbrainz.org's. To connect your server to Last.fm, it needs a
Last.fm API key.

---

Loom isn't affiliated with ListenBrainz, the MetaBrainz Foundation, Last.fm or
Spotify.
