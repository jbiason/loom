# Day One spool

`spool-dayone` imports a journal from [Day One](https://dayoneapp.com) into
[Loom](../../README.md), from the file that Day One exports. Each entry becomes
a knot, with its photos, videos, PDFs, tags and place. You run it once for each
journal.

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Two knots in Loom, on the thread Travels, from July 2019. The first has a heading, text, two tags, a photo of a tent and a globe for its place; the second has a line of text">

The knots have the date and time of the entries. The globe opens the entry's
place on a map.

## Before you decide

- **Audio recordings aren't imported.** Their entries are, without them, and the
  spool doesn't tell which ones had any.
- **Some details are left out:** the weather, the music, the activity, and which
  entries are favorites or pinned.
- **Photos move to the end of the knot,** wherever they were in the text.
- **It's a single import.** What you write in Day One later doesn't come by
  itself. You can export and import again, but that also undoes the changes you
  made in Loom to the knots that came from there.
- **Files over Loom's limit are left out,** such as long videos. The limit is 30
  MB, but you can [raise it](#before-you-start).

Nothing changes in Day One: the spool only reads the file.

## Before you start

1. **Export your journal** from Day One, as **JSON**, with its media:

   - **iPhone and iPad:** Settings > Import/Export. Choose the journal, and all
     the dates.
   - **Mac:** File > Export, or right-click a journal and choose Export.
   - **Android:** Settings > Export. First, turn off "Optimize Local Media
     Storage" in Settings > Sync, and wait for it to finish, so that all of your
     photos are included.
   - **Web and Windows:** choose the journal, then Edit Journal > Journal
     Settings > Export Journal. Day One says that this one may fail, or give an
     empty file: use a phone or a Mac if you can.

   [Day One's guide](https://dayoneapp.com/guides/tips-and-tutorials/exporting-entries/)
   has more about each one.
2. **Unzip the file** into a folder of its own. It has a JSON file for each
   journal, such as `Travels.json`, and folders such as `photos` and `videos`.
   Keep them together: the spool looks for the files next to the JSON.
3. **If you have long videos,** start Loom with a higher limit, in megabytes,
   such as `loom --bead-limit 500`.

## Importing

With Loom running:

```sh
spool-dayone --user YOUR_USERNAME path/to/Travels.json
```

`YOUR_USERNAME` is the one you log in to Loom with. It asks for your Loom
password, and for the thread to put the entries in, unless you give it with
`--thread Travels`. It offers the name of the file.

For another journal, run it again with that journal's JSON file.

A big journal takes some minutes. At the end, it tells how many entries it
imported, and lists the ones that failed. You can run it again: the entries that
are already in Loom are replaced, not added twice.

## Why a knot looks different from the entry

- **Tags** are in the last line, such as `#Outdoors, #Family trip`, unless the
  text has them already.
- **A photo or video may be missing,** if it isn't in the export or is over
  Loom's limit. The spool says which one in the terminal.
- **The time may not be the one you remember,** if you wrote the entry in
  another timezone: Loom shows all of them in its own.

## Options

| Option     | Default                 | What it is                                |
| ---------- | ----------------------- | ----------------------------------------- |
| `--user`   |                         | Your username in Loom                     |
| `--thread` | It asks                 | The thread that the knots go in           |
| `--api`    | `http://127.0.0.1:8081` | Loom's API address, or in `LOOM_API_ADDR` |

---

Loom isn't affiliated with Day One or Automattic.
