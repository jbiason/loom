# Stremio spinner

`spinner-stremio` brings what you watch in [Stremio](https://www.stremio.com)
into [Loom](../../README.md). Each movie or episode becomes a knot, with its
title and a summary.

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Three knots in Loom, on the thread Watched: a movie watched for the 2nd time, and two episodes of a series on the same day, each with its title and a summary">

"Stremio" links to the page of the movie or the series on IMDb. If you watch
something again, it gets another knot, which says which time it was.

## Before you decide

- **You need a Stremio account,** and to be logged in to it wherever you watch.
- **The spinner's login opens your whole Stremio account.** Stremio doesn't have
  one with fewer permissions. The spinner only reads from it, and never sees
  your password.
- **It should run all the time,** or at least while you watch. If you watch
  several episodes of a series while it's off, they all get the date of the
  last one, and some that you watched again may be missed.
  [Here's why](#how-it-knows-what-you-watched).
- **What you already watched comes without its history.** All the episodes of a
  series get the date you last watched it, and each one gets a single knot, even
  if you watched it more than once. You can also leave all of that out.
- **Only movies and series are brought,** and only when Stremio itself plays
  them. Live channels and what you open in another player aren't. YouTube
  videos are, [with the right add-on](#youtube).
- **Summaries are in English.**
- **It may stop working one day.** Stremio has no official way for other
  programs to read what you watched, so the spinner uses the one that its apps
  use, which can change without notice.

Each knot is sent once, so the changes you make to it in Loom are safe.

## Before you start

Log in to your account in Stremio, on each device where you watch. If you've
been watching without one, create it in the app first: the spinner reads from
the account, not from your devices.

## Setting it up

1. In Loom, go to **Settings**, add a spinner named "Stremio", and copy the
   token. It's shown only once.
2. Run the spinner in a terminal, with a name for the account:

   ```sh
   spinner-stremio stremio
   ```

   The first time, it asks for Loom's address and the token. It then gives you
   an address to open in the browser, to log in to Stremio, and waits until you
   do. After that, it asks for:

   - the thread to put the knots in;
   - whether to bring what you already watched;
   - whether to bring [what you mark as watched by
     hand](#what-you-mark-by-hand) too.
3. Leave it running. When started again, it brings what you watched while it
   was off.

For another Stremio account, add another spinner in Loom, and run a second one
with another name.

If Stremio stops taking the login, get another one with:

```sh
spinner-stremio stremio --login
```

## How it knows what you watched

Stremio doesn't keep a history. For each movie or series, it only has the date
you last watched it, how much of it you played, and which episodes you watched.
So the spinner checks every 15 minutes, and compares that with the check before,
to find what's new. That's why several episodes watched between two checks get
the same date.

**Something counts as watched after 70% of it,** as in Stremio itself. What you
only started doesn't become a knot.

**What you watch again** is counted from the first run on. What you watched
before that counts as once, since Stremio doesn't tell how many times it was. So
"(Watched for the 2nd time)" may really be the 5th.

**Titles and summaries** come from Cinemeta, Stremio's own catalog. Something
that it doesn't know, such as a title that only exists in an add-on, gets the
name that Stremio shows, without a summary.

### YouTube

Stremio's own YouTube add-on doesn't work for this: its videos are of a type
that the spinner leaves out, and it stopped getting new ones in 2023.
[YouTubio](https://youtubio.elfhosted.com) does, if it's set up to show the
videos as movies:

1. Open its page, and leave the cookies empty: public channels don't need them.
2. For each channel, click **Add Playlist**. Set the type to `movie`, instead of
   `YouTube`, and the ID to the channel's address or handle, such as
   `@RickAstleyYT`.
3. Turn off **Add YouTube Search**. A channel opened from there would count as
   a single movie, with all its videos.
4. Generate the link, and install it in Stremio.

Watch the videos with **Stremio Player**, not with the external one. Each
becomes a knot with the names of the channel and the video, without a summary,
and "Stremio" links to its page on YouTube. The spinner asks YouTube for the
channel's name, without an account.

### What you mark by hand

Stremio lets you mark something as watched without playing it. The spinner
leaves that out unless you ask for it, since it often means "I saw this years
ago", and there's no way to tell when.

If you want it, say so in the first run, or set `marked = true` in the settings.
It then brings what you mark from that point on, with the date you marked it:

- marking a season ties a knot for each episode;
- marking a whole series at once ties none, since Stremio doesn't mark its
  episodes then.

## Settings

They are in `~/.config/loom/spinners/stremio.toml`, or the name you gave the
account. Start the spinner again after changing them.

| Setting    | Default | What it is                                   |
| ---------- | ------- | -------------------------------------------- |
| `thread`   |         | The thread that the knots go in              |
| `interval` | `15`    | How many minutes to wait between checks      |
| `marked`   | `false` | Whether to bring what you mark by hand too   |

`spinner-stremio --help` lists the options for the command line, such as
`--interval 30`, or `--once` to check once and exit.

**Keep that file to yourself,** since the login in it opens your whole Stremio
account.

---

Loom isn't affiliated with Stremio, IMDb, YouTube or YouTubio.
