# signal-panel and signald

Signal on the sway desktop, in two programs:

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/conversations-dark.png"><img alt="The Signal panel listing two conversations" src="docs/screenshots/conversations-light.png"></picture>

- **signald**, a user service that keeps [signal-cli](https://github.com/AsamK/signal-cli)
  running (`signal-cli jsonRpc`), logs what it receives, and sends. It holds everything: the
  connection to Signal, the history, the names.
- **signal-panel**, a small popup (Rust + eframe, colours from the shared [theme](../README.md#themes)) that shows what signald
  has: it lists conversations, opens one to read it, and sends text and pictures to people and groups. It
  connects to signald's socket, so it opens at once, with nothing to wait for.

signald needs `signal-cli` on PATH with one account, registered or linked (`signal-cli link -n
<name>` prints the URI to show the phone as a QR code). The name is this project's own: it is
not the [signald](https://signald.org) daemon, and the two can't both be installed as
`signald`.

## What it keeps, and what it misses

signal-cli stores no messages, and a message it receives is gone from Signal's server. So
signald logs every event that changes a conversation to
`~/.local/share/signal-panel/log.jsonl` before telling anyone, and replays that log when it
starts. The log is plain text, readable by you only, like signal-cli's own keys beside it.

- History starts when signald first ran: Signal gives a linked device nothing older.
- Messages arrive while signald runs, whether or not the panel is open. signald announces
  each one from someone else as a desktop notification (`notify-send`, app name `Signal`):
  the sender or the group as its title, then the text, or `Photo`. That includes muted
  conversations and the one the panel is showing. There is no unread count on the bar.
- Shown: text, pictures (JPEG, PNG, WebP, and the first frame of a GIF), edits, deletions,
  reactions with who made them, what a reply answers, and what you sent from other devices. A click on a picture opens it whole with
  `xdg-open`. Other attachments and stickers appear as `[plan.pdf]` or `[sticker]`, and so
  does a view-once picture, and a picture from before signald downloaded them. Receipts,
  typing, stories, calls, polls and group changes are not shown.
- Pictures are files in signal-cli's `~/.local/share/signal-cli/attachments`, where it
  downloads every attachment. signald deletes what the panel doesn't draw as soon as it
  arrives, and a picture when its message disappears or its author deletes it. The rest
  stay, as the log does. A picture sent from the panel is copied there once it has gone
  out, as `sent-<ts>-<n>.<ext>`, and treated like the others.
- A conversation shows its newest 200 messages.
- Disappearing messages go from the log when their time is up, counted from when they were
  sent (Signal counts from when they were read). signald rewrites the log without them when it
  starts, when a client connects, and every hour. One that runs out while the panel is open
  stays on screen until it is opened again.

## The panel

Clicking the Signal icon in the statusbar runs `~/.local/bin/signal-panel-toggle`, which
closes the popup if it is open and launches it otherwise. A sway `for_window` rule for app id
`me.olenik.signal-panel` makes it a floating, sticky 380x520 window; the statusbar moves it
under the icon. Only one instance runs (lock in `$XDG_RUNTIME_DIR`).

- Click a conversation to read it. That marks it read here and on your other devices, and
  tells the senders if the account has read receipts on.
- `+` (or Ctrl+N in the list) starts a new one: type part of a name, or three or more digits of a number, and pick a
  person or a group signal-cli knows (Enter takes the first). A full number with its country
  code, such as `+1 555 222 3333`, can be written to even when no one listed has it. The
  conversation begins with the first message sent.
- Enter sends the reply. The text stays in the field until signald says it went out; a
  refused send shows signal-cli's reason and keeps the text.
- A reply shows what it answers above its own text: who wrote that, two lines of it at most, and its
  picture small, or `Photo` where the panel doesn't have it. A click on that scrolls to the
  original and outlines it for a moment, if it is among the messages shown.
- To answer a message, point at it (or press Tab until the button shows) and click ↩, beside the smiley. What you answer
  shows above the reply field until the message has gone out; a refused send keeps it. ×
  beside it, or Escape, drops it and keeps what is typed. If its author deletes the original while you
  answer, the panel says so and keeps what is typed, which would then go out without the quote. Opening
  another conversation drops both.
- Reactions are chips under a message, one for each emoji, with a count when several people
  made it. Yours has an outline in the accent colour, and hovering a chip names who reacted. To
  react, point at a message (or press Tab until it shows) and click the smiley beside it: pick
  one of the six common emoji, or search all of them by the start of a word in the name or GitHub
  shortcode (Enter takes the first found, and does nothing while the search is empty). Clicking someone else's chip adds the same one. You have one reaction a message: a
  new one replaces it, and clicking your own chip, or picking the same emoji again, takes it
  back. The chips change once signal-cli has sent it; a refusal shows above the reply field.
- Emoji are in colour with Noto Color Emoji (`noto-fonts-emoji`) installed. Without it they are in
  one colour, one the font lacks is a dot, and a skin tone someone else used isn't shown. Yours
  have none: skin tones aren't offered.
- A picture goes with a message in two ways. `+` beside the reply field opens a file
  picker (`zenity --file-selection`: [rustop-dialog](../dialog/README.md)'s when the bar opened the
  panel and the shims are installed, else the real zenity's, which is the portal's), starting in
  `~/Pictures`; the file chosen is sent as it is and left alone. Ctrl+V with a picture on the
  clipboard (a screenshot, a browser's "Copy image") attaches that: the panel reads it with
  `wl-paste` (wl-clipboard), as PNG, into a file under `$XDG_RUNTIME_DIR` that it deletes
  once the picture is sent or dropped.
- The picture is shown small above the reply field, and Enter sends it, with the text as its
  caption or alone. × beside it, or Escape, drops it. One picture a message; JPEG, PNG, WebP
  or GIF, and a file that isn't one is refused by name.
- Escape goes back one step: the emoji picker, the message being answered, typed text and a picture, then the conversation or the
  new-message view, then the window.
- The buttons at the top right: × closes; Detach turns the popup into a tiled column at the
  edge of the workspace (`scripts/signal-panel-detach`). It is one-way, and a detached window closes
  from × only: Escape stops at the list and a click elsewhere leaves it open.
- Clicking elsewhere closes it when sway focuses on click, except while
  a reply, a new-message search or an emoji search is typed, a picture is attached, the file
  browser is open, or a message or a reaction is being sent.
- Without signald it says so, and connects by itself once signald is there.

## signald

```sh
install -Dm644 systemd/signald.service ~/.config/systemd/user/signald.service
systemctl --user enable --now signald
journalctl --user -u signald        # its own lines, and signal-cli's stderr
```

It takes no arguments and has no config file. It reads `XDG_RUNTIME_DIR`, `XDG_DATA_HOME`,
`HOME`, `SIGNAL_CLI` (another program to run in place of `signal-cli`) and `SIGNALD_NOTIFY`
(one in place of `notify-send`). A second signald
exits at once.

It starts signal-cli with `--ignore-stories --ignore-avatars --ignore-stickers`, asks `listAccounts` and uses the first account, then `listContacts` and
`listGroups` for names and disappearing-message timers (again every hour). If signal-cli
stops, signald starts it again after 5 seconds, then 10, doubling up to 5 minutes; a run of a
minute or more makes the next wait 5 seconds again. signal-cli stops with signald.

### The socket

A Unix stream socket at `$XDG_RUNTIME_DIR/signald.sock` (`/tmp/signald.sock` without that
variable), for this user only. Every line, either way, is one JSON object. A connection stays
open; there can be several.

On connecting, signald sends its whole log, one record per line, then a status line and a
directory line. After that it sends each new record, and the status and the directory when
they change. A client builds its
conversations by applying the records in order (`wire::Store::apply`), the old ones and the
new ones alike.

| signald sends | Meaning |
|---|---|
| `{"envelope": {…}, "account": "…"}` | A record: the `params` of a signal-cli `receive` notification, as signal-cli wrote it |
| `{"sent": {"chat", "group", "ts", "body", "expiresInSeconds", "attachments", "quote"}}` | A record: a message a client sent through signald. `attachments` is there when pictures went with it: `[{"contentType", "id", "width", "height"}]`, as signal-cli describes those of a message received, `id` being the copy's file name. `quote` is there when it was a reply: `{"id", "author", "text", "attachments"}`, as signal-cli describes a received one's, `id` being the quoted message's timestamp (its newest edit's, if edited), `author` empty for your own message, and `attachments` (only when pictures were quoted) their `contentType`s |
| `{"reacted": {"chat", "ts", "emoji", "remove"}}` | A record: your reaction, made through signald, to the message sent at `ts`. It replaces the one you had there; with `remove` true it only takes that away |
| `{"read": {"chat", "ts"}}` | A record: the conversation was read up to `ts` through signald |
| `{"names": {"<id>": "<name>", …}}` | A record: names of people (by ACI and by number) and groups (by id) |
| `{"status": "connecting"}` | signal-cli is starting |
| `{"status": "connected"}` | signal-cli answers: sending and reading work |
| `{"status": "failed", "detail": "…"}` | signal-cli isn't running, or has no account; signald keeps trying |
| `{"directory": [{"key", "name", "group", "number"}, …]}` | Who a conversation can be started with, in full each time: the people signal-cli lists (not the blocked, the hidden or those who left Signal) and the groups you are in. `number` is empty for a group |
| `{"id": 7, "ok": true, "chat": "<key>"}` | The answer to a `send` or a `react`; its `sent` or `reacted` record came just before. `chat` is the conversation it went to |
| `{"id": 7, "ok": false, "error": "…"}` | The `send` or `react` was refused: why, in signal-cli's words if it was the one to refuse |

| A client sends | Does |
|---|---|
| `{"id": 7, "send": {"chat": "<key>", "body": "<text>", "pictures": ["<path>", …], "quote": 1700000000000}}` | Sends text to a conversation, an existing one or a first message to a key from the directory or to any number (`+` and digits). `pictures` (optional) are files to send with it, by absolute path: JPEG, PNG, WebP or GIF by their content, anything else is refused; `body` may then be empty. The files must stay until the answer. `quote` (optional) makes it a reply to the message with that `ts` in the conversation; refused if there is no such message. Answered once, with the `id` |
| `{"id": 7, "react": {"chat": "<key>", "ts": 1700000000000, "emoji": "👍", "remove": false}}` | Reacts to the message with that `ts` in the conversation, in place of the reaction you have there; with `remove` true it takes yours back (`emoji` is then the one you have). If the message was edited, signal-cli is told its newest edit's timestamp, as Signal's own apps do. Refused if there is no such message. Answered once, with the `id` |
| `{"read": {"chat": "<key>"}}` | Marks the conversation read here and on your other devices, and sends read receipts. No answer: the `read` record follows. Ignored while signal-cli is away |

A conversation's key is a group's id (base64), or the other person's ACI, or their number if
signal-cli knows no ACI for them. A first message to a number is different: the person's
answers will name their ACI, so signald first asks Signal whose number it is (`getUserStatus`)
and sends to that ACI; the answer's `chat` is then the ACI, not the number asked for. A number
no one has on Signal is refused. `ts` is in milliseconds. Lines that aren't one of the
requests are ignored.

```sh
# The log, the status, then whatever happens, until Ctrl-C.
socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/signald.sock" | jq -c 'del(.envelope)'
```

## Build and install

```sh
make install        # both programs and the toggle and detach scripts, into ~/.local/bin
```

After installing a new signald: `systemctl --user restart signald`.

## Tests

`cargo test` runs four kinds:

- `src/wire.rs` replays `src/testdata/events.jsonl`: `receive` notifications in signal-cli's
  shape, from its man page and the fields of its `Json*` records. The contact, group, account
  and error shapes are what signal-cli 0.14.10 answered on this machine.
- `src/daemon.rs` drives signald's state by hand: the log, expiry, and a send (with a picture
  too), a reply, a reaction and a read from request to answer.
- `tests/signald.rs` starts the real `signald` with `scripts/fake-signal-cli` (python3) in
  scratch directories and talks to its socket: two clients, a message arriving, signal-cli
  killed and started again.
- `src/pictures.rs` decodes pictures and scales them down.

To try the panel without an account, run a signald of your own in scratch directories and
point the panel at it:

```sh
export XDG_RUNTIME_DIR=/tmp/signald-test/run XDG_DATA_HOME=/tmp/signald-test/data
mkdir -p $XDG_RUNTIME_DIR $XDG_DATA_HOME
SIGNAL_CLI=$PWD/scripts/fake-signal-cli SIGNALD_NOTIFY=true ../target/release/signald &
pkill -USR1 -f scripts/fake-signal-cli    # a message arrives
```

The stand-in delivers the fixture's messages once per directory and refuses a message that
says `fail` and a reaction with 💀. For starting conversations its contacts include Dana Kim,
known by number only, and a group with nothing said in it; no other number is on Signal. Never
run a second real `signal-cli jsonRpc` beside signald's, and never start signald with the real
signal-cli and a scratch `XDG_DATA_HOME`: the messages it receives would land in the scratch
log and be missing from the real one. To ask the real signal-cli something without receiving,
stop signald and add `--receive-mode=manual`.

Windows and clicks are tested on the headless sway from `~/widgets/rustop/statusbar/scripts/headless`
(its `XDG_RUNTIME_DIR` is its own, so a panel there needs a signald started there).
