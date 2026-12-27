# Loom's API

With the API, any program can tie knots: a script that runs from time to time,
or a *spinner* of your own, which keeps bringing things from somewhere else. It
can be in any language that can make HTTP requests.

The API only takes knots in: it can add, replace and delete the ones your
program sent, but not read them, or touch any others.

What your program uses here will keep working in new versions of Loom. New fields
may appear in the answers, so ignore the ones you don't know. A change that would
break programs gets a new address (`/v2`).

## Before you start

1. In Loom, go to **Settings** and add a spinner, with a name such as "My
   spinner". Copy its token, which is shown only once.
2. The name also gives your spinner's *source*, which goes in the address of its
   knots: "My spinner" is `my-spinner`. It never changes.

The API has an address of its own, `http://127.0.0.1:8081` unless you
[changed it](README.md#settings). The examples here use `curl`, with both in
variables:

```sh
export API=http://127.0.0.1:8081
export TOKEN=loom_sp_...
```

Every request needs the token. Start with one that checks the address and the
token:

```sh
curl "$API/v1/health" -H "Authorization: Bearer $TOKEN"
```

```json
{"version":"1.0.0","source":"my-spinner","timezone":"America/Sao_Paulo"}
```

## Examples

### Tie a knot

```sh
curl -X PUT "$API/v1/entries/my-spinner/hello" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "occurred_at": "2026-12-27T21:40:00Z",
    "thread": "Experiments",
    "content": "Hello from **my spinner**"
  }'
```

```json
{"id":1}
```

It shows right away in any open tab. The address has your spinner's source, and
an id for the knot, `hello`, which you choose. The thread is made if it doesn't
exist.

### Upload an image

Send the file itself, with its name in the address and its type in
`Content-Type`:

```sh
curl -X POST "$API/v1/attachments?name=beach.jpg" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: image/jpeg" \
  --data-binary @beach.jpg
```

```json
{"id":1,"sha256":"5f0c...","content_type":"image/jpeg"}
```

It doesn't show in Loom yet: it's a bead without a knot. Loom deletes the ones
that still don't have one after a day.

### Tie a knot with that image

List the `id` from the upload in `attachments`:

```sh
curl -X PUT "$API/v1/entries/my-spinner/beach" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "occurred_at": "2026-12-27T15:30:00-03:00",
    "thread": "Travels",
    "content": "A day at the beach",
    "attachments": [1],
    "location": { "lat": -27.6, "lon": -48.45 },
    "source_url": "https://example.com/posts/123"
  }'
```

```json
{"id":2}
```

For more files, upload each one and list all the ids. With `source_url`, the
knot has a link to the original, as "via My spinner". A knot with a file doesn't
need any text: `content` can be `""`.

### Change a knot

Send it again with the same id. This replaces **all of it**, so include what
stays the same, the attachments too. Here, the location and the link are gone:

```sh
curl -X PUT "$API/v1/entries/my-spinner/beach" \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "occurred_at": "2026-12-27T15:30:00-03:00",
    "thread": "Travels",
    "content": "A *cloudy* day at the beach",
    "attachments": [1]
  }'
```

```json
{"id":2}
```

### Delete a knot

```sh
curl -X DELETE "$API/v1/entries/my-spinner/hello" \
  -H "Authorization: Bearer $TOKEN"
```

The answer is empty, with the status `204`.

### All of it in a program

This Python script ties a knot for each photo in a folder, dated by when the file
was last changed. It needs nothing besides Python:

```python
import json
import mimetypes
import os
import pathlib
import sys
import urllib.parse
import urllib.request
from datetime import datetime, timezone

API = os.environ.get("API", "http://127.0.0.1:8081")
TOKEN = os.environ["TOKEN"]


def request(method, path, body=None, content_type="application/json"):
    headers = {"Authorization": f"Bearer {TOKEN}", "Content-Type": content_type}
    request = urllib.request.Request(API + path, body, headers, method=method)
    with urllib.request.urlopen(request) as response:
        return json.load(response)


source = request("GET", "/v1/health")["source"]
for photo in sorted(pathlib.Path(sys.argv[1]).glob("*.jpg")):
    name = urllib.parse.quote(photo.name, safe="")
    kind = mimetypes.guess_type(photo.name)[0]
    bead = request("POST", f"/v1/attachments?name={name}", photo.read_bytes(), kind)

    date = datetime.fromtimestamp(photo.stat().st_mtime, timezone.utc)
    knot = {
        "occurred_at": date.isoformat(),
        "thread": "Photos",
        "content": "",
        "attachments": [bead["id"]],
    }
    request("PUT", f"/v1/entries/{source}/{name}", json.dumps(knot).encode())
    print("Sent", photo.name)
```

The file's name is the knot's id, so running it again replaces the knots instead
of adding them twice.

## Advice for a spinner

- **Use an id that stays the same,** such as the one the original has where it
  comes from. If your program stops halfway, it can then send the same thing
  again safely.
- **Sending a knot again undoes the changes made to it in Loom.** Note what you
  already sent, and send it again only if the original changed.
- **Save what is left to send after each knot,** so that stopping at any point
  loses nothing.
- **Know when to try again.** If Loom doesn't answer, or answers with a `5xx`, try
  later. After a `401`, the token has to be replaced by the user. After another
  `4xx`, the same request would fail again, so leave that knot out and go on.
- **Call `/v1/health` at every check,** even with nothing to send. **Settings**
  shows when each spinner was last seen, so it's how you can tell that it's
  running.
- **Escape text that isn't Markdown,** such as names with a `*`.

The spinners in this repository do all of this. For one in Rust,
[`loom-client`](loom-client) has the API and what they share: their files, asking
questions in the terminal, and writing text and HTML as Markdown.
[ARCHITECTURE.md](ARCHITECTURE.md#spinners) tells how each one works.

## Reference

### Logging in

Every request needs an `Authorization` header, with one of these:

- **A spinner's token:** `Bearer loom_sp_...`. It only works for the knots of that
  spinner. The user can replace or revoke it in **Settings**.
- **Your username and password,** as HTTP Basic auth (`curl -u name`). It works
  for any source, and is meant for *spools*, programs that import something once.
  A source that already has knots can't be used by a new spinner.

The API doesn't use HTTPS. To reach it from another computer, put a reverse proxy
in front of it.

### `GET /v1/health`

Checks the login. Answers `200` with:

| Field      | What it is                                                              |
| ---------- | ----------------------------------------------------------------------- |
| `version`  | Loom's version                                                          |
| `source`   | The spinner's source. Missing with a username and password               |
| `timezone` | The one Loom shows dates in, such as `Europe/Berlin`                    |

### `POST /v1/attachments?name=...`

Uploads a file, as the body of the request. `name` is the file's name,
percent-encoded. `Content-Type` is the file's type, and decides how it shows:

- JPEG, PNG, WebP, GIF and AVIF images, videos and audio show in the page;
- tracks (`.gpx`, `.kml` and `.kmz`) show on a map;
- anything else, or without a type, can be downloaded.

Answers `201` with:

| Field          | What it is                                                           |
| -------------- | -------------------------------------------------------------------- |
| `id`           | What to list in a knot's `attachments`                               |
| `sha256`       | The SHA-256 of the file                                              |
| `content_type` | The file's type. If Loom already had the same file, the one it had   |
| `location`     | Where a photo was taken, in degrees. Missing if the file doesn't say |

Loom doesn't use that `location` by itself. To place the knot there, send it as
the knot's own.

### `PUT /v1/entries/{source}/{id}`

Ties a knot, or replaces the one sent before with the same source and id.
Percent-encode the id if it has characters such as `/`. The body is JSON:

| Field         | Needed | What it is                                                             |
| ------------- | ------ | ---------------------------------------------------------------------- |
| `occurred_at` | Yes    | When it happened, with a timezone (RFC 3339): `2026-12-27T21:40:00Z`   |
| `thread`      | Yes    | The thread's name. Upper and lower case don't matter                   |
| `content`     | Yes    | The text, in Markdown. It can only be empty if there are `attachments` |
| `attachments` | No     | A list of ids from uploads. Each one can only be in one knot           |
| `location`    | No     | Where it happened, in degrees: `{ "lat": -27.6, "lon": -48.45 }`       |
| `source_url`  | No     | A link to the original                                                 |

Answers `201` for a new knot or `200` for a replaced one, with Loom's own `id` for
it, which the API doesn't use anywhere else.

### `DELETE /v1/entries/{source}/{id}`

Deletes a knot. Answers `204`, without a body.

### Errors

Errors are JSON too, with a message, and the name of the field if one is wrong:

```json
{"error":"expected an RFC 3339 date and time","field":"occurred_at"}
```

| Status | Why                                                                              |
| ------ | -------------------------------------------------------------------------------- |
| `400`  | The request can't be read, a needed field is missing, or the file is empty       |
| `401`  | The login is missing or wrong, or the token was replaced or revoked              |
| `403`  | The token is for another source                                                  |
| `404`  | There's no such knot to delete, or no such address                               |
| `413`  | The file is too large: over 30 MB, unless [changed](README.md#settings)          |
| `422`  | A field makes no sense                                                           |
| `500`  | Something failed in Loom. Its log has more                                       |
