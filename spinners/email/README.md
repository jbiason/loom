# Email spinner

`spinner-email` lets you write in [Loom](../../README.md) by email. Send one to
yourself, and it becomes a knot: the subject is its heading, and the attached
files its beads. It works from any phone or computer that can send an email.

It reads your own mailbox, so you don't need another address.

## How it looks in Loom

<img src="screenshot.png" width="600" alt="Two knots in Loom. The first, on the thread My Travels, has a heading, text with a list, a photo and a PDF file; the second, on the thread Journal, has a heading and a line of text">

The knot has the date and time of the email. You can write Markdown in it, and
your signature is left out. If a photo says where it was taken, the knot gets
that place, and a globe that opens it on a map.

## Before you decide

- **Your mail service needs IMAP, with a password.** Outlook.com doesn't work,
  since it doesn't take passwords for that anymore. Proton Mail only works with
  a paid plan. [See yours](#your-mail-service).
- **The spinner keeps the password of your mailbox,** in a file that only your
  user on the computer can read. Someone with that file could read all of your
  email. Many services let you make a password only for the spinner, which you
  can revoke later.
- **Someone could write in your journal by forging your address.** Only emails
  from the senders you accept are brought, but the sender of an email can be
  faked. Most mail services put those in the spam folder. The worst they can do
  is add a knot: an email can't change or delete another one.
- **Knots don't show right away.** The spinner looks for new emails every 5
  minutes, unless you choose another time.
- **The place in a photo is used without asking,** the first one if there are
  several. To leave it out, remove it from the knot in Loom, or from the photo
  before sending it. Its date isn't used: the knot keeps the email's.

**Your mailbox isn't changed,** and emails aren't marked as read, unless you ask
for them to be [archived](#archiving). Each email is brought once, so the
changes you make to its knot in Loom are safe.

## Before you start

### Your mail service

You need the address of its IMAP server, your username, and a password:

- **Gmail** needs an
  [app password](https://support.google.com/accounts/answer/185833), which needs
  2-Step Verification. The server is `imap.gmail.com`.
- **iCloud** needs an
  [app-specific password](https://support.apple.com/en-us/102654). The server is
  `imap.mail.me.com`.
- **Proton Mail** needs [Bridge](https://proton.me/mail/bridge), which comes with
  the paid plans, running on the same computer. Use the server, port, username
  and password that Bridge shows, not your account's. The system doesn't trust
  Bridge's certificate, so the spinner shows it and asks you.
- **Outlook.com** doesn't work.
- **For others,** look for "IMAP" in their help pages, and for "app password",
  which many of them need too.

### Which emails go to which thread

The first run asks for a filter, which tells that. It has a thread, and a
keyword, a folder, or both, so it helps to have one in mind:

- **With a keyword,** such as `travels`, you choose the thread each time you
  write. Either send the email to `you+travels@example.com`, if your mail
  service takes a `+` in the address, or put `@travels` anywhere in the subject.
  It's left out of the heading.
- **With a folder,** every email in it goes to the thread, whether you or a rule
  of your mail service put it there.

## Setting it up

1. In Loom, go to **Settings**, add a spinner named "Email", and copy the
   token. It's shown only once.
2. Run the spinner in a terminal, with a name for the mailbox:

   ```sh
   spinner-email personal
   ```

   The first time, it asks for:

   - Loom's address and the token;
   - your mail server, username and password;
   - whose emails to accept, usually only your own address;
   - whether to archive the emails it brings;
   - how often to check;
   - your first filter, and whether to bring the emails that are already there.
3. Leave it running, and send yourself an email. When started again, it goes on
   from where it stopped.

For another mailbox, add another spinner in Loom, and run a second one with
another name.

## Filters

These commands also work while the spinner is running. It follows the changes
at its next check:

```sh
spinner-email personal filter add --thread "My Travels" --keyword travels
spinner-email personal filter add --thread Work --folder Work --since 2026-06-01
spinner-email personal filter list
spinner-email personal filter test
spinner-email personal filter remove travels
```

`filter test` shows where your latest emails would go, without sending any. It's
the first thing to try when an email doesn't show in Loom.

**Keywords** can have letters without accents, digits, `-` and `_`, and upper
and lower case don't matter. If an email has two, the one in the address wins.
They only count in the inbox: if your mail service moves the emails with a `+`
to a folder by itself, add a filter for that folder.

**A new folder** brings the emails already in it, unless you limit that with
`--since`, with a day or `now`. A filter for the folder `INBOX` takes the emails
there that have none of your keywords.

## Senders

Only the senders you accept can write in Loom, in folders too, so finding out
your address isn't enough. To write from another address of yours, accept it:

```sh
spinner-email personal sender add me@work.example
spinner-email personal sender list
spinner-email personal sender remove me@work.example
```

## Archiving

If you ask for it in the first run, the emails in the inbox move to the archive
once Loom has them. The ones in a filter's folder always stay there. To change
it later, set `archive` in the settings to the name of a folder, or remove it.

## Bringing older emails

To bring older ones, or some of them again, use `--from` with the first day:

```sh
spinner-email personal --from 2026-12-01
```

It tells how many there are, and asks before replacing any knot, since that
undoes the changes you made to it. It doesn't look in the archive: move an email
back to the inbox first.

## Why a knot looks different from the email

- **Signatures** are left out when they come after the standard line, `-- `, and
  have at most 10 lines. If yours shows, your email program doesn't add that
  line.
- **Images in the middle of the text** become beads, at the end of the knot.
- **A file over Loom's limit** is left out, and the knot is tied without it. The
  limit is 30 MB, unless you changed it in Loom.

## Settings

They are in `~/.config/loom/spinners/personal.toml`, with the name you gave the
mailbox. A running spinner follows the changes at its next check.

| Setting    | Default | What it is                                             |
| ---------- | ------- | ------------------------------------------------------ |
| `from`     |         | The senders to accept, such as `["me@example.com"]`    |
| `archive`  | None    | The folder where the emails brought go from the inbox  |
| `interval` | `5`     | How many minutes to wait between checks                |

The file also has the filters, but the commands above check them for you.

`spinner-email --help` lists the options for the command line, such as
`--interval 10`, or `--once` to check once and exit.

**Keep that file to yourself,** since it has the password of your mailbox.

---

Loom isn't affiliated with any of the mail services above.
