# Mastodon and Pixelfed spinner

`spinner-activitypub` brings your posts from
[Mastodon](https://joinmastodon.org) and [Pixelfed](https://pixelfed.org) into
[Loom](../../README.md). Each post becomes a knot, with its photos, videos and
audio.

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Three knots in Loom: a photo of a lighthouse from Pixelfed, and two posts from Mastodon, one with a content warning and a mention, the other with the options of a poll">

"Mastodon" and "Pixelfed" are the names you give the spinners, and link to the
original post. A content warning shows in bold before the text, which isn't
hidden.

## Before you decide

- **It brings what you write, not what you read.** Boosts and direct messages
  are never brought. Replies to other people are only brought if you
  [ask for them](#settings), but the ones to yourself (a thread) always are.
- **Posts only for your followers are brought too.** Loom is private, but keep
  that in mind if someone else sees your journal.
- **The spinner's login can read your whole account,** including what it doesn't
  bring, but can't post or change anything. You can revoke it in your server's
  settings.
- **Deleting a post doesn't delete its knot.** Mastodon can delete old posts by
  itself, and your journal shouldn't lose them.
- **Editing a post replaces its knot,** and undoes the changes you made to it in
  Loom. The spinner looks for edits in your 40 latest posts.
- **Some things are left out:** the votes in a poll, and the descriptions of
  images, unless you [ask for them](#descriptions-of-images).

It's made for Mastodon and Pixelfed. Other servers with the same API as Mastodon
may work, but aren't tested.

## Before you start

You need the address of your server, such as `mastodon.social`, and a browser
where you're logged in to it.

## Setting it up

1. In Loom, go to **Settings**, add a spinner with a name such as "Mastodon",
   and copy the token. It's shown only once.
2. Run the spinner in a terminal, with a name for the account:

   ```sh
   spinner-activitypub mastodon
   ```

   The first time, it asks for Loom's address and the token, and then for your
   server. It gives you an address to open in the browser: allow Loom to read
   your account there, and paste the code it shows. In Pixelfed, the code comes
   in the middle of other text: you can paste all of it. After that, it asks
   for:

   - the thread to put the posts in;
   - where to start: the whole account, one of your posts, or only new ones.
3. Leave it running. It looks for new posts every 15 minutes. When started
   again, it goes on from where it stopped.

**For another account,** add another spinner in Loom, and run a second one with
another name:

```sh
spinner-activitypub pixelfed
```

If the server stops taking the login, get another one with:

```sh
spinner-activitypub mastodon --login
```

## Starting from another post

To bring older posts, or some of them again, use `--from`:

```sh
spinner-activitypub mastodon --from https://mastodon.social/@you/123456789
spinner-activitypub mastodon --from all
spinner-activitypub mastodon --from now
```

The first starts from that post, the second from the start of the account, and
the third brings only new ones. The first two ask before going on: the posts
that are already in Loom are sent again, which undoes the changes you made to
their knots, and brings back the ones you deleted there.

## Why a knot looks different from the post

- **Hashtags** are only text, without links.
- **Mentions** have the whole address, such as `@friend@example.social`, since
  Loom isn't on your server.
- **Files have names such as "Image 2.jpg",** since the servers only have random
  ones.
- **A file may show as a link** if it couldn't be downloaded, such as one that
  is gone from the server.
- **A file may be missing** if it's over Loom's limit, which is 30 MB unless you
  changed it. The spinner says so in the terminal.
- **A post may take longer to show** if one of its files can't be downloaded for
  now. It arrives once all of them do.

## Settings

They are in `~/.config/loom/spinners/mastodon.toml`, or the name you gave the
account. Start the spinner again after changing them.

| Setting        | Default | What it is                                        |
| -------------- | ------- | ------------------------------------------------- |
| `thread`       |         | The thread that the knots go in                   |
| `replies`      | `false` | Whether to bring your replies to other people too |
| `descriptions` | `false` | Whether to bring the descriptions of images too   |
| `interval`     | `15`    | How many minutes to wait between checks           |

`replies` and `descriptions` only count for the posts from then on. For the
older ones, use `--from` too.

`spinner-activitypub --help` lists the options for the command line, such as
`--interval 30`, or `--once` to check once and exit.

**Keep that file to yourself,** since the login in it can read your whole
account.

### Descriptions of images

With `descriptions = true`, what you write as the description (alt text) of an
image, video or audio becomes a quote at the end of the knot. If the post has
several files, each quote tells which one it's about:

```markdown
> **Image 1:** A lighthouse on a cliff.

> **Image 3:** A seagull stealing a sandwich.
```

It's off by default because many descriptions only tell what the image shows,
for people who can't see it. In your own journal, the image is right there. Turn
it on if you use them to tell more, or if they help you.

---

Loom isn't affiliated with Mastodon or Pixelfed.
