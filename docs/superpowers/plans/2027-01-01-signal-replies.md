# Signal inline replies Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show what a Signal reply answers, jump to it, and send replies.

**Architecture:** `wire` keeps a message's quote. `signald` takes the quoted message's `ts` with a send, looks the message up and passes signal-cli's quote parameters. The panel draws quotes, a reply button and the quote above the reply field.

**Tech Stack:** Rust 2024, eframe/egui 0.38, serde_json, signal-cli 0.14.10 JSON-RPC.

**Spec:** docs/superpowers/specs/2027-01-01-signal-replies-design.md

## Global Constraints

- No new dependency.
- Never run `cargo fmt`; the sources are not rustfmt-clean. Match the surrounding long-line style.
- Colours only from `rustop_common::cur()`; text on a fill goes through `t.on(fill, colour)`.
- Never block the UI thread. ~0 % CPU while idle.
- Never start the real signal-cli, signald, notify-send, zenity or xdg-open. Windows only on the off-screen sway.
- No clippy warnings: `cargo clippy --all-targets -p signal-panel`.
- Comments say only the why the code can't show, in the file's plain style.

## Review Focus

- The original is deleted or expires while a reply to it is being typed: the draft survives and the quote goes (Task 2), signald refuses rather than send without it (Task 1).
- A reply to my own message: the author is the account in the request, and "You" on screen, for a quote received, synced and sent (Task 1).
- A quote of someone not in the contacts: their profile name from the original, not an ACI (Task 1).
- A very long or many-lined quote: two lines, the bubble no wider than now (Task 2).
- The last message sent from a conversation, then another conversation opened: no quote carried over (Task 2).

---

### Task 1: signald and the conversations know quotes

**Files:**
- Modify: `signal-panel/src/wire.rs`, `signal-panel/src/daemon.rs`, `signal-panel/src/testdata/events.jsonl` only if a fixture reply is needed (then mind the counts other tests assert; prefer records built in the test), `signal-panel/README.md` (socket tables); in `worker.rs` and `ui.rs` only what the new fields break (they pass no quote yet)
- Test: the `tests` modules of `wire.rs` and `daemon.rs`, `signal-panel/tests/signald.rs`

**Interfaces — Produces, in `wire`:**
- `pub struct Quote { pub ts: i64, pub who: String, pub text: String, pub photo: bool }` (Debug, Clone, PartialEq, Default). `who` is empty for me, as `Message::sender` is. `text` is the quoted text, then a `[name]` for each attachment that isn't a drawable picture; `photo`: a drawable picture was quoted.
- `Message.quote: Option<Quote>`; `Image.kind: String`, the picture's MIME type.
- `Chat::named(&self, ts: i64) -> Option<&Message>`: the message a quote, reaction or edit names, by `ts` or `rev` (share it with `Store::find`'s rule).
- `Store::quoted_name(&self, c: &Chat, q: &Quote) -> String`: "You" for me; else the contacts' name, else the `sender_name` of the original in `c` if it is there, else the id.
- `Ask::Send` gains `quote: Option<i64>`, the quoted message's `Message.ts`; on the wire `"quote": 1700000000000` inside `send`, left out for None. A line without it parses as None.
- `send_params(key, group, body, pictures, quote: Option<&Value>)`, where the value is a quote in signal-cli's received shape, `{"id": <rev>, "author": "<who, or the account for me>", "text": "<body>", "attachments": [{"contentType": "image/png"}]}`. It adds `quoteTimestamp`, `quoteAuthor`, `quoteMessage` and, when there are any, `quoteAttachment` (a list of content types).
- The `sent` record gains `"quote"` with that same value, left out without one.

**Reading a quote** (`dataMessage.quote`, the synced `sentMessage.quote`, `sent.quote`) is one function. Received: `{"id", "author", "authorNumber", "authorUuid", "text", "attachments": [{"contentType", "filename", "thumbnail"}]}`. The author is me if any of the three author fields is the record's `account`, or for a synced message its envelope's `sourceUuid` or `sourceNumber`, or if the message it names in that conversation is mine. A `sent` record has no `account`: the quote of my own message is known by the last rule, so signald writes `"author": ""` for me in the record and the account only in the request.

- [ ] **Step 1: Failing tests in `wire.rs`**: `send_params` with a quote, exact JSON, for a person and a group, with and without attachment; the `Ask::Send` round trip with and without `quote`, and an old line without it. New test `replies_quote`: a received reply to Alex's message, one of Sam's in a group to my message (authorNumber is the account), a synced one of mine to Sam's, a `sent` one to my own; each `Quote` exact; `quoted_name` for me, a contact, someone known only by the original's `sourceName`, someone whose original isn't there; a quoted picture gives `photo`, a quoted PDF `[plan.pdf]`; a quote without an `id` is None and the message still shows; `named` finds an edited message by either timestamp. A quote's thumbnail is still among `files` and not among `pictures`.
- [ ] **Step 2: Failing tests in `daemon.rs`**, `a_reply_from_start_to_finish`: a reply to Alex's edited message names `rev`, his ACI and the edited text; to my own message the request's `quoteAuthor` is `+15550000000`; to a picture, `quoteAttachment` is `["image/png"]`; the `sent` record holds the quote, and it is there after reopening the log; a quote of a `ts` no message has is refused with `"Not sent: the message you answer is gone"` and no request goes out; a send without a quote has none of the four parameters and no `quote` in its record.
- [ ] **Step 3:** Run `cargo test -p signal-panel`. Expected: does not compile, for the missing names.
- [ ] **Step 4:** Implement. The quote is looked up in `on_ask`, before anything goes out, and travels in `Pending`.
- [ ] **Step 5:** `tests/signald.rs`: client `a` replies to one of Alex's messages before client `b` connects, so that `b.store == a.store` covers the log. README rows for `send` and `sent`.
- [ ] **Step 6:** Tests pass, clippy clean. Commit: `feat(signald): replies carry what they answer`

### Task 2: Quotes, the jump and the reply bar

**Files:**
- Modify: `signal-panel/src/ui.rs`, `signal-panel/src/worker.rs`, `signal-panel/README.md` ("Shown", "The panel"), root `README.md` (signal-panel section)

**Interfaces — Consumes:** everything Task 1 produces. `Req::Send` gains `quote: Option<i64>`.

- [ ] **Step 1: The quote in a bubble**, between the sender's name and the pictures: a 3 px accent bar at the left, the name, at most two lines of text cut with "…", and for `photo` a thumbnail (about 40 pt high) from the original's first picture through `Pics`, or "Photo" when the original or its file isn't there. It is measured with the rest, so the bubble fits it and stays within `BUBBLE`. Emoji in it are in colour like the rest. One function draws it for the bubble and for the bar above the reply field.
- [ ] **Step 2: The jump.** The quote is one button (pointing hand, labelled "Go to the message by <name>") when its original is among the messages shown, else plain. A click scrolls the original to the middle and lights its bubble for about a second, with repaints only during that second.
- [ ] **Step 3: The ↩ button**, beside the smiley with the same size, look and rules (drawn on hover, on focus; always there for Tab; labelled "Reply"; moves no layout; not while not connected). A glyph the fonts have; if none suits, paint the arrow. The two buttons share their code.
- [ ] **Step 4: The bar above the reply field**: "Replying to <name>", the quote, and ×. State: `replying: Option<i64>`, the original's `ts`, cleared where the draft's conversation changes (`show_chat`), when a send succeeds and when the original goes; not on a refused send. Clicking ↩ focuses the reply field. × is off while sending.
- [ ] **Step 5: Escape**: picker, then the quote, then the draft and picture, then as now. A quote alone counts as something to keep in `tick` only together with a draft or a picture: alone it is cheap to make again.
- [ ] **Step 6:** Rules that can be pure functions (which messages are jump targets, what Escape drops next) are, with tests.
- [ ] **Step 7:** `cargo test -p signal-panel`, clippy, release build.
- [ ] **Step 8: Look at it** on the off-screen sway with the stand-in, light and dark: a reply to a short, a long and a many-lined message, to a picture, to my own, one whose original isn't there; the jump up and its highlight; ↩ and ☺ on both sides and on the widest bubble; the bar with a draft and with a picture; a refused send ("fail") keeps all three; Escape's order; a wide window. Idle CPU about 0 %.
- [ ] **Step 9:** READMEs. Commit: `feat(signal-panel): replies show what they answer, and can be sent`

### Afterwards

`make test` at the root, a whole-branch review, then install and restart signald. Merging to main waits for Matt.
