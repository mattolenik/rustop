# Fantical: see and change an event's reminders

Date: 2026-12-31. Status: approved 2027-01-01, built and installed the same day.

## Intent

Matt asked to "add/edit/change event reminders" in fantical. Two things were behind it:

1. Events made in fantical came without the default reminders he set in Fastmail
   (30 minutes, 2 hours and 2 days before). **Done on 2026-12-31**, before this design:
   a quick add without a `!` reminder now writes Fastmail's marker
   `X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE`, and Fastmail fills the reminders in
   (`write.rs`, `to_ics`). This document builds on that and does not redo it.
2. An event's reminders cannot be seen or changed in fantical. This document is about
   that: the details card lists an event's reminders and lets him remove one or add one.

Reminders stay what they are today: data in the event, which Fastmail and his phone act
on. fantical does not fire them.

## Goals

- The details card shows every reminder of the opened event, in words.
- On a writable calendar he can remove a reminder and add one; "changing" one is
  removing it and adding another.
- The change reaches Fastmail through vdirsyncer, as a quick add does.
- An edit changes the reminder lines of that one event and **nothing else in the file**:
  every other byte stays as Fastmail, Apple, Google or Fantastical wrote it.

## Non-goals

- Editing anything else about an event (title, time, place), deleting events, answering
  invitations. The README's "cannot be edited" sentence narrows to "only its reminders".
- Desktop notifications when a reminder comes due.
- Reading or changing Fastmail's default reminders. They are not published over CalDAV
  (checked: the `default-alarm-vevent-*` properties are absent on every collection).
- Changing one occurrence of a series on its own (that would create an override).
- Email reminders, snoozing, acknowledging.

## Anti-goals

- **Never lose or alter other data in an event file.** 2,508 of the 3,290 synced files
  carry reminders; 2,306 of those repeat and 1,408 have attendees.
- **A reminder change never affects attendees**, and reminders are never sent to them:
  a reminder is the business of each person's own client (Matt, 2026-12-31). See
  "Attendees" below for why editing their events is nevertheless allowed.
- **Never show a change that did not stick** without the card correcting itself: after
  the sync that follows an edit, the card shows what the file then holds.

## What was measured (2026-12-31, on throwaway events dated 2030, all deleted)

These are facts about Fastmail and vdirsyncer that the design rests on.

| # | Observation |
|---|---|
| M1 | A new event uploaded with the marker and no reminders gets the calendar's defaults: the server returns it with `X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN;X-JMAP-ATAG=…:TRUE` and one `VALARM` per default, each carrying `X-JMAP-DEFAULT-ALARM;VALUE=BOOLEAN:TRUE`, `UID` and `X-JMAP-ID`. Measured on the "Matt Olenik" calendar for a timed event (three reminders) and an all-day one (two). The `X-JMAP-ATAG` parameter is the server's: fantical's own line never has it, and all 13 real events whose marker is `TRUE` have it. |
| M2 | vdirsyncer uploads fantical's file on the first sync and pulls the server's version (with the reminders) into the local file on the **second**. Until then the local file holds the marker only. |
| M3 | Uploading the marker-only text again over an event that has its defaults turns the defaults **off**: the server answers with the marker `FALSE` and no reminders. |
| M4 | Editing the reminders of an event on defaults while leaving the marker line in place: the upload works, the server rewrites the marker to `FALSE`, and a **second edit made before the next pull is lost** (vdirsyncer sees both sides changed; the pair's `conflict_resolution = "b wins"` takes the server's). |
| M5 | The same two edits when the first one also **deletes the marker line**: both upload, nothing is lost, the kept default reminders stay as they were. |
| M6 | A plain event (no marker) takes back-to-back reminder edits without any conflict. |
| M7 | An edit to an event still in the marker-only state (M2) is lost: conflict, server wins. |
| M8 | Files fantical writes end lines with CRLF; files vdirsyncer pulls from Fastmail end them with LF. Long lines are folded (a continuation line starts with a space), the marker line among them. |
| M9 | Real data: every reminder is `ACTION:DISPLAY`. Triggers are negative durations in many spellings (`-PT120M`, `-PT2H`, `-P1D`, `-P1W`, `-P6DT15H`, `-PT7H10M`). All-day events carry triggers counted back from midnight (`-PT430M` is 16:50 the day before). Blocks also hold `DESCRIPTION`, and sometimes `UID`, `X-WR-ALARMUID`, `ACKNOWLEDGED`, `X-JMAP-ID`, `X-APPLE-DEFAULT-ALARM`. Most events have three reminders; 27 files have reminders inside a moved occurrence (`RECURRENCE-ID`). |
| M10 | (2027-01-01, the finished code through vdirsyncer.) Two removals and one addition, 0.5 s apart with their syncs overlapping, on an event with defaults: all three stuck. |
| M11 | The same on a weekly series with a moved occurrence, both blocks on defaults: the server gives each block the defaults and its own marker; the three edits to the series stuck and the moved occurrence kept its three reminders. |
| M12 | On a calendar without defaults ("House Stuff") the marker-only upload comes back with the marker `FALSE` and no reminders, so the event does not stay in the waiting state. |

## Approaches

1. **Change only the reminder lines in the file's text (chosen).** Find the event's
   block, take out or put in whole `VALARM` blocks, leave the rest byte for byte, and let
   vdirsyncer upload it. Needs fantical to remember which file and which block an
   occurrence came from.
2. **Parse, change and write the event back through calcard.** Less code for the edit,
   but every touched file comes out in the library's rendering: unknown properties,
   ordering and folding are at its mercy. Too much risk for files other apps made.
3. **Send the change straight to Fastmail over CalDAV.** Sees the server's true state,
   but is a second sync path beside vdirsyncer, with its own conflicts.

Matt picked 1 on 2026-12-31.

## Design

### What he sees

A row in the details card, after the repeat row and before the attendees, with a bell
icon like the other rows' icons:

```
🔔  30 minutes before     ×
    2 hours before        ×
    2 days before         ×
    [ add: 15m, 2h, 1d ]
```

- The rows are ordered nearest to the event first.
- `×` removes that reminder at once. There is no confirmation; adding it back is one
  line of typing.
- The field takes what quick add's `!` takes, without the `!`: a number and `m`, `h` or
  `d`. Enter adds it. Text that is not that shows an error under the field and stays in
  the field. Adding a reminder equal to one already listed does nothing.
- An event with no reminders shows the bell and the field only.
- **A read-only calendar:** the reminders are listed; no `×`, no field.
- **A new event whose defaults have not arrived yet** (M2; its marker has no
  `X-JMAP-ATAG`): one line, "Fastmail's defaults, arriving with the next sync", no `×`,
  no field (M7).

Wording of a reminder:

| Trigger | Timed event | All-day event |
|---|---|---|
| a time before the start | `30 minutes before`, `2 hours before`, `1 day before`, `1 week before`, `6 days 15 hours before` | the clock time it lands on: `16:50 the day before`, `09:00, 3 days before`; midnight itself is `00:00 on the day` |
| zero | `At the start` | `00:00 on the day` |
| anything else (after the start, counted from the end, a fixed date and time) | a plain reading of it, e.g. `2 hours after`, `15 minutes before the end`, `Sep 6 2016 10:00` | the same |

Every reminder listed can be removed, whatever its form. Only "a time before the start"
can be added. On an all-day event the typed amount counts back from midnight at the
start of the day, so `8h` shows as `16:00 the day before`.

Units are spelled out and the largest exact unit wins (`-PT120M` and `-PT2H` both read
"2 hours before"; `-PT1440M` and `-P1D` both read "1 day before"). Two reminders that
read the same are both listed.

### Keys and focus

- Escape in the card: text in the add field is cleared first; with the field empty it
  closes the card, as today.
- While the add field holds text, the popup does not close when focus leaves (the
  `keep` of `Focus::tick`): typed text is never lost.
- The add field takes focus only when clicked. Up/Down and the quick-add field behave
  as today.

### Which events, which block

- A reminder edit applies to **the block the opened occurrence came from**: the series'
  main block for an ordinary occurrence (so the whole series changes), the moved
  occurrence's own block for one that was changed individually.
- Occurrences of a series that have their own block keep their own reminders when the
  series is edited. That is how the data already works (M9) and is not "fixed" here.
- Attendees and organizer make no difference to what can be edited; see "Attendees".

### Attendees

Events with attendees are editable like any other (1,408 of the 2,508 files with
reminders have them). What stands behind the anti-goal is the server, not a lock in
fantical, which has no say in what Fastmail sends once vdirsyncer uploads a file:

- Fastmail runs Cyrus. In Cyrus's scheduling code (`imap/http_caldav_sched.c`,
  `imap/itip_support.c`, master as read on 2026-12-31) an organizer's update is sent to
  an attendee only if one of DTSTART, DTEND, DURATION, DUE, RRULE, RDATE, EXDATE,
  SUMMARY, LOCATION, DESCRIPTION, ATTACH or a participation status changed
  (`check_changes_any`); reminders are not compared. Every outgoing copy has its
  `VALARM`s removed (`itip_strip_personal_data`), and an incoming update keeps the
  receiver's own. An attendee's copy produces a reply only when the participation
  status, the organizer or an EXDATE changes (`schedule_full_reply`).
- RFC 6638 §3.2.2.1 lists adding, changing and removing `VALARM`s among the changes an
  attendee may always make, and ties a reply to a changed PARTSTAT (§3.2.2.3).
- fantical's edit touches `VALARM` blocks and the `X-JMAP-USEDEFAULTALERTS` line and no
  property in either list. The exact-text tests are what keep that true.

This was read, not observed: the code is Cyrus's public master, not necessarily the
build Fastmail runs. See "To verify while building", item 1.

### The edit

A new pure module (no egui, no I/O) that works on a file's text:

- **Read:** given the text and which `VEVENT` block, return the reminders (for each: its
  trigger as parsed, and enough to find its block again) and the marker's state: absent,
  off, on as the server wrote it (`TRUE` with an `X-JMAP-ATAG` parameter), or on and
  waiting (`TRUE` **without** `X-JMAP-ATAG`: the line as fantical wrote it, not yet
  pulled back). The parameter decides, not the number of reminders: a calendar with no
  defaults comes back `FALSE` with none (M12). *My call, from M1.*
- **Remove / add:** given the text, the block and the reminder, return the new text.
  - A removed reminder's `VALARM` block goes, from its `BEGIN` line through its `END`
    line, and nothing else.
  - An added reminder is written as quick add writes one: `ACTION:DISPLAY`,
    `DESCRIPTION:<the event's title, escaped and folded as in write.rs>`,
    `TRIGGER:-PT<n>M`, placed just before the block's `END:VEVENT`.
  - **Every edit also deletes the marker line, from every `VEVENT` block of the file**,
    continuation lines included (M4, M5). The default reminders that remain stay exactly
    as they are, labels and all. *Every block is my call: the file is one event to the
    server, and a marker left in another block could bring back M4. Measured
    afterwards: M11.*
  - New lines use the line ending the file already uses (M8). Folded lines are
    recognised when reading; existing lines are never re-folded.
- The card's list and the edit come from this one module, reading the same text: what
  is shown is what is edited.

`events.rs` keeps, for each loaded file, its path, and gives each `Occurrence` what the
card needs: the file, which block, and the reminders as read. The loader already skips
unreadable files; a file the reminder reader cannot make sense of simply shows no
reminder row (and is not editable), never a panic.

### Writing and syncing

On `×` or Enter:

1. Read the file from disk again (not the copy loaded earlier).
2. Find the same block and, for a removal, the same reminder in it. If the block or the
   reminder is no longer there (a sync replaced the file meanwhile), write nothing, show
   "this event changed; reloaded" in the card, and reload.
3. Write the new text through a temporary file in the same folder and a rename, as
   `write::save` does for a new event, but replacing the existing file. The temporary
   name must not end in `.ics`. *Added while building:* the file stays readable by its
   owner only, and is read once more just before the rename; if a sync changed it
   meanwhile, nothing is written, as in step 2.
4. Reload the store and start a sync, as `add()` does. The add field is cleared only
   after the write succeeded; a failed write shows its error in the card and keeps the
   text.

The card shows the new list as soon as the reload answers (it does not wait for the
sync). When the sync's reload arrives, the card shows whatever the file then holds; if
the server won a conflict, that is the server's version.

**After a quick add, sync twice in a row** (upload, then pull), so a new event's default
reminders are in the local file seconds after it is made (M2) and the "arriving with
the next sync" state is brief. Every other sync stays a single run.

### Errors and edges

- A `VALARM` outside a `VEVENT` block (in a `VTODO`) is never read or touched.
- The Tasks calendar and hidden calendars: nothing changes; hidden ones are not loaded.
- A sync failing after an edit: the refresh icon turns red as today. The local file
  keeps the edit and the next successful sync uploads it.
- Two edits in quick succession are safe once the marker line is gone (M5, M6). The
  first edit of an event on defaults removes it, so the case of M4 cannot arise from
  fantical's own edits.

### Documentation

The root README's fantical section: the details list gains "reminders"; a short
"Reminders" paragraph (what the row shows, `×`, the field, all-day wording, the
arriving state); "Events cannot be edited or deleted here" becomes "Only an event's
reminders can be changed here; …".

## Tests

- **Unit tests of the text module**, the bulk of the work: reading each trigger form of
  M9; CRLF and LF files; folded lines, including a folded marker line and a folded
  `DESCRIPTION` inside a reminder; several `VEVENT` blocks in one file (a series with
  moved occurrences) and picking the right one; a `VTODO` with a `VALARM`; removal and
  addition compared against the **exact expected text**; the marker line going on every
  edit; the waiting state; an added reminder parsing back through calcard with the rest
  of the event unchanged (`from_texts` + `occurrences`, as `write.rs`'s round-trip
  tests do).
- **Wording** as a pure function with a table test, timed and all-day.
- **One `#[ignore]` test over the real calendar folder**, run by hand, in the manner of
  `matches_khal`: every file reads without panic, and for every reminder of every
  event, removing it yields the original text minus exactly that block (and every marker
  line in the file, if any), and the result still parses. It writes nothing.
- **Headless window tests** in the existing suite (`tests/headless_*.rs`,
  `scripts/test-headless`): the row appears for an event with reminders; `×` rewrites
  the file in the test's own calendar folder and the stand-in `vdirsyncer` is run;
  a read-only calendar shows no `×`; typed text in the add field keeps the popup open
  when focus leaves.
- Both a dark and a light scheme by eye on the off-screen sway, as the rustop skill asks.

## To verify while building

1. **No mail to anyone, seen rather than read (optional; not a condition of
   shipping).** If Matt wants it observed on his account: a 2030 test event he
   organises, inviting a second address of his own, and one sent from that address to
   his Fastmail one; a reminder of each is edited through the real path; nothing must
   arrive at the second address.
2. **A removed default reminder stays removed** on an event that arrived as an
   invitation (12 of the 13 real events on defaults have attendees). M5 covers
   fantical-made events only. Checked on the first such real event Matt edits: the card
   after the next sync must still lack the removed reminder.
3. **A calendar with no default reminders.** Done 2027-01-01: M12.
4. **A series with a moved occurrence, on defaults.** Done 2027-01-01: M11.

## Left to the builder

- Names, the module's exact interface, and how an occurrence refers to its block (an
  index among the file's `VEVENT` blocks, its `RECURRENCE-ID`, or the like), as long as
  the read and the edit agree and the tests above hold.
- Whether the small read-and-write of an edit runs on the UI thread, as `add()` does
  today, or on the worker.
- The bell glyph, spacing and the look of `×` and the field, in the card's existing
  style and the palette's colours (`rustop_common::cur()`).
- Sharing the `m`/`h`/`d` amount parser with `quickadd.rs` rather than writing a second.
