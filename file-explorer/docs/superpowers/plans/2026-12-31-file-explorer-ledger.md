# file-explorer: ledger

## Task 1: The model

Decisions
- **Links.** Only `kind` is the target's; size, times, mode and owner are the link's own, so sums and actions never count the target. A link that cannot be followed for any reason is `broken`, kind `File`.
- `list`: an entry whose facts cannot be read (a folder with `r` and no `x`) is listed by name and type alone; one gone in between is left out; an error half-way through the folder is the listing's error, not a short listing.
- `.hidden` is read only if it is a plain file under 1 MiB.
- `Place::folder` is `None` for a search (its results are from many folders); `parent` gives its root.
- Sort ties are by ascending name in both directions. By size, folders stay by name (as in the picker), so a count that arrives moves nothing. Within groups the groups' order comes first, then folders first.
- What is selected and then hidden or filtered out stays selected but is in neither `selected()` nor `selected_paths()` until it is shown again; a plain click, `select_none` and a reload without it forget it.
- `select_paths` waits until a listing has the paths; a choice of the user's in between cancels it.
- `select_matching` with an empty pattern selects nothing.
- A new pane is a List with zoom 1 (64 px), until the settings (Task 4) say.

Interfaces beyond the plan
- `Pane::band_end()`: call it when the button is let go. Without it the next band could not tell what was selected when *it* began.
- `Entry::bare(path, kind)`: an entry with nothing but a name and a kind.
- `Pane::history()`: the nearest place is the last in both slices.
- `rustop_common::dialog::files::{local_time, unix_seconds}` are public now, for the date groups. Task 7 was to publish `local_time`.

Limits
- `shortcut:` a pane sorts on the caller's thread. 200 000 files, release build: a listing 340 ms, a filter's letter 40 ms, grouping by kind 470 ms. If the worker calls `order::sort` with the pane's sort before it answers, the pane's own pass over a list by name has little left to do.
- A reload drops the folders' counts (`items`) until they are counted again.
- `selected()` walks every entry (28 ms with 200 000 selected): keep its answer for a frame rather than call it per row.

Not checked: nothing on screen, since nothing draws this yet.
