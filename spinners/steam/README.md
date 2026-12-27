# Steam spinner

`spinner-steam` brings the games you play on
[Steam](https://store.steampowered.com) into [Loom](../../README.md). Each day
you play something becomes a knot, with the games, how long you played each
one, and the achievements you unlocked.

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Two knots in Loom, on the thread Games. The first has two games, with the time played and two achievements in one of them; the second has one game, with an achievement">

The games go from the most played to the least. The knot's time is when you
stopped playing that day, and "Steam" links to the recent games in your
profile.

## Before you decide

- **You need the Steam mobile app,** with Steam Guard on. Steam only gives you
  the API key that the spinner uses if you have it.
- **It starts from the day you set it up.** Steam doesn't tell on which days
  you played before that, so your older games and achievements aren't brought.
- **It should run all the time,** or at least while you play. It works out the
  days by checking often, so what you play while it's off may end up in the
  wrong day. [Here's why](#how-the-days-are-worked-out).
- **Knots don't show right away.** Each day is sent 3 hours after it's over.
- **Changes you make to a knot can be lost.** If more playtime shows up for
  one of the last 14 days, the spinner sends that day again and replaces its
  knot.
- **Only Steam's own games are brought,** not the ones you added to it from
  elsewhere.
- **Achievements are in English.**

## Before you start

1. **Turn on Steam Guard** in the
   [Steam mobile app](https://store.steampowered.com/mobile), if you haven't
   yet.
2. **Get an API key** from
   [Steam's page for them](https://steamcommunity.com/dev/apikey). It asks for
   a domain, which can be `localhost`, and for you to confirm it in the app.
   Steam may refuse to give a key to an account that never bought anything.
3. **Find the address of your profile.** In Steam, open your profile,
   right-click the page, and copy its address. It looks like
   `https://steamcommunity.com/id/yourname`, or has a number at the end.

## Setting it up

1. In Loom, go to **Settings**, add a spinner named "Steam", and copy the
   token. It's shown only once.
2. Run the spinner in a terminal, with a name for the account:

   ```sh
   spinner-steam steam
   ```

   The first time, it asks for:

   - Loom's address and the token;
   - your API key and your profile;
   - the timezone that tells when a day ends;
   - which of the games you played in the last two weeks to leave out;
   - the thread to put the knots in.
3. Leave it running. It counts what you play from then on. When started again,
   it goes on from where it stopped.

For another Steam account, add another spinner in Loom, and run a second one
with another name. It needs a key made by that account.

## How the days are worked out

Steam doesn't keep how long you played on each day. It only tells how long you
played each game in total, ever, and when you last closed it. So the spinner:

1. checks the totals every 15 minutes, and compares them with the ones from the
   check before;
2. counts the new time back from when you closed the game. If you closed it at
   00:30 after 90 minutes, 60 go to the day before, and 30 to the new one;
3. skips the time when it didn't see the game open, such as a night with the
   computer suspended in the middle of a game.

If the spinner was off, or you played offline, there's nothing to compare in
between. The time still counts, but all of it goes right before you last closed
the game, even if you played on several days.

**A game without achievements** may not have any on Steam, or you unlocked none
that day. It may also be marked as private in your library: Steam then only
tells how long you played it. To keep such a game out of Loom, use `ignore`,
below.

## Settings

They are in `~/.config/loom/spinners/steam.toml`, or the name you gave the
account. Start the spinner again after changing them.

| Setting    | Default  | What it is                                             |
| ---------- | -------- | ------------------------------------------------------ |
| `thread`   |          | The thread that the knots go in                        |
| `interval` | `15`     | How many minutes to wait between checks                |
| `timezone` | `"loom"` | When a day ends: `"loom"` for Loom's timezone, `"system"` for the computer's, or a name such as `"Europe/Berlin"` |
| `ignore`   | `[]`     | The games to leave out, by their numbers               |

A game's number is in the address of its page in the store. For
`https://store.steampowered.com/app/1145360/`, use `ignore = [1145360]`. Knots
already in Loom stay as they are.

`spinner-steam --help` lists the options for the command line, such as
`--interval 30`, or `--once` to check once and exit.

**Keep that file to yourself,** since it has your API key. If Steam stops
taking the key, make a new one and put it there.

---

Loom isn't affiliated with Valve or Steam.
